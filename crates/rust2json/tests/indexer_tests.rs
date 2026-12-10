use rust2json::{IndexEntry, build_index, write_index_to};
use std::path::PathBuf;

fn find_entry<'a>(entries: &'a [IndexEntry], kind: &str, name: &str) -> Option<&'a IndexEntry> {
    entries.iter().find(|e| e.kind == kind && e.name == name)
}

#[test]
fn indexes_sample_crate() {
    let root = PathBuf::from("tests/data/sample_crate");
    let entries = build_index(&root).expect("index build");

    assert!(find_entry(&entries, "module", "utils").is_some());
    let greeter = find_entry(&entries, "struct", "Greeter").expect("Greeter struct");
    assert_eq!(greeter.doc_summary.as_deref(), Some("Greeter struct."));

    assert!(find_entry(&entries, "trait", "Greet").is_some());
    assert!(find_entry(&entries, "enum", "ErrorKind").is_some());
    assert!(find_entry(&entries, "fn", "make_greeter").is_some());
    assert!(
        entries
            .iter()
            .any(|e| e.kind == "impl" && e.signature.contains("Greeter"))
    );

    let greeting = find_entry(&entries, "fn", "greeting").expect("Greeter::greeting method");
    assert_eq!(
        greeting.qualified_name.as_deref(),
        Some("Greeter::greeting")
    );
}

#[test]
fn writes_sample_index_as_json() {
    let root = PathBuf::from("tests/data/sample_crate");
    let entries = build_index(&root).expect("index build");
    let mut output = Vec::new();
    write_index_to(&entries, &mut output).expect("write index");

    let records: Vec<serde_json::Value> =
        serde_json::from_slice(&output).expect("parse index JSON");
    assert_eq!(records.len(), entries.len());
    let greeter = records
        .iter()
        .find(|record| record["kind"] == "struct" && record["name"] == "Greeter")
        .expect("serialized Greeter struct");
    assert_eq!(greeter["doc_summary"], "Greeter struct.");
    assert!(greeter.get("qualified_name").is_none());
}
