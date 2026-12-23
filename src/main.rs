use std::ffi::OsString;
use std::path::PathBuf;

use clap::{CommandFactory, Parser, Subcommand, ValueEnum};

use srcsearch::{
    SearchHit, SearchHitWithExplanation, SearchScope, index_project, index_target,
    search_tantivy_index_with_explain, update_tantivy_index, write_json, write_tantivy_index,
};

#[derive(Clone, Debug, ValueEnum, PartialEq, Eq)]
enum SearchScopeArg {
    All,
    Doc,
}

impl From<SearchScopeArg> for SearchScope {
    fn from(value: SearchScopeArg) -> Self {
        match value {
            SearchScopeArg::All => SearchScope::All,
            SearchScopeArg::Doc => SearchScope::Doc,
        }
    }
}

#[derive(Clone, Debug, ValueEnum, PartialEq, Eq)]
enum SignatureBoostArg {
    #[value(name = "2.0")]
    Two,
    #[value(name = "3.0")]
    Three,
    #[value(name = "4.0")]
    Four,
}

impl SignatureBoostArg {
    fn value(&self) -> f32 {
        match self {
            Self::Two => 2.0,
            Self::Three => 3.0,
            Self::Four => 4.0,
        }
    }
}

const DEFAULT_INDEX_DIR: &str = ".srcsearch";

const CLI_USAGE_HELP: &str = concat!(
    "Examples:\n",
    "  srcsearch -q quickstart\n",
    "  srcsearch json --project-root . --output index.json\n",
    "  srcsearch json --project-dir . -o index.json\n",
    "  srcsearch index\n",
    "  srcsearch index --project-root . --output-dir index\n",
    "  srcsearch index -p . -o index\n",
    "  srcsearch update --changed-file src/lib.rs\n",
    "  srcsearch update --project-root . --index-dir index --changed-file src/lib.rs\n",
    "  srcsearch search --index-dir index --query quickstart --scope doc\n",
    "  srcsearch search -i index -q quickstart -s doc\n",
    "  srcsearch search -i index -q quickstart --explain\n",
    "  srcsearch search -i index -q quickstart --signature-boost 3.0",
);

#[derive(Debug, Parser)]
#[command(
    name = "srcsearch",
    version,
    about = "Index Rust and Markdown documentation",
    override_usage = "srcsearch [SEARCH_OPTIONS] --query <QUERY>\n       srcsearch <COMMAND>",
    after_help = CLI_USAGE_HELP
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

impl Cli {
    /// Routes arguments to the search subcommand when no command is specified.
    fn try_parse_args(
        args: impl IntoIterator<Item = impl Into<OsString>>,
    ) -> Result<Self, clap::Error> {
        let mut args: Vec<OsString> = args.into_iter().map(Into::into).collect();
        let explicit_command_or_flag = args.get(1).is_some_and(|arg| {
            matches!(
                arg.to_str(),
                Some("help" | "-h" | "--help" | "-V" | "--version")
            ) || Self::command().find_subcommand(arg).is_some()
        });
        if !explicit_command_or_flag {
            args.insert(1, "search".into());
        }
        Self::try_parse_from(args)
    }
}

#[derive(Debug, Subcommand)]
enum Commands {
    Json {
        #[arg(
            long,
            short = 'p',
            visible_alias = "project-dir",
            default_value = ".",
            value_name = "PATH"
        )]
        project_root: PathBuf,
        #[arg(long, short = 'o', value_name = "FILE")]
        output: PathBuf,
    },
    Index {
        #[arg(
            long,
            short = 'p',
            visible_alias = "project-dir",
            default_value = ".",
            value_name = "PATH"
        )]
        project_root: PathBuf,
        #[arg(long, short = 'o', default_value = DEFAULT_INDEX_DIR, value_name = "DIR")]
        output_dir: PathBuf,
    },
    Update {
        #[arg(
            long,
            short = 'p',
            visible_alias = "project-dir",
            default_value = ".",
            value_name = "PATH"
        )]
        project_root: PathBuf,
        #[arg(long, short = 'i', default_value = DEFAULT_INDEX_DIR, value_name = "DIR")]
        index_dir: PathBuf,
        #[arg(long = "changed-file", required = true, num_args = 1.., value_name = "PATH")]
        changed_files: Vec<String>,
    },
    #[command(
        about = "Search indexed content (stemming matches inflected forms in title/body/doc fields)"
    )]
    Search {
        #[arg(long, short = 'i', default_value = DEFAULT_INDEX_DIR, value_name = "DIR")]
        index_dir: PathBuf,
        #[arg(long, short = 'q', value_name = "QUERY")]
        query: String,
        #[arg(long, short = 'l', default_value_t = 10, value_name = "N")]
        limit: i64,
        #[arg(long, short = 's', value_enum, default_value_t = SearchScopeArg::All)]
        scope: SearchScopeArg,
        #[arg(long, value_enum, default_value_t = SignatureBoostArg::Two)]
        signature_boost: SignatureBoostArg,
        #[arg(long)]
        json: bool,
        #[arg(long, help = "Show Tantivy score explanations for the top three hits")]
        explain: bool,
    },
}

/// Returns `Some` only when the input string exists and is not whitespace-only.
fn non_empty(value: Option<&str>) -> Option<&str> {
    value.filter(|value| !value.trim().is_empty())
}

/// Builds a stable display label for a hit by preferring fields that best identify the record.
fn format_hit_label(hit: &SearchHit) -> String {
    // Field precedence rules (keep stable for deterministic output):
    // 1) markdown prefers section title, then name/signature fallbacks.
    // 2) source records prefer qualified name, then local name/signature/title.
    // 3) unknown/missing values resolve to "(untitled)".
    match hit.record_type.as_str() {
        "markdown" => non_empty(hit.title.as_deref())
            .or(non_empty(hit.name.as_deref()))
            .or(non_empty(hit.signature.as_deref()))
            .unwrap_or("(untitled)")
            .to_string(),
        "rust" | "python" => non_empty(hit.qualified_name.as_deref())
            .or(non_empty(hit.name.as_deref()))
            .or(non_empty(hit.signature.as_deref()))
            .or(non_empty(hit.title.as_deref()))
            .unwrap_or("(untitled)")
            .to_string(),
        _ => non_empty(hit.title.as_deref())
            .or(non_empty(hit.name.as_deref()))
            .or(non_empty(hit.signature.as_deref()))
            .unwrap_or("(untitled)")
            .to_string(),
    }
}

/// Formats search hits into `path:line:col: label` lines that editors can parse as jump targets.
fn format_search_hits(hits: &[SearchHit]) -> String {
    if hits.is_empty() {
        return "No results found.\n".to_string();
    }

    let mut output = String::new();
    for hit in hits {
        let line_start = hit.line_start.unwrap_or(1);
        output.push_str(&format!(
            "{}:{}:1: {}\n",
            hit.file_path,
            line_start,
            format_hit_label(hit)
        ));
    }

    output
}

/// Formats search hits and, when present, appends Tantivy score explanations.
fn format_search_hits_with_explanations(hits: &[SearchHitWithExplanation]) -> String {
    if hits.is_empty() {
        return "No results found.\n".to_string();
    }
    let base_hits: Vec<SearchHit> = hits.iter().map(|item| item.hit.clone()).collect();
    let mut output = format_search_hits(&base_hits);
    for item in hits {
        if let Some(explanation) = &item.explanation {
            output.push_str("--- explanation ---\n");
            output.push_str(explanation);
            output.push('\n');
        }
    }
    output
}

/// Parses CLI arguments and dispatches to indexing, update, or configurable search workflows.
fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let args = Cli::try_parse_args(std::env::args_os()).unwrap_or_else(|error| error.exit());

    match args.command {
        Commands::Json {
            project_root,
            output,
        } => {
            let records = index_project(&project_root)?;
            write_json(&records, &output)?;
        }
        Commands::Index {
            project_root,
            output_dir,
        } => {
            let records = index_project(&project_root)?;
            write_tantivy_index(&records, &output_dir, Some(&project_root))?;
        }
        Commands::Update {
            project_root,
            index_dir,
            changed_files,
        } => {
            let mut changed_records = Vec::new();
            for changed_file in &changed_files {
                let path = project_root.join(changed_file);
                if !path.exists() {
                    continue;
                }
                let mut file_records = index_target(&path, &project_root)?;
                changed_records.append(&mut file_records);
            }

            update_tantivy_index(
                &changed_records,
                &index_dir,
                Some(&project_root),
                &changed_files,
            )?;
        }
        Commands::Search {
            index_dir,
            query,
            limit,
            scope,
            signature_boost,
            json,
            explain,
        } => {
            let hits = search_tantivy_index_with_explain(
                &index_dir,
                &query,
                limit,
                scope.into(),
                explain,
                signature_boost.value(),
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&hits)?);
            } else {
                print!("{}", format_search_hits_with_explanations(&hits));
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Cli, Commands, SearchScopeArg, SignatureBoostArg, format_search_hits};
    use clap::{CommandFactory, Parser, error::ErrorKind};
    use srcsearch::SearchHit;
    use std::path::PathBuf;

    #[test]
    fn defaults_to_search_with_short_query_flag() {
        let cli = Cli::try_parse_args(["srcsearch", "-q", "quickstart guide"]).unwrap();
        let Commands::Search {
            index_dir, query, ..
        } = cli.command
        else {
            panic!("expected search subcommand");
        };
        assert_eq!(index_dir, PathBuf::from(".srcsearch"));
        assert_eq!(query, "quickstart guide");
    }

    #[test]
    fn defaults_to_search_with_search_flags() {
        let cli = Cli::try_parse_args([
            "srcsearch",
            "-i",
            "index",
            "--query=quickstart",
            "--scope",
            "doc",
            "--json",
        ])
        .unwrap();
        let Commands::Search {
            index_dir,
            query,
            scope,
            json,
            ..
        } = cli.command
        else {
            panic!("expected search subcommand");
        };
        assert_eq!(index_dir, PathBuf::from("index"));
        assert_eq!(query, "quickstart");
        assert_eq!(scope, SearchScopeArg::Doc);
        assert!(json);
    }

    #[test]
    fn requires_a_search_query_flag() {
        for args in [vec!["srcsearch"], vec!["srcsearch", "search"]] {
            let missing = Cli::try_parse_args(args).unwrap_err();
            assert_eq!(missing.kind(), ErrorKind::MissingRequiredArgument);
            assert!(missing.to_string().contains("--query <QUERY>"));
        }
    }

    #[test]
    fn rejects_positional_search_queries() {
        for args in [
            vec!["srcsearch", "quickstart"],
            vec!["srcsearch", "search", "quickstart"],
        ] {
            let positional = Cli::try_parse_args(args).unwrap_err();
            assert_eq!(positional.kind(), ErrorKind::UnknownArgument);
        }
    }

    #[test]
    fn preserves_top_level_help_and_version() {
        for flag in ["-h", "--help", "help"] {
            let help = Cli::try_parse_args(["srcsearch", flag]).unwrap_err();
            assert_eq!(help.kind(), ErrorKind::DisplayHelp);
            assert!(help.to_string().contains("Commands:"));
        }
        for flag in ["-V", "--version"] {
            let version = Cli::try_parse_args(["srcsearch", flag]).unwrap_err();
            assert_eq!(version.kind(), ErrorKind::DisplayVersion);
        }
    }

    #[test]
    fn parses_json_subcommand() {
        let cli = Cli::try_parse_args([
            "srcsearch",
            "json",
            "--project-root",
            ".",
            "--output",
            "index.json",
        ])
        .unwrap();

        match cli.command {
            Commands::Json {
                project_root,
                output,
            } => {
                assert_eq!(project_root, PathBuf::from("."));
                assert_eq!(output, PathBuf::from("index.json"));
            }
            Commands::Index { .. } | Commands::Update { .. } | Commands::Search { .. } => {
                panic!("expected json subcommand")
            }
        }
    }

    #[test]
    fn json_requires_an_output_file() {
        let error = Cli::try_parse_args(["srcsearch", "json"]).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::MissingRequiredArgument);
        assert!(error.to_string().contains("--output <FILE>"));
    }

    #[test]
    fn parses_index_subcommand() {
        let cli = Cli::try_parse_args([
            "srcsearch",
            "index",
            "--project-root",
            ".",
            "--output-dir",
            "index",
        ])
        .unwrap();

        match cli.command {
            Commands::Index {
                project_root,
                output_dir,
            } => {
                assert_eq!(project_root, PathBuf::from("."));
                assert_eq!(output_dir, PathBuf::from("index"));
            }
            Commands::Json { .. } | Commands::Update { .. } | Commands::Search { .. } => {
                panic!("expected index subcommand")
            }
        }
    }

    #[test]
    fn parses_short_aliases() {
        let cli = Cli::parse_from(["srcsearch", "json", "-p", ".", "-o", "index.json"]);

        match cli.command {
            Commands::Json {
                project_root,
                output,
            } => {
                assert_eq!(project_root, PathBuf::from("."));
                assert_eq!(output, PathBuf::from("index.json"));
            }
            Commands::Index { .. } | Commands::Update { .. } | Commands::Search { .. } => {
                panic!("expected json subcommand")
            }
        }
    }

    #[test]
    fn index_defaults_to_current_project_and_default_index_dir() {
        let cli = Cli::try_parse_args(["srcsearch", "index"]).unwrap();

        match cli.command {
            Commands::Index {
                project_root,
                output_dir,
            } => {
                assert_eq!(project_root, PathBuf::from("."));
                assert_eq!(output_dir, PathBuf::from(".srcsearch"));
            }
            Commands::Json { .. } | Commands::Update { .. } | Commands::Search { .. } => {
                panic!("expected index subcommand")
            }
        }
    }

    #[test]
    fn parses_project_dir_alias() {
        let cli = Cli::parse_from([
            "srcsearch",
            "index",
            "--project-dir",
            ".",
            "--output-dir",
            "index",
        ]);

        match cli.command {
            Commands::Index {
                project_root,
                output_dir,
            } => {
                assert_eq!(project_root, PathBuf::from("."));
                assert_eq!(output_dir, PathBuf::from("index"));
            }
            Commands::Json { .. } | Commands::Update { .. } | Commands::Search { .. } => {
                panic!("expected index subcommand")
            }
        }
    }

    #[test]
    fn parses_update_subcommand() {
        let cli = Cli::try_parse_args([
            "srcsearch",
            "update",
            "--project-root",
            ".",
            "--index-dir",
            "index",
            "--changed-file",
            "src/lib.rs",
            "--changed-file",
            "README.md",
        ])
        .unwrap();

        match cli.command {
            Commands::Update {
                project_root,
                index_dir,
                changed_files,
            } => {
                assert_eq!(project_root, PathBuf::from("."));
                assert_eq!(index_dir, PathBuf::from("index"));
                assert_eq!(
                    changed_files,
                    vec!["src/lib.rs".to_string(), "README.md".to_string()]
                );
            }
            Commands::Json { .. } | Commands::Index { .. } | Commands::Search { .. } => {
                panic!("expected update subcommand")
            }
        }
    }

    #[test]
    fn update_defaults_to_dot_srcsearch() {
        let cli =
            Cli::try_parse_args(["srcsearch", "update", "--changed-file", "src/lib.rs"]).unwrap();
        let Commands::Update {
            index_dir,
            changed_files,
            ..
        } = cli.command
        else {
            panic!("expected update subcommand");
        };
        assert_eq!(index_dir, PathBuf::from(".srcsearch"));
        assert_eq!(changed_files, ["src/lib.rs"]);
    }

    #[test]
    fn parses_search_subcommand_with_defaults() {
        let cli = Cli::try_parse_args([
            "srcsearch",
            "search",
            "--index-dir",
            "index",
            "--query",
            "quickstart",
        ])
        .unwrap();

        match cli.command {
            Commands::Search {
                index_dir,
                query,
                limit,
                scope,
                signature_boost,
                json,
                explain,
            } => {
                assert_eq!(index_dir, PathBuf::from("index"));
                assert_eq!(query, "quickstart");
                assert_eq!(limit, 10);
                assert_eq!(scope, SearchScopeArg::All);
                assert_eq!(signature_boost, SignatureBoostArg::Two);
                assert!(!json);
                assert!(!explain);
            }
            Commands::Json { .. } | Commands::Index { .. } | Commands::Update { .. } => {
                panic!("expected search subcommand")
            }
        }
    }

    #[test]
    fn parses_search_subcommand_short_flags() {
        let cli = Cli::parse_from([
            "srcsearch",
            "search",
            "-i",
            "index",
            "-q",
            "tantivy",
            "-l",
            "5",
        ]);

        match cli.command {
            Commands::Search {
                index_dir,
                query,
                limit,
                scope,
                signature_boost,
                json,
                explain,
            } => {
                assert_eq!(index_dir, PathBuf::from("index"));
                assert_eq!(query, "tantivy");
                assert_eq!(limit, 5);
                assert_eq!(scope, SearchScopeArg::All);
                assert_eq!(signature_boost, SignatureBoostArg::Two);
                assert!(!json);
                assert!(!explain);
            }
            Commands::Json { .. } | Commands::Index { .. } | Commands::Update { .. } => {
                panic!("expected search subcommand")
            }
        }
    }

    #[test]
    fn parses_search_subcommand_large_limit() {
        let cli = Cli::parse_from([
            "srcsearch",
            "search",
            "--index-dir",
            "index",
            "--query",
            "tantivy",
            "--limit",
            "9223372036854775807",
        ]);

        match cli.command {
            Commands::Search { limit, json, .. } => {
                assert_eq!(limit, i64::MAX);
                assert!(!json);
            }
            Commands::Json { .. } | Commands::Index { .. } | Commands::Update { .. } => {
                panic!("expected search subcommand")
            }
        }
    }

    #[test]
    fn parses_search_scope_doc() {
        let cli = Cli::parse_from([
            "srcsearch",
            "search",
            "--index-dir",
            "index",
            "--query",
            "quickstart",
            "--scope",
            "doc",
        ]);

        match cli.command {
            Commands::Search { scope, .. } => assert_eq!(scope, SearchScopeArg::Doc),
            Commands::Json { .. } | Commands::Index { .. } | Commands::Update { .. } => {
                panic!("expected search subcommand")
            }
        }
    }

    #[test]
    fn parses_search_scope_short_alias() {
        let cli = Cli::parse_from([
            "srcsearch",
            "search",
            "-i",
            "index",
            "-q",
            "quickstart",
            "-s",
            "doc",
        ]);

        match cli.command {
            Commands::Search { scope, .. } => assert_eq!(scope, SearchScopeArg::Doc),
            Commands::Json { .. } | Commands::Index { .. } | Commands::Update { .. } => {
                panic!("expected search subcommand")
            }
        }
    }

    #[test]
    fn rejects_invalid_search_scope() {
        let err = Cli::try_parse_from([
            "srcsearch",
            "search",
            "--index-dir",
            "index",
            "--query",
            "quickstart",
            "--scope",
            "invalid",
        ])
        .expect_err("invalid scope should fail");

        assert_eq!(err.kind(), ErrorKind::InvalidValue);
    }

    #[test]
    fn parses_allowed_signature_boosts() {
        for (value, expected) in [
            ("2.0", SignatureBoostArg::Two),
            ("3.0", SignatureBoostArg::Three),
            ("4.0", SignatureBoostArg::Four),
        ] {
            let cli = Cli::parse_from([
                "srcsearch",
                "search",
                "-i",
                "index",
                "-q",
                "target",
                "--signature-boost",
                value,
            ]);
            match cli.command {
                Commands::Search {
                    signature_boost, ..
                } => assert_eq!(signature_boost, expected),
                _ => panic!("expected search subcommand"),
            }
        }
    }

    #[test]
    fn rejects_other_signature_boosts() {
        let err = Cli::try_parse_from([
            "srcsearch",
            "search",
            "-i",
            "index",
            "-q",
            "target",
            "--signature-boost",
            "5.0",
        ])
        .expect_err("unsupported signature boost should fail");

        assert_eq!(err.kind(), ErrorKind::InvalidValue);
    }

    #[test]
    fn parses_search_json_flag() {
        let cli = Cli::parse_from([
            "srcsearch",
            "search",
            "--index-dir",
            "index",
            "--query",
            "quickstart",
            "--json",
        ]);

        match cli.command {
            Commands::Search { json, .. } => assert!(json),
            Commands::Json { .. } | Commands::Index { .. } | Commands::Update { .. } => {
                panic!("expected search subcommand")
            }
        }
    }

    #[test]
    fn parses_search_explain_flag() {
        let cli = Cli::parse_from([
            "srcsearch",
            "search",
            "--index-dir",
            "index",
            "--query",
            "quickstart",
            "--explain",
        ]);

        match cli.command {
            Commands::Search { explain, .. } => assert!(explain),
            Commands::Json { .. } | Commands::Index { .. } | Commands::Update { .. } => {
                panic!("expected search subcommand")
            }
        }
    }

    #[test]
    fn formats_empty_search_results() {
        assert_eq!(format_search_hits(&[]), "No results found.\n");
    }

    #[test]
    fn formats_search_result_lines_for_editor_links() {
        let hits = vec![SearchHit {
            score: 1.2345,
            record_type: "python".to_string(),
            file_path: "service.py".to_string(),
            title: None,
            name: Some("fetch".to_string()),
            qualified_name: Some("Client.fetch".to_string()),
            kind: Some("fn".to_string()),
            signature: Some("def fetch(self)".to_string()),
            line_start: Some(42),
            line_end: Some(47),
            heading_line: None,
        }];

        let output = format_search_hits(&hits);

        assert_eq!(output, "service.py:42:1: Client.fetch\n");
    }

    #[test]
    fn formats_search_result_lines_with_default_line_number() {
        let hits = vec![SearchHit {
            score: 2.0,
            record_type: "markdown".to_string(),
            file_path: "README.md".to_string(),
            title: Some("semantic search over code and docs".to_string()),
            name: None,
            qualified_name: None,
            kind: None,
            signature: None,
            line_start: None,
            line_end: None,
            heading_line: None,
        }];

        let output = format_search_hits(&hits);

        assert_eq!(
            output,
            "README.md:1:1: semantic search over code and docs\n"
        );
    }

    #[test]
    fn search_help_mentions_stemming_behavior() {
        let mut command = Cli::command();
        let help = command
            .find_subcommand_mut("search")
            .expect("search subcommand should exist")
            .render_long_help()
            .to_string();

        assert!(help.contains("stemming matches inflected forms in title/body/doc fields"));
    }

    #[test]
    fn help_usage_mentions_search_and_aliases() {
        let mut command = Cli::command();
        let help = command.render_help().to_string();

        assert!(help.contains("srcsearch -q quickstart"));
        assert!(help.contains("srcsearch json --project-root . --output index.json"));
        assert!(help.contains("srcsearch json --project-dir . -o index.json"));
        assert!(help.contains("srcsearch index --project-root . --output-dir index"));
        assert!(help.contains("srcsearch index -p . -o index"));
        assert!(help.contains("srcsearch search --index-dir index --query quickstart --scope doc"));
        assert!(help.contains("srcsearch search -i index -q quickstart -s doc"));
        assert!(help.contains("srcsearch search -i index -q quickstart --explain"));
        assert!(help.contains("srcsearch search -i index -q quickstart --signature-boost 3.0"));
    }
}
