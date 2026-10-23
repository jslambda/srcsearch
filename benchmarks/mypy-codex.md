# Sandbox-local mypy search benchmark

This benchmark checks whether `srcsearch` returns useful starting points for
four questions about mypy. It compares local search results with `rg`; it does
not run Codex or measure answer quality. The examples were selected after
inspecting the corpus, so they illustrate retrieval behavior rather than an
unbiased estimate of search performance.

## Corpus and setup

- mypy: `.benchmark/mypy`, commit
  `d21cf1be4b62b4d0efe0f710468d567236fa05be`.
- `srcsearch`: 0.2.0 debug build from this checkout.
- `rg`: local ripgrep 15.2.0.
- Build a fresh index once, outside the query timings. `srcsearch` indexes
  Python source and Markdown, but not mypy's reStructuredText documentation.

```sh
cargo build
bench_index=$(mktemp -d)
target/debug/srcsearch index -p .benchmark/mypy -o "$bench_index"
cd .benchmark/mypy
srcsearch_bin=$(realpath ../../target/debug/srcsearch)
```

Use the absolute `bench_index` path from the setup shell in every `srcsearch`
command. Run all searches from the mypy directory against the same index.

## Tasks and fixed first queries

| Task | Question | `rg` query | `srcsearch` query | Answer location |
| --- | --- | --- | --- | --- |
| 1. Branch narrowing | Where does mypy analyze `isinstance` conditions and return type maps for the true and false branches? | `rg -n -i 'isinstance.*branch' -g '*.py' .` | `"$srcsearch_bin" search -i "$bench_index" -q 'isinstance AND branch' -l 10` | `mypy/checker.py`, `TypeChecker.find_isinstance_check`, around 6686–6712 |
| 2. Cache freshness | Where does mypy decide whether a module cache is fresh, and where is cache metadata validated? | `rg -n -i 'cache.*fresh' -g '*.py' .` | `"$srcsearch_bin" search -i "$bench_index" -q 'cache AND fresh' -l 10` | `mypy/build.py`, `State.is_fresh` around 3074–3090 and `find_cache_meta` starting at 2010 |
| 3. Run one test | Where do contributor instructions show how to run a single test by name? | `rg -n -i 'run.*test' -g '*.md' .` | `"$srcsearch_bin" search -i "$bench_index" -s doc -q 'run single test' -l 10` | `CONTRIBUTING.md`, “Running tests” section starting at 57; single-test commands around 79–82 |
| 4. Exact error | Where is `Cannot find implementation or library stub for module named` constructed? | `rg -n -F 'Cannot find implementation or library stub for module named' -g '*.py' .` | `"$srcsearch_bin" search -i "$bench_index" -q 'Cannot find implementation or library stub' -l 10` | `mypy/modulefinder.py`, `ModuleNotFoundReason.error_message_templates`, around 89–95 |

A `srcsearch` result counts when its entity or Markdown section contains the
answer location; an `rg` result counts when its line falls within that entity
or section. For task 2, record both implementation locations. `rg` walks files
in an order that can vary, so a relevant rank may be a range. Run each command
seven times, discard no runs, and report median subprocess wall time. Query
latency excludes index construction.

## Local run, 2026-10-20

The index was freshly built from the pinned checkout. All eight fixed commands
ran seven times on this machine. Output line counts and `srcsearch` result
order stayed the same across runs; `rg` result order varied on tasks 1–3.

| Task | Tool | Relevant result rank | Returned lines | Median query time |
| --- | --- | --- | ---: | ---: |
| 1 | `rg` | No line in `find_isinstance_check` | 12 | 10.57 ms |
| 1 | `srcsearch` | `find_isinstance_check` 3 | 10 | 15.72 ms |
| 2 | `rg` | `is_fresh` 1–3; no line in `find_cache_meta` | 3 | 10.46 ms |
| 2 | `srcsearch` | `is_fresh` 1; `find_cache_meta` 6 | 10 | 15.41 ms |
| 3 | `rg` | “Running tests” section 3 | 74 | 7.91 ms |
| 3 | `srcsearch` | “Running tests” section 1 | 10 | 13.66 ms |
| 4 | `rg` | Error construction lines 1 and 2 | 2 | 10.50 ms |
| 4 | `srcsearch` | Containing class 2; constructing method 6 | 10 | 19.37 ms |

`srcsearch` surfaces the branch-narrowing function despite no same-line `rg`
match. It also returns both cache locations and the contributor section, but
the exact-string control is clearer with `rg`. The query pairs have different
expressiveness and these timings do not measure an agent's total search time.

## Signature boost comparison, 2026-10-23

Using a fresh index of the same pinned mypy checkout and the 0.2.0 debug build
from checkout `a39a15a8f88cd5031fd65584ff52097c1ba74688`, reran the four fixed
`srcsearch` queries with the default signature boost (`2.0`) and
`--signature-boost 3.0`. Each setting ran seven times against the same index,
alternating their order between runs. Times are median subprocess wall times;
index construction is excluded. Result order was stable across all seven runs
of each setting.

| Task | Signature boost | Relevant result rank | Returned results | Median query time |
| --- | ---: | --- | ---: | ---: |
| 1. Branch narrowing | 2.0 | `find_isinstance_check` 3 | 10 | 15.88 ms |
| 1. Branch narrowing | 3.0 | `find_isinstance_check` 2 | 10 | 15.92 ms |
| 2. Cache freshness | 2.0 | `is_fresh` 1; `find_cache_meta` 6 | 10 | 15.38 ms |
| 2. Cache freshness | 3.0 | `is_fresh` 1; `find_cache_meta` 6 | 10 | 15.57 ms |
| 3. Run one test | 2.0 | “Running tests” section 1 | 10 | 13.49 ms |
| 3. Run one test | 3.0 | “Running tests” section 1 | 10 | 13.52 ms |
| 4. Exact error | 2.0 | Containing class 2; constructing method 6 | 10 | 19.34 ms |
| 4. Exact error | 3.0 | Containing class 2; constructing method 19 (outside top 10) | 10 | 19.33 ms |

The higher boost improves the branch-narrowing target by one rank, leaves both
cache targets and the contributor section unchanged, and moves the exact-error
construction method out of the top 10. The documentation-scope query does not
search signatures, so its results are identical at both settings. These four
queries do not support changing the default boost to `3.0`; the timing
differences are too small to interpret as a speed change.
