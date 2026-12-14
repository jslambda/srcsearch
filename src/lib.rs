//! # srcsearch
//!
//! `srcsearch` indexes Rust and Python source plus Markdown documentation, and supports
//! full-text lookup over indexed content through Tantivy.
//!
//! ## Typical workflow
//!
//! 1. Build records with [`index_project`] (or [`index_target`] for incremental work).
//! 2. Persist results via [`write_json`] or [`write_tantivy_index`].
//! 3. Query with [`search_tantivy_index_with_explain`] (pass `false` for explanations when you only need hits).
//!
//! See the project README for CLI examples and end-to-end usage.

use ignore::{DirEntry, WalkBuilder};
use markdown2json::{CodeBlock, Section, index_markdown};
use python_indexer::{IndexEntry as PythonIndexEntry, build_file_index as build_python_file_index};
use regex::Regex;
use rust2json::{IndexEntry as RustIndexEntry, build_file_index as build_rust_file_index};
use serde::{Deserialize, Serialize};
use std::error::Error;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use tantivy::query::{BooleanQuery, EnableScoring, Explanation, Occur, Query, QueryParser};
use tantivy::schema::{
    Field, INDEXED, IndexRecordOption, STORED, STRING, Schema, TEXT, TextFieldIndexing,
    TextOptions, Value,
};
use tantivy::tokenizer::{Language, LowerCaser, SimpleTokenizer, Stemmer, TextAnalyzer};
use tantivy::{DocAddress, Searcher, collector::TopDocs};
use tantivy::{Index, Score, TantivyDocument, Term, doc};

pub type AppResult<T> = std::result::Result<T, Box<dyn Error>>;

const DOC_TEXT_ANALYZER: &str = "doc_text_en_stem";

#[derive(Debug)]
pub enum SearchRecord {
    MarkdownSection { file_path: String, section: Section },
    RustIndexEntry(RustIndexEntry),
    PythonIndexEntry(PythonIndexEntry),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    pub score: Score,
    pub record_type: String,
    pub file_path: String,
    pub title: Option<String>,
    pub name: Option<String>,
    pub qualified_name: Option<String>,
    pub kind: Option<String>,
    pub signature: Option<String>,
    pub line_start: Option<u64>,
    pub line_end: Option<u64>,
    pub heading_line: Option<u64>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SearchHitWithExplanation {
    pub hit: SearchHit,
    pub explanation: Option<String>,
    pub explanation_short: Vec<MatchedTerm>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchScope {
    All,
    Doc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SupportedFileKind {
    Rust,
    Python,
    Markdown,
}

impl Clone for SearchRecord {
    fn clone(&self) -> Self {
        match self {
            SearchRecord::MarkdownSection { file_path, section } => SearchRecord::MarkdownSection {
                file_path: file_path.clone(),
                section: section.clone(),
            },
            SearchRecord::RustIndexEntry(entry) => {
                SearchRecord::RustIndexEntry(clone_rust_index_entry(entry))
            }
            SearchRecord::PythonIndexEntry(entry) => SearchRecord::PythonIndexEntry(entry.clone()),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
enum SearchRecordDef {
    MarkdownSection {
        file_path: String,
        section: SectionDef,
    },
    RustIndexEntry(IndexEntryDef),
    PythonIndexEntry(IndexEntryDef),
}

impl Serialize for SearchRecord {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        SearchRecordDef::from(self).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for SearchRecord {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let def = SearchRecordDef::deserialize(deserializer)?;
        Ok(SearchRecord::from(def))
    }
}

impl From<&SearchRecord> for SearchRecordDef {
    fn from(record: &SearchRecord) -> Self {
        match record {
            SearchRecord::MarkdownSection { file_path, section } => {
                SearchRecordDef::MarkdownSection {
                    file_path: file_path.clone(),
                    section: SectionDef::from(section.clone()),
                }
            }
            SearchRecord::RustIndexEntry(entry) => {
                SearchRecordDef::RustIndexEntry(IndexEntryDef::from(entry))
            }
            SearchRecord::PythonIndexEntry(entry) => {
                SearchRecordDef::PythonIndexEntry(IndexEntryDef::from(entry))
            }
        }
    }
}

impl From<SearchRecordDef> for SearchRecord {
    fn from(def: SearchRecordDef) -> Self {
        match def {
            SearchRecordDef::MarkdownSection { file_path, section } => {
                SearchRecord::MarkdownSection {
                    file_path,
                    section: Section::from(section),
                }
            }
            SearchRecordDef::RustIndexEntry(entry) => {
                SearchRecord::RustIndexEntry(RustIndexEntry::from(entry))
            }
            SearchRecordDef::PythonIndexEntry(entry) => {
                SearchRecord::PythonIndexEntry(PythonIndexEntry::from(entry))
            }
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct CodeBlockDef {
    lang: Option<String>,
    meta: Option<String>,
    value: String,
    start_line: Option<usize>,
    end_line: Option<usize>,
}

#[derive(Debug, Serialize, Deserialize)]
struct SectionDef {
    title: String,
    level: u8,
    body_text: Vec<String>,
    code_blocks: Vec<CodeBlockDef>,
    start_line: Option<usize>,
    end_line: Option<usize>,
    heading_line: Option<usize>,
}

impl From<CodeBlock> for CodeBlockDef {
    fn from(block: CodeBlock) -> Self {
        Self {
            lang: block.lang,
            meta: block.meta,
            value: block.value,
            start_line: block.start_line,
            end_line: block.end_line,
        }
    }
}

impl From<CodeBlockDef> for CodeBlock {
    fn from(block: CodeBlockDef) -> Self {
        Self {
            lang: block.lang,
            meta: block.meta,
            value: block.value,
            start_line: block.start_line,
            end_line: block.end_line,
        }
    }
}

impl From<Section> for SectionDef {
    fn from(section: Section) -> Self {
        Self {
            title: section.title,
            level: section.level,
            body_text: section.body_text,
            code_blocks: section
                .code_blocks
                .into_iter()
                .map(CodeBlockDef::from)
                .collect(),
            start_line: section.start_line,
            end_line: section.end_line,
            heading_line: section.heading_line,
        }
    }
}

impl From<SectionDef> for Section {
    fn from(section: SectionDef) -> Self {
        Self {
            title: section.title,
            level: section.level,
            body_text: section.body_text,
            code_blocks: section
                .code_blocks
                .into_iter()
                .map(CodeBlock::from)
                .collect(),
            start_line: section.start_line,
            end_line: section.end_line,
            heading_line: section.heading_line,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct IndexEntryDef {
    kind: String,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    qualified_name: Option<String>,
    file: String,
    line_start: u32,
    line_end: u32,
    signature: String,
    doc_summary: Option<String>,
    doc: Option<String>,
}

impl From<&RustIndexEntry> for IndexEntryDef {
    fn from(entry: &RustIndexEntry) -> Self {
        Self {
            kind: entry.kind.clone(),
            name: entry.name.clone(),
            qualified_name: entry.qualified_name.clone(),
            file: entry.file.clone(),
            line_start: entry.line_start,
            line_end: entry.line_end,
            signature: entry.signature.clone(),
            doc_summary: entry.doc_summary.clone(),
            doc: entry.doc.clone(),
        }
    }
}

impl From<IndexEntryDef> for RustIndexEntry {
    fn from(entry: IndexEntryDef) -> Self {
        Self {
            kind: entry.kind,
            name: entry.name,
            qualified_name: entry.qualified_name,
            file: entry.file,
            line_start: entry.line_start,
            line_end: entry.line_end,
            signature: entry.signature,
            doc_summary: entry.doc_summary,
            doc: entry.doc,
        }
    }
}

impl From<&PythonIndexEntry> for IndexEntryDef {
    fn from(entry: &PythonIndexEntry) -> Self {
        Self {
            kind: entry.kind.clone(),
            name: entry.name.clone(),
            qualified_name: Some(entry.qualified_name.clone()),
            file: entry.file.clone(),
            line_start: entry.line_start,
            line_end: entry.line_end,
            signature: entry.signature.clone(),
            doc_summary: entry.doc_summary.clone(),
            doc: entry.doc.clone(),
        }
    }
}

impl From<IndexEntryDef> for PythonIndexEntry {
    fn from(entry: IndexEntryDef) -> Self {
        let qualified_name = entry.qualified_name.unwrap_or_else(|| entry.name.clone());
        Self {
            kind: entry.kind,
            name: entry.name,
            qualified_name,
            file: entry.file,
            line_start: entry.line_start,
            line_end: entry.line_end,
            signature: entry.signature,
            doc_summary: entry.doc_summary,
            doc: entry.doc,
        }
    }
}

fn clone_rust_index_entry(entry: &RustIndexEntry) -> RustIndexEntry {
    RustIndexEntry {
        kind: entry.kind.clone(),
        name: entry.name.clone(),
        qualified_name: entry.qualified_name.clone(),
        file: entry.file.clone(),
        line_start: entry.line_start,
        line_end: entry.line_end,
        signature: entry.signature.clone(),
        doc_summary: entry.doc_summary.clone(),
        doc: entry.doc.clone(),
    }
}

/// Collects supported files, excluding Git-ignored paths and directories named `target`,
/// `.git`, or `node_modules`. These three directory names are always skipped, even when
/// `.gitignore` rules would include them.
pub fn collect_files(project_root: &Path) -> AppResult<(Vec<PathBuf>, Vec<PathBuf>, Vec<PathBuf>)> {
    collect_supported_files(project_root)
}

/// Walks a directory and separates supported files into Rust, Python, and Markdown buckets.
fn collect_supported_files(
    target_dir: &Path,
) -> AppResult<(Vec<PathBuf>, Vec<PathBuf>, Vec<PathBuf>)> {
    let mut rust_files = Vec::new();
    let mut python_files = Vec::new();
    let mut markdown_files = Vec::new();

    // Apply .gitignore rules while walking so ignored directories are never descended into.
    let mut builder = WalkBuilder::new(target_dir);
    // A subdirectory scan must also apply .gitignore files above target_dir.
    builder
        .hidden(false)
        .parents(true)
        .ignore(false)
        .git_global(false)
        .git_exclude(false)
        .require_git(false)
        .filter_entry(should_walk);

    for entry in builder.build() {
        let entry = entry?;
        if !entry.file_type().is_some_and(|kind| kind.is_file()) {
            continue;
        }

        match classify_supported_file(entry.path()) {
            Some(SupportedFileKind::Rust) => rust_files.push(entry.path().to_path_buf()),
            Some(SupportedFileKind::Python) => python_files.push(entry.path().to_path_buf()),
            Some(SupportedFileKind::Markdown) => markdown_files.push(entry.path().to_path_buf()),
            None => {}
        }
    }

    Ok((rust_files, python_files, markdown_files))
}

/// Classifies a path by extension into a supported source type for indexing.
fn classify_supported_file(path: &Path) -> Option<SupportedFileKind> {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some("rs") => Some(SupportedFileKind::Rust),
        Some("py") => Some(SupportedFileKind::Python),
        Some("md") => Some(SupportedFileKind::Markdown),
        _ => None,
    }
}

/// Decides whether a directory entry should be traversed during filesystem walking.
fn should_walk(entry: &DirEntry) -> bool {
    let file_name = entry.file_name().to_string_lossy();
    if entry.file_type().is_some_and(|kind| kind.is_dir()) {
        !matches!(file_name.as_ref(), "target" | ".git" | "node_modules")
    } else {
        true
    }
}

/// Indexes an entire project directory relative to itself.
pub fn index_project(project_root: &Path) -> AppResult<Vec<SearchRecord>> {
    index_target(project_root, project_root)
}

/// Indexes either a single file or directory and normalizes file paths relative to `project_root`.
pub fn index_target(target: &Path, project_root: &Path) -> AppResult<Vec<SearchRecord>> {
    let (rust_files, python_files, markdown_files) = if target.is_dir() {
        collect_supported_files(target)?
    } else if target.is_file() {
        let mut rust_files = Vec::new();
        let mut python_files = Vec::new();
        let mut markdown_files = Vec::new();
        match classify_supported_file(target) {
            Some(SupportedFileKind::Rust) => rust_files.push(target.to_path_buf()),
            Some(SupportedFileKind::Python) => python_files.push(target.to_path_buf()),
            Some(SupportedFileKind::Markdown) => markdown_files.push(target.to_path_buf()),
            None => {}
        }
        (rust_files, python_files, markdown_files)
    } else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("index target does not exist: {}", target.display()),
        )
        .into());
    };

    let mut records = Vec::new();

    for path in markdown_files {
        let src = fs::read_to_string(&path).map_err(|err| {
            io::Error::new(
                io::ErrorKind::Other,
                format!("failed to read {}: {err}", path.display()),
            )
        })?;
        let sections = index_markdown(&src).map_err(|err| {
            io::Error::new(
                io::ErrorKind::Other,
                format!("failed to parse markdown {}: {err}", path.display()),
            )
        })?;
        let relative = path
            .strip_prefix(project_root)
            .unwrap_or(&path)
            .to_string_lossy()
            .into_owned();

        for section in sections {
            records.push(SearchRecord::MarkdownSection {
                file_path: relative.clone(),
                section,
            });
        }
    }

    for path in rust_files {
        let relative = path.strip_prefix(project_root).unwrap_or(&path);
        let relative_str = relative.to_string_lossy().into_owned();
        let mut entries = build_rust_file_index(&path).map_err(|err| {
            io::Error::new(
                io::ErrorKind::Other,
                format!("failed to index rust file {}: {err}", path.display()),
            )
        })?;
        for entry in &mut entries {
            entry.file = relative_str.clone();
        }
        records.extend(entries.into_iter().map(SearchRecord::RustIndexEntry));
    }

    for path in python_files {
        let relative = path.strip_prefix(project_root).unwrap_or(&path);
        let relative_str = relative.to_string_lossy().into_owned();
        let mut entries = build_python_file_index(&path).map_err(|err| {
            io::Error::new(
                io::ErrorKind::Other,
                format!("failed to index Python file {}: {err}", path.display()),
            )
        })?;
        for entry in &mut entries {
            entry.file = relative_str.clone();
        }
        records.extend(entries.into_iter().map(SearchRecord::PythonIndexEntry));
    }

    Ok(records)
}

/// Writes indexed records as pretty JSON using a temporary file for atomic replacement.
pub fn write_json(records: &[SearchRecord], output_path: &Path) -> AppResult<()> {
    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent).map_err(|err| {
            io::Error::new(
                io::ErrorKind::Other,
                format!(
                    "failed to create output directory {}: {err}",
                    parent.display()
                ),
            )
        })?;
    }

    let tmp_path = output_path.with_extension("tmp");
    let mut tmp_file = fs::File::create(&tmp_path).map_err(|err| {
        io::Error::new(
            io::ErrorKind::Other,
            format!("failed to create temp file {}: {err}", tmp_path.display()),
        )
    })?;
    serde_json::to_writer_pretty(&mut tmp_file, records).map_err(|err| {
        io::Error::new(
            io::ErrorKind::Other,
            format!("failed to serialize {}: {err}", output_path.display()),
        )
    })?;
    fs::rename(&tmp_path, output_path).map_err(|err| {
        io::Error::new(
            io::ErrorKind::Other,
            format!("failed to rename {}: {err}", tmp_path.display()),
        )
    })?;
    Ok(())
}

/// Creates a new Tantivy index directory and writes all provided records into it.
pub fn write_tantivy_index(
    records: &[SearchRecord],
    output_dir: &Path,
    project_root: Option<&Path>,
) -> AppResult<()> {
    if output_dir.exists() {
        if !output_dir.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::Other,
                format!("output path is not a directory: {}", output_dir.display()),
            )
            .into());
        }

        let mut entries = fs::read_dir(output_dir).map_err(|err| {
            io::Error::new(
                io::ErrorKind::Other,
                format!(
                    "failed to read output directory {}: {err}",
                    output_dir.display()
                ),
            )
        })?;
        if entries
            .next()
            .transpose()
            .map_err(|err| {
                io::Error::new(
                    io::ErrorKind::Other,
                    format!(
                        "failed to inspect output directory {}: {err}",
                        output_dir.display()
                    ),
                )
            })?
            .is_some()
        {
            return Err(io::Error::new(
                io::ErrorKind::Other,
                format!("output directory must be empty: {}", output_dir.display()),
            )
            .into());
        }
    } else {
        fs::create_dir_all(output_dir).map_err(|err| {
            io::Error::new(
                io::ErrorKind::Other,
                format!(
                    "failed to create output directory {}: {err}",
                    output_dir.display()
                ),
            )
        })?;
    }

    let index = Index::create_in_dir(output_dir, build_tantivy_schema()).map_err(|err| {
        io::Error::new(
            io::ErrorKind::Other,
            format!(
                "failed to create tantivy index in {}: {err}",
                output_dir.display()
            ),
        )
    })?;
    register_doc_text_analyzer(&index);
    let mut writer = index.writer(50_000_000).map_err(|err| {
        io::Error::new(
            io::ErrorKind::Other,
            format!("failed to initialize tantivy index writer: {err}"),
        )
    })?;

    let schema = index.schema();
    let schema_fields = TantivySchemaFields::from_schema(&schema)?;

    for record in records {
        let document = build_tantivy_document(record, &schema_fields, project_root)?;
        writer.add_document(document).map_err(|err| {
            io::Error::new(
                io::ErrorKind::Other,
                format!("failed to add document to tantivy index: {err}"),
            )
        })?;
    }

    writer.commit().map_err(|err| {
        io::Error::new(
            io::ErrorKind::Other,
            format!("failed to commit tantivy index: {err}"),
        )
    })?;
    writer.wait_merging_threads().map_err(|err| {
        io::Error::new(
            io::ErrorKind::Other,
            format!("failed to finalize tantivy index writer: {err}"),
        )
    })?;

    Ok(())
}

/// Updates an existing Tantivy index by deleting changed files and re-adding their current records.
pub fn update_tantivy_index(
    records: &[SearchRecord],
    index_dir: &Path,
    project_root: Option<&Path>,
    changed_files: &[String],
) -> AppResult<()> {
    let index = if index_dir.exists() {
        if !index_dir.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::Other,
                format!("index path is not a directory: {}", index_dir.display()),
            )
            .into());
        }

        let index = Index::open_in_dir(index_dir).map_err(|err| {
            io::Error::new(
                io::ErrorKind::Other,
                format!(
                    "failed to open tantivy index in {}: {err}",
                    index_dir.display()
                ),
            )
        })?;
        register_doc_text_analyzer(&index);
        index
    } else {
        fs::create_dir_all(index_dir).map_err(|err| {
            io::Error::new(
                io::ErrorKind::Other,
                format!(
                    "failed to create output directory {}: {err}",
                    index_dir.display()
                ),
            )
        })?;
        let index = Index::create_in_dir(index_dir, build_tantivy_schema()).map_err(|err| {
            io::Error::new(
                io::ErrorKind::Other,
                format!(
                    "failed to create tantivy index in {}: {err}",
                    index_dir.display()
                ),
            )
        })?;
        register_doc_text_analyzer(&index);
        index
    };

    let schema = index.schema();
    let schema_fields = TantivySchemaFields::from_schema(&schema)?;
    let mut writer = index.writer(50_000_000).map_err(|err| {
        io::Error::new(
            io::ErrorKind::Other,
            format!("failed to initialize tantivy index writer: {err}"),
        )
    })?;

    for changed_file in changed_files {
        writer.delete_term(Term::from_field_text(schema_fields.file_path, changed_file));
    }

    for record in records {
        let document = build_tantivy_document(record, &schema_fields, project_root)?;
        writer.add_document(document).map_err(|err| {
            io::Error::new(
                io::ErrorKind::Other,
                format!("failed to add document to tantivy index: {err}"),
            )
        })?;
    }

    writer.commit().map_err(|err| {
        io::Error::new(
            io::ErrorKind::Other,
            format!("failed to commit tantivy index: {err}"),
        )
    })?;
    writer.wait_merging_threads().map_err(|err| {
        io::Error::new(
            io::ErrorKind::Other,
            format!("failed to finalize tantivy index writer: {err}"),
        )
    })?;

    Ok(())
}

/// Builds the Tantivy schema used for both indexing and querying source records.
fn build_tantivy_schema() -> Schema {
    let doc_text_options = TextOptions::default()
        .set_indexing_options(
            TextFieldIndexing::default()
                .set_tokenizer(DOC_TEXT_ANALYZER)
                .set_index_option(IndexRecordOption::WithFreqsAndPositions),
        )
        .set_stored();

    let mut schema_builder = Schema::builder();
    schema_builder.add_text_field("record_type", STRING | STORED);
    schema_builder.add_text_field("file_path", STRING | STORED);
    schema_builder.add_text_field("title", doc_text_options.clone());
    schema_builder.add_text_field("name", STRING | STORED);
    schema_builder.add_text_field("qualified_name", STRING | STORED);
    // Index the components separately for case-insensitive keyword and phrase searches.
    schema_builder.add_text_field("qualified_name_terms", TEXT);
    schema_builder.add_text_field("kind", STRING | STORED);
    schema_builder.add_text_field("signature", TEXT | STORED);
    schema_builder.add_text_field("body_text", doc_text_options.clone());
    schema_builder.add_text_field("doc", doc_text_options);
    schema_builder.add_text_field("code", TEXT | STORED);
    schema_builder.add_u64_field("line_start", INDEXED | STORED);
    schema_builder.add_u64_field("line_end", INDEXED | STORED);
    schema_builder.add_u64_field("heading_line", INDEXED | STORED);
    schema_builder.build()
}

/// Registers the analyzer used for stemmed documentation-style text search.
fn register_doc_text_analyzer(index: &Index) {
    let analyzer = TextAnalyzer::builder(SimpleTokenizer::default())
        .filter(LowerCaser)
        .filter(Stemmer::new(Language::English))
        .build();
    index.tokenizers().register(DOC_TEXT_ANALYZER, analyzer);
}

struct TantivySchemaFields {
    record_type: Field,
    file_path: Field,
    title: Field,
    name: Field,
    qualified_name: Field,
    qualified_name_terms: Option<Field>,
    kind: Field,
    signature: Field,
    body_text: Field,
    doc_field: Field,
    code_field: Field,
    line_start: Field,
    line_end: Field,
    heading_line: Field,
}

impl TantivySchemaFields {
    fn from_schema(schema: &Schema) -> AppResult<Self> {
        Ok(Self {
            record_type: get_tantivy_doc_field(schema, "record_type")?,
            file_path: get_tantivy_doc_field(schema, "file_path")?,
            title: get_tantivy_doc_field(schema, "title")?,
            name: get_tantivy_doc_field(schema, "name")?,
            qualified_name: get_tantivy_doc_field(schema, "qualified_name")?,
            qualified_name_terms: schema.get_field("qualified_name_terms").ok(),
            kind: get_tantivy_doc_field(schema, "kind")?,
            signature: get_tantivy_doc_field(schema, "signature")?,
            body_text: get_tantivy_doc_field(schema, "body_text")?,
            doc_field: get_tantivy_doc_field(schema, "doc")?,
            code_field: get_tantivy_doc_field(schema, "code")?,
            line_start: get_tantivy_doc_field(schema, "line_start")?,
            line_end: get_tantivy_doc_field(schema, "line_end")?,
            heading_line: get_tantivy_doc_field(schema, "heading_line")?,
        })
    }
}

fn build_tantivy_document(
    record: &SearchRecord,
    schema_fields: &TantivySchemaFields,
    project_root: Option<&Path>,
) -> AppResult<TantivyDocument> {
    let document = match record {
        SearchRecord::MarkdownSection {
            file_path: source_file,
            section,
        } => {
            let mut document = doc!(
                schema_fields.record_type => "markdown",
                schema_fields.file_path => source_file.clone(),
                schema_fields.title => section.title.clone(),
                schema_fields.body_text => section.body_text.join("\n")
            );
            if let Some(start_line) = section.start_line {
                document.add_u64(schema_fields.line_start, start_line as u64);
            }
            if let Some(end_line) = section.end_line {
                document.add_u64(schema_fields.line_end, end_line as u64);
            }
            if let Some(heading_line) = section.heading_line {
                document.add_u64(schema_fields.heading_line, heading_line as u64);
            }
            document
        }
        SearchRecord::RustIndexEntry(entry) => {
            let mut document = doc!(
                schema_fields.record_type => "rust",
                schema_fields.file_path => entry.file.clone(),
                schema_fields.name => entry.name.clone(),
                schema_fields.kind => entry.kind.clone(),
                schema_fields.signature => entry.signature.clone(),
                schema_fields.line_start => u64::from(entry.line_start),
                schema_fields.line_end => u64::from(entry.line_end),
            );
            if let Some(qualified_name) = &entry.qualified_name {
                document.add_text(schema_fields.qualified_name, qualified_name);
                if let Some(field) = schema_fields.qualified_name_terms {
                    document.add_text(field, qualified_name);
                }
            }
            if let Some(doc_text) = &entry.doc {
                document.add_text(schema_fields.doc_field, doc_text);
            }
            if let Some(root) = project_root {
                if let Some(code_snippet) =
                    extract_code_snippet(root, &entry.file, entry.line_start, entry.line_end)?
                {
                    document.add_text(schema_fields.code_field, code_snippet);
                }
            }
            document
        }
        SearchRecord::PythonIndexEntry(entry) => {
            let mut document = doc!(
                schema_fields.record_type => "python",
                schema_fields.file_path => entry.file.clone(),
                schema_fields.name => entry.name.clone(),
                schema_fields.qualified_name => entry.qualified_name.clone(),
                schema_fields.kind => entry.kind.clone(),
                schema_fields.signature => entry.signature.clone(),
                schema_fields.line_start => u64::from(entry.line_start),
                schema_fields.line_end => u64::from(entry.line_end),
            );
            if let Some(field) = schema_fields.qualified_name_terms {
                document.add_text(field, &entry.qualified_name);
            }
            if let Some(doc_text) = &entry.doc {
                document.add_text(schema_fields.doc_field, doc_text);
            }
            if let Some(root) = project_root {
                if let Some(code_snippet) =
                    extract_code_snippet(root, &entry.file, entry.line_start, entry.line_end)?
                {
                    document.add_text(schema_fields.code_field, code_snippet);
                }
            }
            document
        }
    };

    Ok(document)
}

/// Looks up a required Tantivy field by name and returns a contextual error if missing.
pub fn get_tantivy_doc_field(schema: &Schema, field_name: &str) -> AppResult<Field> {
    schema.get_field(field_name).map_err(|err| {
        io::Error::new(
            io::ErrorKind::Other,
            format!("failed to read field '{field_name}' from schema: {err}"),
        )
        .into()
    })
}
pub fn search_tantivy_index(
    index_dir: &Path,
    query: &str,
    limit: i64,
    scope: SearchScope,
) -> AppResult<Vec<SearchHit>> {
    search_tantivy_index_with_explain(index_dir, query, limit, scope, false, 2.0)
        .map(|hits| hits.into_iter().map(|entry| entry.hit).collect())
}
/// Returns hits in descending score order with a signature boost of 2.0, 3.0, or 4.0 and optional score explanations.
pub fn search_tantivy_index_with_explain(
    index_dir: &Path,
    query: &str,
    limit: i64,
    scope: SearchScope,
    explain: bool,
    signature_boost: Score,
) -> AppResult<Vec<SearchHitWithExplanation>> {
    if ![2.0, 3.0, 4.0].contains(&signature_boost) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "signature boost must be 2.0, 3.0, or 4.0",
        )
        .into());
    }
    if limit <= 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "tantivy search limit must be at least 1",
        )
        .into());
    }
    if !index_dir.exists() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "tantivy index directory does not exist: {}",
                index_dir.display()
            ),
        )
        .into());
    }
    if !index_dir.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "tantivy index path is not a directory: {}",
                index_dir.display()
            ),
        )
        .into());
    }

    let index = Index::open_in_dir(index_dir).map_err(|err| {
        io::Error::new(
            io::ErrorKind::Other,
            format!(
                "failed to open tantivy index in {}: {err}",
                index_dir.display()
            ),
        )
    })?;
    register_doc_text_analyzer(&index);
    let schema = index.schema();
    let title = get_tantivy_doc_field(&schema, "title")?;
    let name = get_tantivy_doc_field(&schema, "name")?;
    let qualified_name = schema.get_field("qualified_name").ok();
    let qualified_name_terms = schema.get_field("qualified_name_terms").ok();
    let signature = get_tantivy_doc_field(&schema, "signature")?;
    let body_text = get_tantivy_doc_field(&schema, "body_text")?;
    let doc_field = get_tantivy_doc_field(&schema, "doc")?;
    let code_field = get_tantivy_doc_field(&schema, "code")?;

    let reader = index.reader().map_err(|err| {
        io::Error::new(
            io::ErrorKind::Other,
            format!("failed to create tantivy reader: {err}"),
        )
    })?;
    let searcher = reader.searcher();
    let search_fields = match scope {
        SearchScope::All => {
            let mut fields = vec![title, body_text, name, signature, doc_field, code_field];
            fields.extend(qualified_name);
            fields.extend(qualified_name_terms);
            fields
        }
        SearchScope::Doc => vec![title, body_text, doc_field],
    };
    let mut query_parser = QueryParser::for_index(&index, search_fields);
    query_parser.set_field_boost(title, 4.0);
    query_parser.set_field_boost(name, 4.0);
    if let Some(qualified_name) = qualified_name {
        query_parser.set_field_boost(qualified_name, 4.0);
    }
    if let Some(field) = qualified_name_terms {
        query_parser.set_field_boost(field, 4.0);
    }
    let body_boost = match scope {
        SearchScope::All => 2.0,
        SearchScope::Doc => 3.0,
    };
    query_parser.set_field_boost(doc_field, 2.0);
    query_parser.set_field_boost(signature, signature_boost);
    query_parser.set_field_boost(body_text, body_boost);
    query_parser.set_field_boost(code_field, 1.0);
    let parsed_query = query_parser.parse_query(query).map_err(|err| {
        io::Error::new(
            io::ErrorKind::Other,
            format!("failed to parse query '{query}': {err}"),
        )
    })?;
    let record_type = get_tantivy_doc_field(&schema, "record_type")?;
    let file_path = get_tantivy_doc_field(&schema, "file_path")?;
    let kind = get_tantivy_doc_field(&schema, "kind")?;
    let line_start = schema.get_field("line_start").ok();
    let line_end = schema.get_field("line_end").ok();
    let heading_line = schema.get_field("heading_line").ok();
    let limit = usize::try_from(limit).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "tantivy search limit is too large for this platform",
        )
    })?;
    let top_docs = searcher
        .search(&parsed_query, &TopDocs::with_limit(limit).order_by_score())
        .map_err(|err| {
            io::Error::new(
                io::ErrorKind::Other,
                format!("failed to execute tantivy query '{query}': {err}"),
            )
        })?;
    let explain_count = top_docs.len().min(4);
    let mut hits_with_explanations = Vec::with_capacity(top_docs.len());
    for (idx, (score, doc_address)) in top_docs.into_iter().enumerate() {
        let retrieved: TantivyDocument = searcher.doc(doc_address).map_err(|err| {
            io::Error::new(
                io::ErrorKind::Other,
                format!("failed to read tantivy document: {err}"),
            )
        })?;
        let get_text = |field| {
            retrieved
                .get_first(field)
                .and_then(|value| value.as_str())
                .map(ToOwned::to_owned)
        };
        let (expl, explanation) = if idx < explain_count {
            let raw_explanation = explain_hit(
                parsed_query.as_ref(),
                &searcher,
                doc_address,
                score,
                query.contains('^'),
            )
            .map(|result| format!("{result:#?}"))
            .map_err(|err| {
                io::Error::new(
                    io::ErrorKind::Other,
                    format!("failed to explain tantivy hit: {err}"),
                )
            })?;
            (
                extract_matching_terms(&raw_explanation, &schema),
                if explain {
                    replace_explanation_field_indices(&raw_explanation, &schema)
                } else {
                    None
                },
            )
        } else {
            (Vec::new(), None)
        };
        hits_with_explanations.push(SearchHitWithExplanation {
            hit: SearchHit {
                score,
                record_type: get_text(record_type).unwrap_or_default(),
                file_path: get_text(file_path).unwrap_or_default(),
                title: get_text(title),
                name: get_text(name),
                qualified_name: qualified_name.and_then(get_text),
                kind: get_text(kind),
                signature: get_text(signature),
                line_start: line_start
                    .and_then(|field| retrieved.get_first(field).and_then(|value| value.as_u64())),
                line_end: line_end
                    .and_then(|field| retrieved.get_first(field).and_then(|value| value.as_u64())),
                heading_line: heading_line
                    .and_then(|field| retrieved.get_first(field).and_then(|value| value.as_u64())),
            },
            explanation,
            explanation_short: expl,
        });
    }

    Ok(hits_with_explanations)
}

// Tantivy 0.25 explains every positive Boolean clause, even when it did not
// match. A phrase scorer already past this document cannot seek backwards.
// Walk positional queries ourselves and explain only matching children.
fn explain_hit(
    query: &dyn Query,
    searcher: &Searcher,
    address: DocAddress,
    score: Score,
    explicit_boost: bool,
) -> tantivy::Result<Explanation> {
    let mut positional = false;
    query.query_terms(&mut |_, positions| positional |= positions);
    if !positional {
        return query.explain(searcher, address);
    }
    let Some(boolean) = query.downcast_ref::<BooleanQuery>() else {
        // An explicit boost can hide a whole Boolean group behind an opaque
        // BoostQuery. Its score is safe to report, but its children aren't.
        if explicit_boost && query.is::<tantivy::query::BoostQuery>() {
            return Ok(Explanation::new("Boosted phrase query", score));
        }
        return query.explain(searcher, address);
    };

    let reader = searcher.segment_reader(address.segment_ord);
    let mut explanation = Explanation::new("BooleanClause. sum of ...", score);
    for (occur, clause) in boolean.clauses() {
        if *occur == Occur::MustNot {
            continue;
        }
        let weight = clause.weight(EnableScoring::enabled_from_searcher(searcher))?;
        let mut scorer = weight.scorer(reader, 1.0)?;
        if scorer.doc() <= address.doc_id && scorer.seek(address.doc_id) == address.doc_id {
            explanation.add_detail(explain_hit(
                clause.as_ref(),
                searcher,
                address,
                scorer.score(),
                explicit_boost,
            )?);
        }
    }
    Ok(explanation)
}

/// Rewrites Tantivy explanation field identifiers to schema field names for readability.
fn replace_explanation_field_indices(explanation: &str, schema: &Schema) -> Option<String> {
    let field_regex = Regex::new(r"field=(\d+)").expect("msg");

    Some(
        field_regex
            .replace_all(explanation, |captures: &regex::Captures<'_>| {
                let Some(field_match) = captures.get(1) else {
                    return captures[0].to_string();
                };
                let Ok(field_id) = field_match.as_str().parse::<u32>() else {
                    return captures[0].to_string();
                };
                let field = Field::from_field_id(field_id);
                if (field_id as usize) < schema.num_fields() {
                    format!("field={}", schema.get_field_name(field))
                } else {
                    captures[0].to_string()
                }
            })
            .into_owned(),
    )
}

/// A query term and schema field that contributed to a search hit's score.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchedTerm {
    pub term: String,
    pub field: String,
}

/// Extracts the matched terms from Tantivy's debug-formatted explanation context.
fn extract_matching_terms(explanation: &str, schema: &Schema) -> Vec<MatchedTerm> {
    let term_regex = Regex::new(r"Term\s*\(\s*field=(\d+)\s*,.+,([^)]+)\)")
        .expect("The TermQuery regex should be valid.");
    let matches = term_regex
        .captures_iter(explanation)
        .filter_map(|captures| {
            let field_id = captures.get(1)?.as_str().parse::<u32>().ok()?;
            if field_id as usize >= schema.num_fields() {
                return None;
            }
            let term = captures.get(2)?.as_str().trim().trim_matches(['\\', '"']);

            let field = Field::from_field_id(field_id);
            Some(MatchedTerm {
                field: schema.get_field_name(field).to_string(),
                term: term.to_string(),
            })
        })
        .collect();
    matches
}

// TODO: we call this function for every source symbol. Better to go through the files, and
// index the code snippets
fn extract_code_snippet(
    project_root: &Path,
    file: &str,
    line_start: u32,
    line_end: u32,
) -> AppResult<Option<String>> {
    let source = project_root.join(file);
    if !source.exists() {
        return Ok(None);
    }

    let src = fs::read_to_string(&source).map_err(|err| {
        io::Error::new(
            io::ErrorKind::Other,
            format!("failed to read source file {}: {err}", source.display()),
        )
    })?;

    let start = line_start.saturating_sub(1) as usize;
    let end = line_end as usize;
    let lines: Vec<&str> = src.lines().collect();
    if start >= lines.len() || start >= end {
        return Ok(None);
    }

    let end = end.min(lines.len());
    Ok(Some(lines[start..end].join("\n")))
}

#[cfg(test)]
mod tests {
    use super::{
        MatchedTerm, SearchRecord, SearchScope, collect_files, extract_code_snippet,
        extract_matching_terms, get_tantivy_doc_field, replace_explanation_field_indices,
        search_tantivy_index, search_tantivy_index_with_explain, update_tantivy_index,
        write_tantivy_index,
    };
    use markdown2json::{CodeBlock, Section};
    use rust2json::IndexEntry;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};
    use tantivy::schema::{STORED, STRING, Schema, TEXT, Value};
    use tantivy::{Index, doc};

    fn temp_path(test_name: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system time should be after unix epoch")
            .as_nanos();
        std::env::temp_dir().join(format!("rustearch-{test_name}-{unique}"))
    }

    #[test]
    fn collects_files_using_nested_gitignore_rules_and_negations() {
        let root = temp_path("gitignore-collection");
        fs::create_dir_all(root.join("dist")).expect("dist directory should be created");
        fs::create_dir_all(root.join("docs")).expect("docs directory should be created");
        fs::write(root.join(".gitignore"), "dist/\n*.md\n!README.md\n")
            .expect("root ignore rules should be written");
        // Only .gitignore rules apply; a nested rule cannot reopen an ignored directory.
        fs::write(root.join(".ignore"), "script.py\n")
            .expect("non-Git ignore rules should be written");
        fs::write(root.join("dist/.gitignore"), "!generated.rs\n")
            .expect("rules inside an ignored directory should be written");
        // A nested negation can reopen a file when its parent directory is included.
        fs::write(root.join("docs/.gitignore"), "!keep.md\n")
            .expect("nested ignore rules should be written");
        for path in [
            "src.rs",
            "script.py",
            "README.md",
            "draft.md",
            "dist/generated.rs",
            "docs/keep.md",
            "docs/draft.md",
        ] {
            fs::write(root.join(path), "# Heading\n").expect("fixture file should be written");
        }

        let (rust_files, python_files, mut markdown_files) =
            collect_files(&root).expect("file collection should succeed");
        markdown_files.sort();
        assert_eq!(rust_files, vec![root.join("src.rs")]);
        assert_eq!(python_files, vec![root.join("script.py")]);
        assert_eq!(
            markdown_files,
            vec![root.join("README.md"), root.join("docs/keep.md")]
        );

        fs::remove_dir_all(&root).expect("fixture directory should be removed");
    }

    #[test]
    fn index_target_subdirectory_uses_parent_gitignore_rules() {
        let root = temp_path("subdirectory-gitignore");
        let subdirectory = root.join("src");
        fs::create_dir_all(&subdirectory).expect("subdirectory should be created");
        fs::write(root.join(".gitignore"), "*.rs\n")
            .expect("project ignore rules should be written");
        fs::write(subdirectory.join(".gitignore"), "!keep.rs\n")
            .expect("nested ignore rules should be written");
        fs::write(subdirectory.join("keep.rs"), "pub fn keep() {}\n")
            .expect("kept file should be written");
        fs::write(subdirectory.join("skip.rs"), "pub fn skip() {}\n")
            .expect("ignored file should be written");

        let records =
            super::index_target(&subdirectory, &root).expect("subdirectory should be indexed");
        assert!(records.iter().any(|record| matches!(
            record,
            SearchRecord::RustIndexEntry(entry) if entry.file == "src/keep.rs"
        )));
        assert!(!records.iter().any(|record| matches!(
            record,
            SearchRecord::RustIndexEntry(entry) if entry.file == "src/skip.rs"
        )));

        fs::remove_dir_all(&root).expect("fixture directory should be removed");
    }

    #[cfg(unix)]
    #[test]
    fn skips_unreadable_ignored_directory_before_descending() {
        use std::os::unix::fs::PermissionsExt;

        let root = temp_path("unreadable-ignored-directory");
        let ignored = root.join(".venv");
        fs::create_dir_all(&ignored).expect("ignored directory should be created");
        fs::write(root.join(".gitignore"), ".venv/\n").expect("ignore rules should be written");
        fs::write(root.join("visible.rs"), "fn visible() {}\n")
            .expect("visible file should be written");
        fs::set_permissions(&ignored, fs::Permissions::from_mode(0o000))
            .expect("ignored directory should be made unreadable");

        // Privileged test runners may still be able to read a mode-000 directory.
        if fs::read_dir(&ignored).is_err() {
            let (rust_files, python_files, markdown_files) =
                collect_files(&root).expect("ignored directory should be pruned");
            assert_eq!(rust_files, vec![root.join("visible.rs")]);
            assert!(python_files.is_empty());
            assert!(markdown_files.is_empty());
        }

        fs::set_permissions(&ignored, fs::Permissions::from_mode(0o700))
            .expect("ignored directory permissions should be restored");
        fs::remove_dir_all(&root).expect("fixture directory should be removed");
    }

    #[test]
    fn writes_tantivy_index_for_mixed_records() {
        let output_dir = temp_path("tantivy-index");
        let records = vec![
            SearchRecord::MarkdownSection {
                file_path: "README.md".to_string(),
                section: Section {
                    title: "Overview".to_string(),
                    level: 1,
                    body_text: vec!["search docs".to_string()],
                    code_blocks: vec![],
                    start_line: None,
                    end_line: None,
                    heading_line: None,
                },
            },
            SearchRecord::RustIndexEntry(IndexEntry {
                kind: "fn".to_string(),
                qualified_name: None,
                name: "write_tantivy_index".to_string(),
                file: "src/lib.rs".to_string(),
                line_start: 10,
                line_end: 20,
                signature: "pub fn write_tantivy_index(...)".to_string(),
                doc_summary: None,
                doc: Some("Indexes records".to_string()),
            }),
        ];

        write_tantivy_index(&records, &output_dir, None).expect("index write should succeed");

        let index = Index::open_in_dir(&output_dir).expect("index should be readable");
        let reader = index.reader().expect("reader should be created");
        let searcher = reader.searcher();
        assert_eq!(searcher.num_docs(), 2);
        let schema = index.schema();
        let record_type = schema.get_field("record_type").expect("record type field");
        let qualified_name = schema
            .get_field("qualified_name")
            .expect("qualified name field");
        let documents = searcher
            .search(
                &tantivy::query::AllQuery,
                &tantivy::collector::TopDocs::with_limit(2).order_by_score(),
            )
            .expect("documents should be searchable");
        let rust_document = documents
            .into_iter()
            .map(|(_, address)| {
                searcher
                    .doc::<tantivy::TantivyDocument>(address)
                    .expect("document should be readable")
            })
            .find(|document| {
                document
                    .get_first(record_type)
                    .and_then(|value| value.as_str())
                    == Some("rust")
            })
            .expect("Rust document should exist");
        assert!(rust_document.get_first(qualified_name).is_none());

        let _ = fs::remove_dir_all(&output_dir);
    }

    #[test]
    fn update_tantivy_index_replaces_documents_for_changed_file() {
        let output_dir = temp_path("update-index-replace");
        let initial_records = vec![SearchRecord::MarkdownSection {
            file_path: "README.md".to_string(),
            section: Section {
                title: "Old title".to_string(),
                level: 1,
                body_text: vec!["old body".to_string()],
                code_blocks: vec![],
                start_line: None,
                end_line: None,
                heading_line: None,
            },
        }];
        write_tantivy_index(&initial_records, &output_dir, None)
            .expect("index write should succeed");

        let updated_records = vec![SearchRecord::MarkdownSection {
            file_path: "README.md".to_string(),
            section: Section {
                title: "New title".to_string(),
                level: 1,
                body_text: vec!["new body".to_string()],
                code_blocks: vec![],
                start_line: None,
                end_line: None,
                heading_line: None,
            },
        }];

        update_tantivy_index(
            &updated_records,
            &output_dir,
            None,
            &["README.md".to_string()],
        )
        .expect("index update should succeed");

        let old_hits = search_tantivy_index(&output_dir, "old", 10, SearchScope::All)
            .expect("search should succeed");
        assert!(old_hits.is_empty());

        let new_hits = search_tantivy_index(&output_dir, "new", 10, SearchScope::All)
            .expect("search should succeed");
        assert_eq!(new_hits.len(), 1);
        assert_eq!(new_hits[0].title.as_deref(), Some("New title"));

        let _ = fs::remove_dir_all(&output_dir);
    }

    #[test]
    fn update_tantivy_index_deletes_stale_documents_when_changed_file_has_no_records() {
        let output_dir = temp_path("update-index-delete-only");
        let initial_records = vec![SearchRecord::MarkdownSection {
            file_path: "README.md".to_string(),
            section: Section {
                title: "Old title".to_string(),
                level: 1,
                body_text: vec!["old body".to_string()],
                code_blocks: vec![],
                start_line: None,
                end_line: None,
                heading_line: None,
            },
        }];
        write_tantivy_index(&initial_records, &output_dir, None)
            .expect("index write should succeed");

        update_tantivy_index(&[], &output_dir, None, &["README.md".to_string()])
            .expect("index update should succeed");

        let hits = search_tantivy_index(&output_dir, "old", 10, SearchScope::All)
            .expect("search should succeed");
        assert!(hits.is_empty());

        let _ = fs::remove_dir_all(&output_dir);
    }

    #[test]
    fn rejects_non_empty_output_directory() {
        let output_dir = temp_path("non-empty");
        fs::create_dir_all(&output_dir).expect("output dir should be created");
        fs::write(output_dir.join("existing.txt"), "do not overwrite")
            .expect("fixture file should be written");

        let result = write_tantivy_index(&[], &output_dir, None);

        assert!(result.is_err());
        let message = format!("{}", result.expect_err("should fail"));
        assert!(message.contains("must be empty"));

        let _ = fs::remove_dir_all(&output_dir);
    }

    #[test]
    fn extracts_code_snippet_using_line_bounds() {
        let fixture_root = Path::new("tests/fixtures/simple_project");
        let entry = IndexEntry {
            kind: "fn".to_string(),
            qualified_name: None,
            name: "add_one".to_string(),
            file: "src/lib.rs".to_string(),
            line_start: 4,
            line_end: 6,
            signature: "pub fn add_one(value: i32) -> i32".to_string(),
            doc_summary: None,
            doc: None,
        };

        let snippet =
            extract_code_snippet(fixture_root, &entry.file, entry.line_start, entry.line_end)
                .expect("snippet extraction should succeed")
                .expect("snippet should exist");

        assert!(snippet.contains("pub fn add_one"));
        assert!(!snippet.contains("#[cfg(test)]"));
    }

    #[test]
    fn searches_tantivy_index_and_returns_hit_metadata() {
        let output_dir = temp_path("search-index");
        let records = vec![
            SearchRecord::MarkdownSection {
                file_path: "README.md".to_string(),
                section: Section {
                    title: "Getting started".to_string(),
                    level: 1,
                    body_text: vec!["tantivy quickstart guide".to_string()],
                    code_blocks: vec![],
                    start_line: None,
                    end_line: None,
                    heading_line: None,
                },
            },
            SearchRecord::RustIndexEntry(IndexEntry {
                kind: "fn".to_string(),
                qualified_name: None,
                name: "search_tantivy_index".to_string(),
                file: "src/lib.rs".to_string(),
                line_start: 100,
                line_end: 110,
                signature: "pub fn search_tantivy_index(...)".to_string(),
                doc_summary: None,
                doc: Some("Run tantivy query and return hits".to_string()),
            }),
        ];
        write_tantivy_index(&records, &output_dir, None).expect("index write should succeed");

        let markdown_hits = search_tantivy_index(&output_dir, "quickstart", 10, SearchScope::All)
            .expect("search should succeed");

        assert_eq!(markdown_hits.len(), 1);
        assert_eq!(markdown_hits[0].record_type, "markdown");
        assert_eq!(markdown_hits[0].file_path, "README.md");
        assert_eq!(markdown_hits[0].title.as_deref(), Some("Getting started"));
        assert_eq!(markdown_hits[0].line_start, None);
        assert_eq!(markdown_hits[0].line_end, None);
        assert_eq!(markdown_hits[0].heading_line, None);

        let rust_hits =
            search_tantivy_index(&output_dir, "search_tantivy_index", 10, SearchScope::All)
                .expect("search should succeed");
        assert_eq!(rust_hits.len(), 1);
        assert_eq!(rust_hits[0].record_type, "rust");
        assert_eq!(rust_hits[0].line_start, Some(100));
        assert_eq!(rust_hits[0].line_end, Some(110));
        assert_eq!(rust_hits[0].heading_line, None);

        let _ = fs::remove_dir_all(&output_dir);
    }

    #[test]
    fn searches_rust_impl_functions_by_qualified_name() {
        let project_root = temp_path("rust-qualified-name-project");
        fs::create_dir_all(&project_root).unwrap();
        fs::write(
            project_root.join("lib.rs"),
            concat!(
                "mod clients {\n",
                "    struct Client;\n",
                "    impl Client {\n",
                "        /// Retrieves items.\n",
                "        pub fn fetch(&self) {}\n",
                "    }\n",
                "    trait Fetch { fn fetch(&self); }\n",
                "    impl Fetch for Client {\n",
                "        fn fetch(&self) {}\n",
                "    }\n",
                "    struct OtherClient;\n",
                "    impl OtherClient { fn fetch(&self) {} }\n",
                "}\n",
            ),
        )
        .unwrap();
        fs::write(
            project_root.join("loader.py"),
            "class Loader:\n    def load(self):\n        pass\n",
        )
        .unwrap();

        let records = super::index_project(&project_root).unwrap();
        let serialized = serde_json::to_string(&records).unwrap();
        let records: Vec<SearchRecord> = serde_json::from_str(&serialized).unwrap();
        assert!(records.iter().any(|record| matches!(
            record,
            SearchRecord::RustIndexEntry(entry)
                if entry.kind == "impl" && entry.name == "Client"
        )));

        let index = project_root.join("index");
        write_tantivy_index(&records, &index, Some(&project_root)).unwrap();
        let search = |query| search_tantivy_index(&index, query, 10, SearchScope::All).unwrap();

        let phrase_hits = search(r#""client fetch""#);
        assert!(
            phrase_hits
                .iter()
                .any(|hit| hit.qualified_name.as_deref() == Some("Client::fetch"))
        );
        assert!(search(r#""fetch client""#).is_empty());
        assert_eq!(search(r#""client fetch"^2"#).len(), phrase_hits.len());

        let hits = search(r#"qualified_name:"Client::fetch""#);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].qualified_name.as_deref(), Some("Client::fetch"));
        assert_eq!(hits[0].file_path, "lib.rs");
        assert_eq!(hits[0].line_start, Some(4));
        assert_eq!(hits[0].line_end, Some(5));
        assert_eq!(hits[0].signature.as_deref(), Some("pub fn fetch (& self)"));
        assert_eq!(
            search(r#"qualified_name:"<Client as Fetch>::fetch""#).len(),
            1
        );
        assert_eq!(search("name:fetch").len(), 3);
        assert!(search(r#"qualified_name:"client::fetch""#).is_empty());
        assert!(search("qualified_name:fetch").is_empty());
        for (query, qualified_name) in [
            ("client fetch", "Client::fetch"),
            ("loader load", "Loader.load"),
        ] {
            let hits =
                search_tantivy_index_with_explain(&index, query, 10, SearchScope::All, true, 2.0)
                    .unwrap();
            let hit = hits
                .iter()
                .find(|hit| hit.hit.qualified_name.as_deref() == Some(qualified_name))
                .unwrap();
            for term in query.split_whitespace() {
                assert!(hit.explanation_short.contains(&MatchedTerm {
                    field: "qualified_name_terms".to_string(),
                    term: term.to_string(),
                }));
            }
        }
        assert!(
            search_tantivy_index(&index, "client fetch", 10, SearchScope::Doc)
                .unwrap()
                .is_empty()
        );

        let doc_hits = search_tantivy_index(&index, "retrieve", 10, SearchScope::Doc).unwrap();
        assert_eq!(doc_hits.len(), 1);
        assert_eq!(doc_hits[0].qualified_name.as_deref(), Some("Client::fetch"));

        let _ = fs::remove_dir_all(&project_root);
    }

    #[test]
    fn searches_rust_name_case_sensitively() {
        let output_dir = temp_path("search-index-rust-name-case-sensitive");
        let records = vec![SearchRecord::RustIndexEntry(IndexEntry {
            kind: "struct".to_string(),
            qualified_name: None,
            name: "SearchClient".to_string(),
            file: "src/lib.rs".to_string(),
            line_start: 1,
            line_end: 1,
            signature: "pub struct SearchClient;".to_string(),
            doc_summary: None,
            doc: None,
        })];
        write_tantivy_index(&records, &output_dir, None).expect("index write should succeed");

        let hits = search_tantivy_index(&output_dir, "name:SearchClient", 10, SearchScope::All)
            .expect("search should succeed");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].record_type, "rust");
        assert_eq!(hits[0].name.as_deref(), Some("SearchClient"));

        for query in [
            "name:searchclient",
            "name:SEARCHCLIENT",
            "name:searchClient",
        ] {
            let hits = search_tantivy_index(&output_dir, query, 10, SearchScope::All)
                .expect("search should succeed");
            assert!(hits.is_empty(), "name should not match {query}");
        }

        let _ = fs::remove_dir_all(&output_dir);
    }

    #[test]
    fn searches_tantivy_index_with_doc_scope_excludes_code_and_signature() {
        let output_dir = temp_path("search-index-doc-scope");
        let records = vec![
            SearchRecord::MarkdownSection {
                file_path: "README.md".to_string(),
                section: Section {
                    title: "Getting started".to_string(),
                    level: 1,
                    body_text: vec!["tantivy quickstart guide".to_string()],
                    code_blocks: vec![],
                    start_line: None,
                    end_line: None,
                    heading_line: None,
                },
            },
            SearchRecord::RustIndexEntry(IndexEntry {
                kind: "fn".to_string(),
                qualified_name: None,
                name: "search_tantivy_index".to_string(),
                file: "src/lib.rs".to_string(),
                line_start: 100,
                line_end: 110,
                signature: "pub fn search_tantivy_index(...)".to_string(),
                doc_summary: None,
                doc: Some("Run tantivy query and return hits".to_string()),
            }),
        ];
        write_tantivy_index(&records, &output_dir, None).expect("index write should succeed");

        let code_hits =
            search_tantivy_index(&output_dir, "search_tantivy_index", 10, SearchScope::Doc)
                .expect("search should succeed");
        assert!(code_hits.is_empty());

        let docs_hits = search_tantivy_index(&output_dir, "quickstart", 10, SearchScope::Doc)
            .expect("search should succeed");
        assert_eq!(docs_hits.len(), 1);
        assert_eq!(docs_hits[0].record_type, "markdown");

        // Isolate each field so other matches cannot affect the score comparison.
        let score = |query, scope| {
            let hits = search_tantivy_index(&output_dir, query, 10, scope).unwrap();
            assert_eq!(hits.len(), 1);
            hits[0].score
        };
        let all_body = score("body_text:tantivy", SearchScope::All);
        let scoped_body = score("body_text:tantivy", SearchScope::Doc);
        assert!(all_body > 0.0);
        assert!((scoped_body / all_body - 1.5).abs() < 1e-5);
        assert_eq!(
            score("doc:tantivy", SearchScope::All),
            score("doc:tantivy", SearchScope::Doc)
        );

        let _ = fs::remove_dir_all(&output_dir);
    }

    #[test]
    fn search_tantivy_index_uses_stemmed_doc_analyzer_for_doc_scope_fields() {
        let output_dir = temp_path("search-index-stemmed-doc-fields");
        let records = vec![SearchRecord::MarkdownSection {
            file_path: "README.md".to_string(),
            section: Section {
                title: "Overview".to_string(),
                level: 1,
                body_text: vec!["libraries are easy to search".to_string()],
                code_blocks: vec![],
                start_line: None,
                end_line: None,
                heading_line: None,
            },
        }];

        write_tantivy_index(&records, &output_dir, None).expect("index write should succeed");

        let hits = search_tantivy_index(&output_dir, "library", 10, SearchScope::Doc)
            .expect("search should succeed");

        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].record_type, "markdown");

        let _ = fs::remove_dir_all(&output_dir);
    }

    #[test]
    fn searches_tantivy_index_returns_markdown_line_metadata() {
        let output_dir = temp_path("search-index-markdown-lines");
        let records = vec![SearchRecord::MarkdownSection {
            file_path: "README.md".to_string(),
            section: Section {
                title: "Quickstart".to_string(),
                level: 2,
                body_text: vec!["how to start quickly".to_string()],
                code_blocks: vec![],
                start_line: Some(10),
                end_line: Some(24),
                heading_line: Some(12),
            },
        }];

        write_tantivy_index(&records, &output_dir, None).expect("index write should succeed");

        let hits = search_tantivy_index(&output_dir, "quickly", 10, SearchScope::All)
            .expect("search should succeed");

        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].record_type, "markdown");
        assert_eq!(hits[0].line_start, Some(10));
        assert_eq!(hits[0].line_end, Some(24));
        assert_eq!(hits[0].heading_line, Some(12));

        let _ = fs::remove_dir_all(&output_dir);
    }

    #[test]
    fn search_tantivy_index_prioritizes_title_and_name_matches() {
        let output_dir = temp_path("search-index-title-name-boost");
        let records = vec![
            SearchRecord::MarkdownSection {
                file_path: "README.md".to_string(),
                section: Section {
                    title: "Boost target".to_string(),
                    level: 1,
                    body_text: vec!["background context".to_string()],
                    code_blocks: vec![],
                    start_line: None,
                    end_line: None,
                    heading_line: None,
                },
            },
            SearchRecord::MarkdownSection {
                file_path: "GUIDE.md".to_string(),
                section: Section {
                    title: "Unrelated".to_string(),
                    level: 1,
                    body_text: vec!["boost target".to_string()],
                    code_blocks: vec![],
                    start_line: None,
                    end_line: None,
                    heading_line: None,
                },
            },
        ];

        write_tantivy_index(&records, &output_dir, None).expect("index write should succeed");

        let hits = search_tantivy_index(&output_dir, "boost target", 10, SearchScope::All)
            .expect("search should succeed");

        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].file_path, "README.md");
        assert!(hits[0].score > hits[1].score);

        let best = search_tantivy_index(&output_dir, "boost target", 1, SearchScope::All)
            .expect("limited search should succeed");
        assert_eq!(best.len(), 1);
        assert_eq!(best[0].file_path, hits[0].file_path);

        let _ = fs::remove_dir_all(&output_dir);
    }

    #[test]
    fn search_tantivy_index_prioritizes_high_fields_over_code() {
        let output_dir = temp_path("search-index-high-over-code-boost");
        let records = vec![
            SearchRecord::MarkdownSection {
                file_path: "high.md".to_string(),
                section: Section {
                    title: "Reference".to_string(),
                    level: 2,
                    body_text: vec!["background".to_string()],
                    code_blocks: vec![],
                    start_line: None,
                    end_line: None,
                    heading_line: None,
                },
            },
            SearchRecord::MarkdownSection {
                file_path: "medium.md".to_string(),
                section: Section {
                    title: "Code example".to_string(),
                    level: 2,
                    body_text: vec!["background".to_string()],
                    code_blocks: vec![CodeBlock {
                        lang: Some("rust".to_string()),
                        meta: None,
                        value: "boost_target".to_string(),
                        start_line: None,
                        end_line: None,
                    }],
                    start_line: None,
                    end_line: None,
                    heading_line: None,
                },
            },
        ];

        let rust_record = SearchRecord::RustIndexEntry(IndexEntry {
            kind: "fn".to_string(),
            qualified_name: None,
            name: "helper".to_string(),
            file: "src/lib.rs".to_string(),
            line_start: 1,
            line_end: 1,
            signature: "pub fn boost_target()".to_string(),
            doc_summary: None,
            doc: None,
        });
        let mut records = records;
        records.push(rust_record);
        write_tantivy_index(&records, &output_dir, None).expect("index write should succeed");

        let hits = search_tantivy_index(&output_dir, "boost_target", 10, SearchScope::All)
            .expect("search should succeed");

        assert!(!hits.is_empty());
        assert_eq!(hits[0].file_path, "src/lib.rs");

        let _ = fs::remove_dir_all(&output_dir);
    }

    #[test]
    fn signature_boost_increases_signature_match_score() {
        let output_dir = temp_path("search-index-signature-boost");
        let records = vec![SearchRecord::RustIndexEntry(IndexEntry {
            kind: "fn".to_string(),
            qualified_name: None,
            name: "helper".to_string(),
            file: "src/lib.rs".to_string(),
            line_start: 1,
            line_end: 1,
            signature: "pub fn target()".to_string(),
            doc_summary: None,
            doc: None,
        })];
        write_tantivy_index(&records, &output_dir, None).expect("index write should succeed");

        let scores: Vec<_> = [2.0, 3.0, 4.0]
            .into_iter()
            .map(|boost| {
                let hits = search_tantivy_index_with_explain(
                    &output_dir,
                    "target",
                    10,
                    SearchScope::All,
                    false,
                    boost,
                )
                .expect("search should succeed");
                assert_eq!(hits.len(), 1);
                hits[0].hit.score
            })
            .collect();
        assert!(scores[0] < scores[1] && scores[1] < scores[2]);

        let default_hits = search_tantivy_index(&output_dir, "target", 10, SearchScope::All)
            .expect("default search should succeed");
        assert_eq!(default_hits[0].score, scores[0]);

        let err = search_tantivy_index_with_explain(
            &output_dir,
            "target",
            10,
            SearchScope::All,
            false,
            5.0,
        )
        .expect_err("unsupported signature boost should fail");
        assert!(err.to_string().contains("signature boost must be"));

        let _ = fs::remove_dir_all(&output_dir);
    }

    #[test]
    fn search_tantivy_index_with_explain_limits_explanations_to_top_four() {
        let output_dir = temp_path("search-index-with-explain");
        let records = vec![
            SearchRecord::MarkdownSection {
                file_path: "one.md".to_string(),
                section: Section {
                    title: "One".to_string(),
                    level: 1,
                    body_text: vec!["quickstart".to_string()],
                    code_blocks: vec![],
                    start_line: None,
                    end_line: None,
                    heading_line: None,
                },
            },
            SearchRecord::MarkdownSection {
                file_path: "two.md".to_string(),
                section: Section {
                    title: "Two".to_string(),
                    level: 1,
                    body_text: vec!["quickstart".to_string()],
                    code_blocks: vec![],
                    start_line: None,
                    end_line: None,
                    heading_line: None,
                },
            },
            SearchRecord::MarkdownSection {
                file_path: "three.md".to_string(),
                section: Section {
                    title: "Three".to_string(),
                    level: 1,
                    body_text: vec!["quickstart".to_string()],
                    code_blocks: vec![],
                    start_line: None,
                    end_line: None,
                    heading_line: None,
                },
            },
            SearchRecord::MarkdownSection {
                file_path: "four.md".to_string(),
                section: Section {
                    title: "Four".to_string(),
                    level: 1,
                    body_text: vec!["quickstart".to_string()],
                    code_blocks: vec![],
                    start_line: None,
                    end_line: None,
                    heading_line: None,
                },
            },
            SearchRecord::MarkdownSection {
                file_path: "five.md".to_string(),
                section: Section {
                    title: "Five".to_string(),
                    level: 1,
                    body_text: vec!["quickstart".to_string()],
                    code_blocks: vec![],
                    start_line: None,
                    end_line: None,
                    heading_line: None,
                },
            },
        ];
        write_tantivy_index(&records, &output_dir, None).expect("index write should succeed");

        let hits = search_tantivy_index_with_explain(
            &output_dir,
            "quickstart",
            10,
            SearchScope::All,
            true,
            2.0,
        )
        .expect("search should succeed");

        assert_eq!(hits.len(), 5);
        assert!(hits[0].explanation.is_some());
        assert!(hits[1].explanation.is_some());
        assert!(hits[2].explanation.is_some());
        assert!(hits[3].explanation.is_some());
        assert!(hits[4].explanation.is_none());
        assert_eq!(
            hits[0].explanation_short,
            vec![MatchedTerm {
                term: "quickstart".to_string(),
                field: "body_text".to_string(),
            }]
        );
        assert!(hits[4].explanation_short.is_empty());

        let _ = fs::remove_dir_all(&output_dir);
    }

    #[test]
    fn replace_explanation_field_indices_uses_schema_field_names() {
        let mut schema_builder = Schema::builder();
        schema_builder.add_text_field("title", TEXT | STORED);
        schema_builder.add_text_field("body_text", TEXT | STORED);
        let schema = schema_builder.build();

        let explanation = "TermQuery(Term(field=0, type=Str, text=quickstart)) and field=42";
        let replaced = replace_explanation_field_indices(explanation, &schema)
            .expect("field replacement should succeed");

        assert!(replaced.contains("field=title"));
        assert!(replaced.contains("field=42"));
        assert!(!replaced.contains("field=0"));
    }

    #[test]
    fn extract_matching_terms_returns_terms_with_schema_field_names() {
        let mut schema_builder = Schema::builder();
        schema_builder.add_text_field("title", TEXT | STORED);
        schema_builder.add_text_field("body_text", TEXT | STORED);
        let schema = schema_builder.build();
        let explanation = r#"
            "Term=Term(field=0, type=Str, \"quickstart\")"
            "Term=Term(field=1, type=Str, \"guide\")"
        "#;

        assert_eq!(
            extract_matching_terms(explanation, &schema),
            vec![
                MatchedTerm {
                    term: "quickstart".to_string(),
                    field: "title".to_string(),
                },
                MatchedTerm {
                    term: "guide".to_string(),
                    field: "body_text".to_string(),
                },
            ]
        );
    }

    #[test]
    fn extract_matching_terms_ignores_malformed_and_unknown_fields() {
        let mut schema_builder = Schema::builder();
        schema_builder.add_text_field("title", TEXT | STORED);
        let schema = schema_builder.build();
        let explanation = concat!(
            "Term(field=invalid, type=Str, \\\"bad-id\\\")\n",
            "Term(field=8, type=Str, \\\"unknown-field\\\")\n",
            "Term(field=0, type=Str)"
        );

        assert!(extract_matching_terms(explanation, &schema).is_empty());
    }

    #[test]
    fn gets_tantivy_doc_field_from_schema() {
        let mut schema_builder = Schema::builder();
        let title = schema_builder.add_text_field("title", TEXT | STORED);
        let schema = schema_builder.build();

        let field = get_tantivy_doc_field(&schema, "title").expect("field should exist");

        assert_eq!(field, title);
    }

    #[test]
    fn get_tantivy_doc_field_returns_error_for_missing_field() {
        let schema = Schema::builder().build();

        let result = get_tantivy_doc_field(&schema, "missing");

        assert!(result.is_err());
        let message = format!("{}", result.expect_err("should fail"));
        assert!(message.contains("failed to read field 'missing'"));
    }

    #[test]
    fn search_tantivy_index_does_not_require_line_fields() {
        let output_dir = temp_path("search-index-no-line-fields");

        let mut schema_builder = Schema::builder();
        let record_type = schema_builder.add_text_field("record_type", STRING | STORED);
        let file_path = schema_builder.add_text_field("file_path", STRING | STORED);
        let title = schema_builder.add_text_field("title", TEXT | STORED);
        let name = schema_builder.add_text_field("name", STRING | STORED);
        let kind = schema_builder.add_text_field("kind", STRING | STORED);
        let signature = schema_builder.add_text_field("signature", TEXT | STORED);
        let body_text = schema_builder.add_text_field("body_text", TEXT | STORED);
        let doc_field = schema_builder.add_text_field("doc", TEXT | STORED);
        let code_field = schema_builder.add_text_field("code", TEXT | STORED);
        let schema = schema_builder.build();

        fs::create_dir_all(&output_dir).expect("output dir should be created");
        let index = Index::create_in_dir(&output_dir, schema).expect("index should be created");
        let mut writer = index.writer(15_000_000).expect("writer should be created");
        writer
            .add_document(doc!(
                record_type => "markdown",
                file_path => "README.md",
                title => "Quickstart",
                body_text => "search content",
                name => "",
                kind => "",
                signature => "",
                doc_field => "",
                code_field => "",
            ))
            .expect("document should be added");
        writer.commit().expect("index should commit");
        writer
            .wait_merging_threads()
            .expect("merge threads should finish");

        let hits = search_tantivy_index(&output_dir, "quickstart", 5, SearchScope::All)
            .expect("search should succeed");

        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].record_type, "markdown");
        assert_eq!(hits[0].file_path, "README.md");
        assert_eq!(hits[0].line_start, None);
        assert_eq!(hits[0].line_end, None);
        assert_eq!(hits[0].heading_line, None);

        let _ = fs::remove_dir_all(&output_dir);
    }

    #[test]
    fn search_tantivy_index_fails_for_missing_directory() {
        let missing_dir = temp_path("missing-search-index");

        let result = search_tantivy_index_with_explain(
            &missing_dir,
            "anything",
            10,
            SearchScope::All,
            false,
            2.0,
        );

        assert!(result.is_err());
        let message = format!("{}", result.expect_err("should fail"));
        assert!(message.contains("does not exist"));
    }

    #[test]
    fn search_tantivy_index_rejects_negative_limit() {
        let output_dir = temp_path("search-index-negative-limit");
        let records = vec![SearchRecord::MarkdownSection {
            file_path: "README.md".to_string(),
            section: Section {
                title: "Getting started".to_string(),
                level: 1,
                body_text: vec!["tantivy quickstart guide".to_string()],
                code_blocks: vec![],
                start_line: None,
                end_line: None,
                heading_line: None,
            },
        }];
        write_tantivy_index(&records, &output_dir, None).expect("index write should succeed");

        let result = search_tantivy_index_with_explain(
            &output_dir,
            "quickstart",
            -1,
            SearchScope::All,
            false,
            2.0,
        );

        assert!(result.is_err());
        let message = format!("{}", result.expect_err("negative limit should fail"));
        assert!(message.contains("at least 1"));

        let _ = fs::remove_dir_all(&output_dir);
    }

    #[test]
    fn search_tantivy_index_rejects_zero_limit() {
        let output_dir = temp_path("search-index-zero-limit");
        let records = vec![SearchRecord::MarkdownSection {
            file_path: "README.md".to_string(),
            section: Section {
                title: "Getting started".to_string(),
                level: 1,
                body_text: vec!["tantivy quickstart guide".to_string()],
                code_blocks: vec![],
                start_line: None,
                end_line: None,
                heading_line: None,
            },
        }];
        write_tantivy_index(&records, &output_dir, None).expect("index write should succeed");

        let result = search_tantivy_index_with_explain(
            &output_dir,
            "quickstart",
            0,
            SearchScope::All,
            false,
            2.0,
        );

        assert!(result.is_err());
        let message = format!("{}", result.expect_err("zero limit should fail"));
        assert!(message.contains("at least 1"));

        let _ = fs::remove_dir_all(&output_dir);
    }
}
