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
- `rg`: record the installed version and compare it with the [current baseline](#current-baseline).
- Build a fresh index once. `srcsearch` indexes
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
in an order that can vary, so a relevant rank may be a range.

## Local run, 2026-10-20

The index was freshly built from the pinned checkout. This run used `rg`
15.2.0. Output line counts and `srcsearch` result order stayed the same across
runs; `rg` result order varied on tasks 1–3.

| Task | Tool | Relevant result rank | Returned lines |
| --- | --- | --- | ---: |
| 1 | `rg` | No line in `find_isinstance_check` | 12 |
| 1 | `srcsearch` | `find_isinstance_check` 3 | 10 |
| 2 | `rg` | `is_fresh` 1–3; no line in `find_cache_meta` | 3 |
| 2 | `srcsearch` | `is_fresh` 1; `find_cache_meta` 6 | 10 |
| 3 | `rg` | “Running tests” section 3 | 74 |
| 3 | `srcsearch` | “Running tests” section 1 | 10 |
| 4 | `rg` | Error construction lines 1 and 2 | 2 |
| 4 | `srcsearch` | Containing class 2; constructing method 6 | 10 |

`srcsearch` surfaces the branch-narrowing function despite no same-line `rg`
match. It also returns both cache locations and the contributor section, but
the exact-string control is clearer with `rg`. The query pairs have different
expressiveness.

## Signature boost comparison, 2026-10-23

Using a fresh index of the same pinned mypy checkout and the 0.2.0 debug build
from checkout `a39a15a8f88cd5031fd65584ff52097c1ba74688`, reran the four fixed
`srcsearch` queries with the default signature boost (`2.0`) and
`--signature-boost 3.0`. Each setting ran seven times against the same index,
alternating their order between runs. Result order was stable across all seven
runs of each setting. The `rg` 15.2.0 baseline is in the previous table. This
comparison reran only `srcsearch`.

| Task | Signature boost | Relevant result rank | Returned results |
| --- | ---: | --- | ---: |
| 1. Branch narrowing | 2.0 | `find_isinstance_check` 3 | 10 |
| 1. Branch narrowing | 3.0 | `find_isinstance_check` 2 | 10 |
| 2. Cache freshness | 2.0 | `is_fresh` 1; `find_cache_meta` 6 | 10 |
| 2. Cache freshness | 3.0 | `is_fresh` 1; `find_cache_meta` 6 | 10 |
| 3. Run one test | 2.0 | “Running tests” section 1 | 10 |
| 3. Run one test | 3.0 | “Running tests” section 1 | 10 |
| 4. Exact error | 2.0 | Containing class 2; constructing method 6 | 10 |
| 4. Exact error | 3.0 | Containing class 2; constructing method 19 (outside top 10) | 10 |

The higher boost improves the branch-narrowing target by one rank, leaves both
cache targets and the contributor section unchanged, and moves the exact-error
construction method out of the top 10. The documentation-scope query does not
search signatures, so its results are identical at both settings. These four
queries do not support changing the default boost to `3.0`.

## Class and method searches, 2026-12-15

Where is each method defined? From the pinned mypy checkout, use the
index and shell variables from setup. Set `type_name` and `method` to the
two words in each query. The first example runs as follows.

```sh
type_name=State
method=is_fresh
rg -n -i "${type_name}.*${method}" -g '*.py' .
"$srcsearch_bin" search -i "$bench_index" -q "$type_name $method" -l 10
```

The debug build of `srcsearch` 0.2.0 ran without `--explain`. Ranks start
at 1. Score the enclosing `class` and the method definition as separate
results. A dash means no separate hit in the top 10. This run used `rg`
16.0.0. The last column counts all matching lines. None was the method
definition.

| Query | Source file | Class line | Method line | Class rank | Method rank | rg lines |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| `State is_fresh` | `mypy/build.py` | 2627 | 3074 | 1 | 2 | 2 |
| `FindModuleCache find_module` | `mypy/modulefinder.py` | 172 | 309 | 1 | 3 | 0 |
| `TypeChecker find_isinstance_check` | `mypy/checker.py` | 387 | 6686 | 1 | 2 | 0 |
| `ExpressionChecker check_call` | `mypy/checkexpr.py` | 288 | 1559 | 1 | 2 | 0 |
| `SemanticAnalyzer lookup_qualified` | `mypy/semanal.py` | 380 | 6844 | 1 | 7 | 1 |
| `Options clone_for_module` | `mypy/options.py` | 102 | 597 | 2 | 1 | 10 |
| `TypeInfo has_base` | `mypy/nodes.py` | 3634 | 4146 | 1 | 2 | 0 |
| `MypyFile serialize` | `mypy/nodes.py` | 444 | 572 | 1 | 4 | 1 |
| `TypeInfo serialize` | `mypy/nodes.py` | 3634 | 4232 | 1 | — | 1 |
| `Errors report` | `mypy/errors.py` | 436 | 594 | 1 | 5 | 51 |
| `MessageBuilder report` | `mypy/messages.py` | 163 | 239 | 1 | 3 | 0 |
| `MessageBuilder fail` | `mypy/messages.py` | 163 | 273 | 1 | — | 1 |

All 12 classes ranked first or second. Ten methods appeared in the top 10,
including seven in the top three. For `TypeInfo serialize`, several other
classes' `serialize` methods appeared before the cutoff. For `State`, the
class result starts at its decorator on line 2626.

## Current baseline

Verified on 2026-12-15 with a clean `srcsearch` 0.2.0 debug build at
`8da456b1f54b40ff3f81336ef3a14c8de4db4ba6`, a fresh index of mypy at
`d21cf1be4b62b4d0efe0f710468d567236fa05be`, and `rg` 16.0.0 (revision
`669cb4c755`). Each `srcsearch` query used the default signature boost of `2.0`
and returned 10 hits. Repeat runs reproduced every scored target rank.

### Fixed first queries

| Task | `srcsearch` target ranks | `rg` target ranks in this run | `rg` lines |
| --- | --- | --- | ---: |
| 1. Branch narrowing | `TypeChecker.find_isinstance_check` 2 | No line in the method | 12 |
| 2. Cache freshness | `State.is_fresh` 1; `find_cache_meta` 6 | `State.is_fresh` 3; no line in `find_cache_meta` | 3 |
| 3. Run one test | “Running tests” section 1 | Section starts at result 1; single-test example at results 7–8 | 74 |
| 4. Exact error | `ModuleNotFoundReason` 2; `error_message_templates` 6 | Error construction at results 1–2 | 2 |

### Class and method queries

Source locations and commands are in the [class and method searches](#class-and-method-searches-2026-12-15) above.

| Query | Class rank | Method rank | `rg` lines |
| --- | ---: | ---: | ---: |
| `State is_fresh` | 2 | 1 | 2 |
| `FindModuleCache find_module` | 6 | 1 | 0 |
| `TypeChecker find_isinstance_check` | 3 | 1 | 0 |
| `ExpressionChecker check_call` | 3 | 1 | 0 |
| `SemanticAnalyzer lookup_qualified` | 2 | 1 | 1 |
| `Options clone_for_module` | 2 | 1 | 10 |
| `TypeInfo has_base` | 2 | 1 | 0 |
| `MypyFile serialize` | 2 | 1 | 1 |
| `TypeInfo serialize` | 2 | 1 | 1 |
| `Errors report` | 4 | 1 | 51 |
| `MessageBuilder report` | 5 | 1 | 0 |
| `MessageBuilder fail` | 3 | 1 | 1 |

All 12 methods ranked first. `TypeInfo.serialize` and `MessageBuilder.fail`
entered the top 10 after the addition of `qualified_name_terms`. All 12
enclosing classes remained in the top six. The branch-narrowing target moved
from rank 3 to rank 2 against the pre-change build at `e90d18c`.
