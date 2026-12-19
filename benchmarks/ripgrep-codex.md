# Sandbox-local ripgrep search benchmark

This benchmark compares local `srcsearch` and `rg` retrieval for three
questions about ripgrep and 10 queries for Rust implementations and method
definitions. The first two questions come from the ripgrep examples in the
main README. The third is an exact-string control.

## Corpus and setup

Use a clean ripgrep checkout at `3fce3b5bb0236da2df6d99672afb8a719642eca7`
in `.benchmark/ripgrep`. Build a fresh index once.

```sh
cargo build
bench_index=$(mktemp -d)
srcsearch_bin=$(realpath target/debug/srcsearch)
"$srcsearch_bin" index -p .benchmark/ripgrep -o "$bench_index"
cd .benchmark/ripgrep
```

Run all searches from the ripgrep directory against the same index.

## Tasks and fixed first queries

| Task | Question | `rg` query | `srcsearch` query | Answer location |
| --- | --- | --- | --- | --- |
| 1. Cross-line search | Where are the strategy chosen and the multiline search performed? | `rg -n -i 'multiline.*search' .` | `"$srcsearch_bin" search -i "$bench_index" -q 'multiline AND search' -l 10` | `crates/searcher/src/searcher/mod.rs` around 769–792 and `crates/searcher/src/searcher/glue.rs` around 142–210 |
| 2. File types | Where does the guide explain searching files, especially filtering by file type with `--type`? | `rg -n -i 'search.*file' -g '*.md' .` | `"$srcsearch_bin" search -i "$bench_index" -s doc -q 'search for file' -l 10` | `GUIDE.md` section “Manual filtering: file types,” starting at 324; `--type rust` is shown around 337–345 |
| 3. Exact error | Where is `unrecognized flag --` constructed, and how is a suggestion added? | `rg -n -F 'unrecognized flag --' .` | `"$srcsearch_bin" search -i "$bench_index" -q 'unrecognized flag' -l 10` | `crates/core/flags/parse.rs` around 265–269 |

Score ranks from 1. A `srcsearch` hit counts when its entity or Markdown
section contains the answer. An `rg` hit counts when its line falls within
that entity or section. Record the first qualifying hit for each answer
location, including both locations for the cross-line search. File traversal
order can affect `rg` ranks.

## Type and method searches

Run the following commands for each distinct pair in the
[results table](#type-and-method-queries). Set `type_name` and `method`
to the two words in the query.

```sh
type_name=SearcherBuilder
method=build
rg -n -i "${type_name}.*${method}" -g '*.rs' .
"$srcsearch_bin" search -i "$bench_index" -q "$type_name $method" -l 10
```

Score the enclosing `impl` block and the method definition separately. A
dash means the target was absent as a separate hit in the top 10. The two
`RegexMatcherBuilder build` rows score different files from the same
search and share one `rg` line count.

## Current baseline

Verified on 2026-12-19 with a clean `srcsearch` debug build at commit
`5f5e9f0bd6b9147d8bcb38ae112560bfcd0a32dc`, a fresh index of the pinned
ripgrep checkout, and `rg` 16.0.0 (revision `669cb4c755`). Each `srcsearch`
query used the default signature boost of `2.0` and returned 10 hits.
Two runs reproduced all 26 scored `srcsearch` results, including targets
absent from the top 10, and the scored `rg` ranks and hit counts.

### Fixed first queries

| Task | `srcsearch` target ranks | `rg` target ranks in this run | `rg` lines |
| --- | --- | --- | ---: |
| 1. Cross-line search | `glue.rs` 2; `mod.rs` 4 | No line in either implementation unit | 13 |
| 2. File types | “Manual filtering: file types” section 4 | First line in the section at result 8 | 54 |
| 3. Exact error | Error construction absent from the top 10 | Error construction at result 1 | 1 |

### Type and method queries

| Query | Source file | Impl line | Method line | Impl rank | Method rank | `rg` lines |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| `SearcherBuilder build` | `crates/searcher/src/searcher/mod.rs` | 308 | 315 | 2 | — | 7 |
| `OverrideBuilder add` | `crates/ignore/src/overrides.rs` | 119 | 142 | 1 | — | 1 |
| `SummaryBuilder build` | `crates/printer/src/summary.rs` | 151 | 175 | 1 | — | 3 |
| `WalkBuilder add` | `crates/ignore/src/walk.rs` | 545 | 722 | 1 | — | 3 |
| `WalkParallel run` | `crates/ignore/src/walk.rs` | 1424 | 1428 | 2 | — | 0 |
| `Types matched` | `crates/ignore/src/types.rs` | 224 | 263 | 2 | — | 2 |
| `Gitignore matched` | `crates/ignore/src/gitignore.rs` | 90 | 202 | 2 | — | 6 |
| `RegexMatcherBuilder build` | `crates/regex/src/matcher.rs` | 34 | 45 | 2 | — | 19 |
| `RegexMatcherBuilder build` | `crates/pcre2/src/matcher.rs` | 20 | 37 | 3 | — | 19 |
| `GlobMatcher is_match` | `crates/globset/src/glob.rs` | 140 | 142 | 1 | — | 0 |
| `GlobSet is_match` | `crates/globset/src/lib.rs` | 314 | 342 | 2 | — | 0 |

All 11 `impl` blocks ranked in the top three. Every method definition was
outside the top 10 as a separate `srcsearch` hit. The `rg` matches contained
no method definitions.
