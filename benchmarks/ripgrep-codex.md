# Sandbox-local ripgrep search benchmark

This small benchmark checks whether `srcsearch` returns useful starting points
for three questions a coding agent might ask about ripgrep. It runs only local
search commands; no separate Codex process, network access, or sandbox
exception is needed. It measures **retrieval**, not Codex answer quality or
the number of tool calls Codex would choose to make.

The first two questions come from the ripgrep examples in the main README:
finding a Rust implementation whose clues are spread across an entity, and
finding documentation when the exact wording is unknown. The third is an exact
string control. The paired queries are fixed in advance so the run is
repeatable. They are examples of reasonable first queries, not optimized
search strategies for either tool.

## Corpus and setup

- ripgrep: `.benchmark/ripgrep`, commit
  `3fce3b5bb0236da2df6d99672afb8a719642eca7`. ripgrep is assumed to be checked out in `.benchmark/ripgrep`.
- srcsearch: `0.2.0`, built from this checkout
- `rg`: record the installed version and compare it with the [current baseline](#current-baseline).
- Build the index once, then run all
  searches from the ripgrep directory against that same index.

```sh
cargo build
bench_index=$(mktemp -d)
target/debug/srcsearch index -p .benchmark/ripgrep -o "$bench_index"
cd .benchmark/ripgrep
srcsearch_bin=$(realpath ../../target/debug/srcsearch)
```

Use the *absolute* path to `bench_index` from the setup shell in every
`srcsearch` command. The index command accepts an empty directory.

## Tasks and fixed first queries

| Task | Question | `rg` query | `srcsearch` query | Answer location |
| --- | --- | --- | --- | --- |
| 1. Cross-line search | Where are the strategy chosen and the multiline search performed? | `rg -n -i 'multiline.*search' .` | `"$srcsearch_bin" search -i "$bench_index" -q 'multiline AND search' -l 10` | `crates/searcher/src/searcher/mod.rs` around 769–792 and `crates/searcher/src/searcher/glue.rs` around 142–210 |
| 2. File types | Where does the guide explain searching files, especially filtering by file type with `--type`? | `rg -n -i 'search.*file' -g '*.md' .` | `"$srcsearch_bin" search -i "$bench_index" -s doc -q 'search for file' -l 10` | `GUIDE.md` section “Manual filtering: file types,” starting at 324; `--type rust` is shown around 337–345 |
| 3. Exact error | Where is `unrecognized flag --` constructed, and how is a suggestion added? | `rg -n -F 'unrecognized flag --' .` | `"$srcsearch_bin" search -i "$bench_index" -q 'unrecognized flag' -l 10` | `crates/core/flags/parse.rs` around 265–269 |

For each output, record the rank of the first result pointing into the answer
location. A `srcsearch` result counts when its entity or Markdown section
contains that location; an `rg` result counts when its line is in that entity
or section. For task 1, record both implementation locations. Also record
the number of returned lines.

## Local run, 2026-09-21

The index was freshly built from the pinned checkout. This run used `rg`
15.2.0 and the fixed commands above.

| Task | Tool | Relevant result rank | Returned lines |
| --- | --- | --- | ---: |
| 1 | `rg` | No line in either implementation unit | 13 |
| 1 | `srcsearch` | `glue.rs` 2; `mod.rs` 4 | 10 |
| 2 | `rg` | Guide section lines at 8 and 9 | 54 |
| 2 | `srcsearch` | Guide section 4 | 10 |
| 3 | `rg` | Error construction line 1 | 1 |
| 3 | `srcsearch` | No entity containing line 266 in top 10; rank 1 is another entity in `parse.rs` | 10 |

This suggests `srcsearch` is useful as an **additional discovery tool** for
the cross-line implementation question, and possibly for documentation
discovery. The exact-string control favors `rg`. The fixed queries differ in
expressiveness and a coding agent can reformulate them, inspect results, and
combine tools. These retrieval results do not establish how Codex answers with
`srcsearch`; that requires isolated Codex runs with and without access to the
index.

<!--## Signature boost comparison, 2026-10-20

Using a fresh index of the same pinned ripgrep checkout and the debug build of
`srcsearch` from checkout `dfb66986e8c73c1618e6f3e9b2e88d8b2718f693`,
reran the three fixed `srcsearch` queries with the default signature boost
(`2.0`) and `--signature-boost 3.0`. Each setting ran seven times against the
same index, alternating the order of the settings between runs. The `rg`
15.2.0 baseline is in the previous table. This comparison reran only
`srcsearch`.

| Task | Signature boost | Relevant result rank | Returned lines |
| --- | ---: | --- | ---: |
| 1. Cross-line search | 2.0 | `glue.rs` 2; `mod.rs` 4 | 10 |
| 1. Cross-line search | 3.0 | `glue.rs` 2; `mod.rs` 4 | 10 |
| 2. File types | 2.0 | Guide section 4 | 10 |
| 2. File types | 3.0 | Guide section 4 | 10 |
| 3. Exact error | 2.0 | Error construction entity absent from top 10 | 10 |
| 3. Exact error | 3.0 | Error construction entity absent from top 10 | 10 |

The complete output was identical for both settings on tasks 1 and 2. On task
3, ranks 5–10 changed order or membership, but rank 1 remained `suggest` in
`crates/core/flags/parse.rs` and the entity containing line 266 did not enter
the top 10.-->

## Type and method searches, 2026-12-15

Where is each method defined? From the pinned ripgrep checkout, use the
index and shell variables from setup. Set `type_name` and `method` to the
two words in each query. The first example runs as follows.

```sh
type_name=SearcherBuilder
method=build
rg -n -i "${type_name}.*${method}" -g '*.rs' .
"$srcsearch_bin" search -i "$bench_index" -q "$type_name $method" -l 10
```

The debug build of `srcsearch` 0.2.0 ran without `--explain`. Ranks start
at 1. Score the enclosing `impl` and the method definition as separate
results. A dash means no separate hit in the top 10. This run used `rg`
16.0.0. The last column counts all matching lines. None was the method
definition.

| Query | Source file | Impl line | Method line | Impl rank | Method rank | rg lines |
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

All 10 queries returned the relevant `impl` blocks within the top three.
`RegexMatcherBuilder build` has two targets, one in each regex engine.
The two rows share the same 19 matching lines from one `rg` search.

## Current baseline

Verified on 2026-12-15 with a clean `srcsearch` 0.2.0 debug build at
`8da456b1f54b40ff3f81336ef3a14c8de4db4ba6`, a fresh index of ripgrep at
`3fce3b5bb0236da2df6d99672afb8a719642eca7`, and `rg` 16.0.0 (revision
`669cb4c755`). Each `srcsearch` query used the default signature boost of `2.0`
and returned 10 hits. All 26 scored target ranks matched the pre-change build
at `e90d18c` and reproduced on a repeat run.

### Fixed first queries

| Task | `srcsearch` target ranks | `rg` target ranks in this run | `rg` lines |
| --- | --- | --- | ---: |
| 1. Cross-line search | `glue.rs` 2; `mod.rs` 4 | No line in either implementation unit | 13 |
| 2. File types | “Manual filtering: file types” section 4 | First line in the section at result 21 | 54 |
| 3. Exact error | Error construction absent from the top 10 | Error construction at result 1 | 1 |

### Type and method queries

The verified rerun reproduced all the ranks and line counts in the
[type and method table](#type-and-method-searches-2026-12-15). Use that table
as the baseline for these queries. All 11 target `impl` blocks ranked in the
top three across the 10 queries. Each method definition was outside the top 10
as a separate hit.
