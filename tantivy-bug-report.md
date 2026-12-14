# Tantivy 0.25.0 panics when explaining a phrase that matches only one field

A search for `"client fetch"` returns a valid hit. Calling `Query::explain` on
that hit can panic in a debug build when another field contains both terms in
reverse order. The second field needs both terms so Tantivy creates a phrase
scorer for it.

## Standalone reproducer

Create a temporary Rust project with Tantivy pinned to the affected version.

```sh
cargo new --bin tantivy-phrase-repro
cd tantivy-phrase-repro
cargo add tantivy@=0.25.0
```

Replace `src/main.rs` with the following code.

```rust
use tantivy::collector::TopDocs;
use tantivy::query::QueryParser;
use tantivy::schema::{Schema, TEXT};
use tantivy::{doc, Index, TantivyDocument};

fn main() -> tantivy::Result<()> {
    let mut schema = Schema::builder();
    let name = schema.add_text_field("name", TEXT);
    let signature = schema.add_text_field("signature", TEXT);
    let index = Index::create_in_ram(schema.build());
    let mut writer = index.writer::<TantivyDocument>(50_000_000)?;
    writer.add_document(doc!(
        name => "client fetch",
        signature => "fetch client",
    ))?;
    writer.commit()?;

    let reader = index.reader()?;
    let searcher = reader.searcher();
    let parser = QueryParser::for_index(&index, vec![name, signature]);
    let query = parser.parse_query(r#""client fetch""#)?;
    let hits = searcher.search(&query, &TopDocs::with_limit(1))?;
    assert_eq!(hits.len(), 1);
    let explanation = query.explain(&searcher, hits[0].1)?;
    println!("{explanation:#?}");
    Ok(())
}
```

Run with debug assertions enabled.

```sh
RUST_BACKTRACE=1 cargo run
```

**Expected behavior** — Search returns one hit. Its explanation includes the
matching `name` clause and skips the nonmatching `signature` clause.

**Observed in srcsearch** — Search succeeds, then explanation panics at
[`phrase_scorer.rs:523`](https://github.com/quickwit-oss/tantivy/blob/0.25.0/src/query/phrase_query/phrase_scorer.rs#L523).

```text
assertion failed: target >= self.doc()
```

As a control, change `signature` to `"client fetch"` so both clauses match,
or remove `signature` from the parser's default fields.

## Reproducing through srcsearch

Run these commands from the srcsearch repository at commit `8ff4ca8`, before
the workaround. The single quotes around the query preserve the literal
double quotes passed to the parser.

```sh
work=$(mktemp -d)
mkdir "$work/project"
cat > "$work/project/lib.rs" <<'RS'
struct Client;
impl Client {
    pub fn fetch(&self, client: Client) {}
}
RS
cargo run -- index --project-root "$work/project" --output-dir "$work/index"
RUST_BACKTRACE=1 cargo run -- search --index-dir "$work/index" --query '"client fetch"' --json
RUST_BACKTRACE=1 cargo run -- search --index-dir "$work/index" --query '"client fetch"' --json --explain
```

The qualified name `Client::fetch` supplies the matching phrase. The signature
puts `fetch` before `client`. Both CLI modes request explanations for the first
four hits to build short match summaries. With the workaround, both commands
return `Client::fetch`. The CLI regression test is
`cli_search_explains_quoted_phrase_matching_only_qualified_name` in
[tests/index_tests.rs](tests/index_tests.rs).

## Likely cause and proposed upstream fix

`BooleanWeight::explain` asks each positive clause for an explanation and
ignores errors from nonmatching clauses. In the signature field, the phrase
scorer has already reached `TERMINATED` because no document matches the phrase.
`PhraseWeight::explain` calls `scorer.seek(doc)` for document 0. This attempts
a backward seek and triggers the debug assertion before the clause can return
its usual nonmatch error.

In `PhraseWeight::explain`, check the scorer's current document before seeking.

```rust
if scorer.doc() > doc || scorer.seek(doc) != doc {
    return Err(does_not_match(doc));
}
```

This also covers a scorer positioned on a later matching document. An upstream
regression test should check both cases and verify that the matching clause
still contributes its explanation.
