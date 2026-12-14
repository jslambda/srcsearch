use std::path::Path;

use srcsearch::{
    SearchRecord, SearchScope, index_project, index_target, search_tantivy_index_with_explain,
    write_tantivy_index,
};
use tantivy::schema::Value;

#[test]
fn indexes_markdown_and_rust() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let project_root = Path::new("tests/fixtures/simple_project");
    let records = index_project(project_root)?;

    let mut saw_markdown = false;
    let mut saw_rust = false;

    for record in &records {
        match record {
            SearchRecord::MarkdownSection {
                file_path,
                section: _,
            } => {
                if file_path == "docs/guide.md" {
                    saw_markdown = true;
                }
            }
            SearchRecord::RustIndexEntry(entry) => {
                if entry.file == "src/lib.rs" {
                    saw_rust = true;
                }
            }
            SearchRecord::PythonIndexEntry(_) => {}
        }
    }

    assert!(saw_markdown, "expected markdown section records");
    assert!(saw_rust, "expected rust index records");

    let json = serde_json::to_string(&records)?;
    let parsed: serde_json::Value = serde_json::from_str(&json)?;
    assert!(parsed.is_array());
    let serialized_rust_entry = parsed
        .as_array()
        .and_then(|records| {
            records
                .iter()
                .find_map(|record| record.get("RustIndexEntry"))
        })
        .expect("expected a serialized Rust entry");
    assert!(serialized_rust_entry.get("qualified_name").is_none());

    Ok(())
}

#[test]
fn indexes_rust_code_between_line_bounds() -> std::result::Result<(), Box<dyn std::error::Error>> {
    use srcsearch::write_tantivy_index;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};
    use tantivy::Index;

    let project_root = Path::new("tests/fixtures/simple_project");
    let records = index_project(project_root)?;

    let unique = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let output_dir = std::env::temp_dir().join(format!("rustearch-index-tests-{unique}"));

    write_tantivy_index(&records, &output_dir, Some(project_root))?;

    let index = Index::open_in_dir(&output_dir)?;
    let schema = index.schema();
    let code_field = schema
        .get_field("code")
        .expect("code field should exist in schema");
    let record_type_field = schema
        .get_field("record_type")
        .expect("record_type field should exist");

    let reader = index.reader()?;
    let searcher = reader.searcher();
    let docs = searcher.search(
        &tantivy::query::AllQuery,
        &tantivy::collector::TopDocs::with_limit(20).order_by_score(),
    )?;

    let mut saw_snippet = false;
    for (_score, doc_address) in docs {
        let doc: tantivy::TantivyDocument = searcher.doc(doc_address)?;
        let is_rust = doc
            .get_first(record_type_field)
            .and_then(|value| value.as_str())
            .is_some_and(|value| value == "rust");

        if !is_rust {
            continue;
        }

        let code = doc
            .get_first(code_field)
            .and_then(|value| value.as_str())
            .unwrap_or_default();

        if code.contains("pub fn add_one(value: i32) -> i32 {") {
            saw_snippet = true;
            assert!(code.contains("value + 1"));
            assert!(!code.contains("pub struct Widget"));
        }
    }

    drop(searcher);
    drop(reader);
    drop(index);

    fs::remove_dir_all(&output_dir)?;
    assert!(
        saw_snippet,
        "expected rust document with indexed code snippet"
    );

    Ok(())
}

#[test]
fn doc_scope_search_ignores_code_and_signature_matches()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    use srcsearch::write_tantivy_index;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    let project_root = Path::new("tests/fixtures/simple_project");
    let records = index_project(project_root)?;

    let unique = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let output_dir = std::env::temp_dir().join(format!("rustearch-doc-scope-tests-{unique}"));

    write_tantivy_index(&records, &output_dir, Some(project_root))?;

    let all_hits =
        search_tantivy_index_with_explain(&output_dir, "i32", 10, SearchScope::All, false, 2.0)?;
    assert!(
        !all_hits.is_empty(),
        "expected a code/signature hit in all scope"
    );

    let doc_hits =
        search_tantivy_index_with_explain(&output_dir, "i32", 10, SearchScope::Doc, false, 2.0)?;
    assert!(
        doc_hits.is_empty(),
        "did not expect code/signature-only query to match in doc scope"
    );

    fs::remove_dir_all(&output_dir)?;
    Ok(())
}

#[test]
fn index_target_supports_single_file() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let markdown_file = Path::new("tests/fixtures/simple_project/docs/guide.md");

    let records = index_target(markdown_file, Path::new("tests/fixtures/simple_project"))?;

    assert!(
        records
            .iter()
            .all(|record| matches!(record, SearchRecord::MarkdownSection { .. })),
        "only markdown records should be returned when indexing markdown file"
    );
    assert!(records.iter().any(|record| matches!(
        record,
        SearchRecord::MarkdownSection {
            file_path,
            section: _
        } if file_path.ends_with("guide.md")
    )));

    Ok(())
}

#[test]
fn indexes_and_searches_python_source() -> std::result::Result<(), Box<dyn std::error::Error>> {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    let unique = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let root = std::env::temp_dir().join(format!("srcsearch-python-tests-{unique}"));
    let index_dir = root.join("index");
    fs::create_dir_all(&root)?;
    fs::write(
        root.join("service.py"),
        r#"def greet(name: str) -> str:
    """Return a greeting."""
    return f"Hello, {name}"

class Client:
    def fetch(self):
        pass

class OtherClient:
    def fetch(self):
        pass
"#,
    )?;

    let records = index_project(&root)?;
    assert!(records.iter().any(|record| matches!(
        record,
        SearchRecord::PythonIndexEntry(entry)
            if entry.file == "service.py"
                && entry.name == "greet"
                && entry.doc_summary.as_deref() == Some("Return a greeting.")
    )));

    let serialized = serde_json::to_string(&records)?;
    assert!(serialized.contains("\"qualified_name\":\"Client.fetch\""));
    assert!(serialized.contains("\"qualified_name\":\"OtherClient.fetch\""));
    let restored: Vec<SearchRecord> = serde_json::from_str(&serialized)?;
    assert!(
        restored
            .iter()
            .any(|record| matches!(record, SearchRecord::PythonIndexEntry(_)))
    );

    let method_names: Vec<_> = records
        .iter()
        .filter_map(|record| match record {
            SearchRecord::PythonIndexEntry(entry) if entry.name == "fetch" => {
                Some(entry.qualified_name.as_str())
            }
            _ => None,
        })
        .collect();
    assert_eq!(method_names, ["Client.fetch", "OtherClient.fetch"]);

    write_tantivy_index(&records, &index_dir, Some(&root))?;
    let hits =
        search_tantivy_index_with_explain(&index_dir, "greet", 10, SearchScope::All, false, 2.0)?;
    assert!(hits.iter().any(|hit| {
        hit.hit.record_type == "python"
            && hit.hit.file_path == "service.py"
            && hit.hit.name.as_deref() == Some("greet")
    }));

    let fetch_hits =
        search_tantivy_index_with_explain(&index_dir, "fetch", 10, SearchScope::All, false, 2.0)?;
    let mut fetch_method_names: Vec<_> = fetch_hits
        .iter()
        .filter(|hit| hit.hit.name.as_deref() == Some("fetch"))
        .filter_map(|hit| hit.hit.qualified_name.as_deref())
        .collect();
    fetch_method_names.sort_unstable();
    assert_eq!(fetch_method_names, ["Client.fetch", "OtherClient.fetch"]);

    let qualified_hits = search_tantivy_index_with_explain(
        &index_dir,
        "qualified_name:Client.fetch",
        10,
        SearchScope::All,
        false,
        2.0,
    )?;
    assert_eq!(qualified_hits.len(), 1);
    assert_eq!(
        qualified_hits[0].hit.qualified_name.as_deref(),
        Some("Client.fetch")
    );

    let container_hits = search_tantivy_index_with_explain(
        &index_dir,
        "qualified_name:Client",
        10,
        SearchScope::All,
        false,
        2.0,
    )?;
    assert_eq!(container_hits.len(), 1);
    assert_eq!(
        container_hits[0].hit.qualified_name.as_deref(),
        Some("Client")
    );

    for non_exact_query in ["qualified_name:fetch", "qualified_name:client.fetch"] {
        let hits = search_tantivy_index_with_explain(
            &index_dir,
            non_exact_query,
            10,
            SearchScope::All,
            false,
            2.0,
        )?;
        assert!(
            hits.is_empty(),
            "raw qualified-name field should not match {non_exact_query}"
        );
    }

    let other_client_hits = search_tantivy_index_with_explain(
        &index_dir,
        "qualified_name:OtherClient.fetch",
        10,
        SearchScope::All,
        false,
        2.0,
    )?;
    assert_eq!(other_client_hits.len(), 1);
    assert_eq!(
        other_client_hits[0].hit.qualified_name.as_deref(),
        Some("OtherClient.fetch")
    );

    fs::remove_dir_all(&root)?;
    Ok(())
}

#[test]
fn index_target_directory_equals_sum_of_supported_files()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let fixture_dir = Path::new("tests/fixtures/simple_project");
    let dir_records = index_target(fixture_dir, fixture_dir)?;

    let mut composed_records = Vec::new();
    composed_records.extend(index_target(
        Path::new("tests/fixtures/simple_project/src/lib.rs"),
        fixture_dir,
    )?);
    composed_records.extend(index_target(
        Path::new("tests/fixtures/simple_project/docs/guide.md"),
        fixture_dir,
    )?);

    let mut dir_serialized: Vec<String> = dir_records
        .iter()
        .map(serde_json::to_string)
        .collect::<Result<_, _>>()?;
    dir_serialized.sort();

    let mut composed_serialized: Vec<String> = composed_records
        .iter()
        .map(serde_json::to_string)
        .collect::<Result<_, _>>()?;
    composed_serialized.sort();

    assert_eq!(dir_serialized, composed_serialized);

    Ok(())
}

#[test]
fn index_target_uses_explicit_project_root_for_relative_paths()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let file = Path::new("tests/fixtures/simple_project/src/lib.rs");
    let root = Path::new("tests/fixtures");

    let records = index_target(file, root)?;

    assert!(records.iter().any(|record| matches!(
        record,
        SearchRecord::RustIndexEntry(entry) if entry.file == "simple_project/src/lib.rs"
    )));

    Ok(())
}

#[test]
fn index_target_directory_skips_ignored_directories()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    let unique = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let root = std::env::temp_dir().join(format!("rustearch-ignored-dirs-{unique}"));

    fs::create_dir_all(root.join("src"))?;
    fs::create_dir_all(root.join("target"))?;
    fs::create_dir_all(root.join(".git"))?;
    fs::create_dir_all(root.join("node_modules"))?;

    fs::write(root.join("src/keep.rs"), "pub fn keep() {}")?;
    fs::write(root.join("target/skip.rs"), "pub fn skip_target() {}")?;
    fs::write(root.join(".git/skip.md"), "# skip git")?;
    fs::write(root.join("node_modules/skip.md"), "# skip node_modules")?;

    let records = index_target(&root, &root)?;

    assert!(records.iter().any(|record| matches!(
        record,
        SearchRecord::RustIndexEntry(entry) if entry.file == "src/keep.rs"
    )));
    assert!(!records.iter().any(|record| matches!(
        record,
        SearchRecord::RustIndexEntry(entry) if entry.file.contains("target/")
    )));
    assert!(!records.iter().any(|record| matches!(
        record,
        SearchRecord::MarkdownSection { file_path, .. } if file_path.contains(".git/")
    )));
    assert!(!records.iter().any(|record| matches!(
        record,
        SearchRecord::MarkdownSection { file_path, .. } if file_path.contains("node_modules/")
    )));

    fs::remove_dir_all(&root)?;
    Ok(())
}

#[test]
fn cli_search_explains_quoted_phrase_matching_only_qualified_name() -> srcsearch::AppResult<()> {
    use std::{fs, process::Command, time::SystemTime};

    let unique = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)?
        .as_nanos();
    let root = std::env::temp_dir().join(format!("srcsearch-phrase-{unique}"));
    fs::create_dir_all(&root)?;
    // Both words occur in the signature, but only the qualified name has them in order.
    fs::write(
        root.join("lib.rs"),
        "struct Client;\nimpl Client {\n    pub fn fetch(&self, client: Client) {}\n}\n",
    )?;
    let index = root.join("index");
    write_tantivy_index(&index_project(&root)?, &index, Some(&root))?;
    for explain in [false, true] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_srcsearch"));
        command.arg("search").arg("--index-dir").arg(&index).args([
            "--query",
            r#""client fetch""#,
            "--json",
        ]);
        if explain {
            command.arg("--explain");
        }
        let output = command.output()?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let hits: Vec<srcsearch::SearchHitWithExplanation> =
            serde_json::from_slice(&output.stdout)?;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].hit.qualified_name.as_deref(), Some("Client::fetch"));
        assert_eq!(hits[0].explanation.is_some(), explain);
        if explain {
            assert!(
                hits[0]
                    .explanation
                    .as_ref()
                    .unwrap()
                    .contains("Phrase Scorer")
            );
        }
    }
    fs::remove_dir_all(root)?;
    Ok(())
}
