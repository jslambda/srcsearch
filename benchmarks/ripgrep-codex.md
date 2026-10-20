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
- `rg`: local `ripgrep 15.2.0`
- Index build is outside the query timings. Build it once, then run all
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
the number of returned lines. For repeatable latency measurements, run each
command seven times, discard no runs, and report the median wall time. Query
latency excludes index build time and says little about an agent's total time.

## Local run, 2026-09-21

The index was freshly built from the pinned checkout. Results below use the
fixed commands above. Times are medians of seven local subprocess runs
on this machine; they are context, not a general speed comparison.

| Task | Tool | Relevant result rank | Returned lines | Median query time |
| --- | --- | --- | ---: | ---: |
| 1 | `rg` | No line in either implementation unit | 13 | 7.64 ms |
| 1 | `srcsearch` | `glue.rs` 2; `mod.rs` 4 | 10 | 14.78 ms |
| 2 | `rg` | Guide section lines at 8 and 9 | 54 | 6.47 ms |
| 2 | `srcsearch` | Guide section 4 | 10 | 12.97 ms |
| 3 | `rg` | Error construction line 1 | 1 | 7.41 ms |
| 3 | `srcsearch` | No entity containing line 266 in top 10; rank 1 is another entity in `parse.rs` | 10 | 14.15 ms |

This suggests `srcsearch` is useful as an **additional discovery tool** for
the cross-line implementation question, and possibly for documentation
discovery. The exact-string control favors `rg`. The fixed queries differ in
expressiveness and a coding agent can reformulate them, inspect results, and
combine tools. Therefore these numbers do not establish that Codex answers
better or faster with `srcsearch`; that requires isolated Codex runs with and
without access to the index.

<!--## Signature boost comparison, 2026-10-20

Using a fresh index of the same pinned ripgrep checkout and the debug build of
`srcsearch` from checkout `dfb66986e8c73c1618e6f3e9b2e88d8b2718f693`,
reran the three fixed `srcsearch` queries with the default signature boost
(`2.0`) and `--signature-boost 3.0`. Each setting ran seven times against the
same index, alternating the order of the settings between runs. Times are
median subprocess wall times; index construction is excluded.

| Task | Signature boost | Relevant result rank | Returned lines | Median query time |
| --- | ---: | --- | ---: | ---: |
| 1. Cross-line search | 2.0 | `glue.rs` 2; `mod.rs` 4 | 10 | 15.40 ms |
| 1. Cross-line search | 3.0 | `glue.rs` 2; `mod.rs` 4 | 10 | 15.32 ms |
| 2. File types | 2.0 | Guide section 4 | 10 | 13.42 ms |
| 2. File types | 3.0 | Guide section 4 | 10 | 13.22 ms |
| 3. Exact error | 2.0 | Error construction entity absent from top 10 | 10 | 14.65 ms |
| 3. Exact error | 3.0 | Error construction entity absent from top 10 | 10 | 15.15 ms |

The complete output was identical for both settings on tasks 1 and 2. On task
3, ranks 5–10 changed order or membership, but rank 1 remained `suggest` in
`crates/core/flags/parse.rs` and the entity containing line 266 did not enter
the top 10. The small timing differences do not show a meaningful speed change.-->
