# Sandbox-local mypy search benchmark

This benchmark compares local `srcsearch` and `rg` retrieval for four
questions about mypy and 12 queries for class and method definitions.
The queries were selected after inspecting the corpus.

## Corpus and setup

Use a clean mypy checkout at `d21cf1be4b62b4d0efe0f710468d567236fa05be` in
`.benchmark/mypy`. Build a fresh index once. `srcsearch` indexes Python source
and Markdown, so the benchmark uses `CONTRIBUTING.md` for the documentation
query.

```sh
cargo build
bench_index=$(mktemp -d)
srcsearch_bin=$(realpath target/debug/srcsearch)
"$srcsearch_bin" index -p .benchmark/mypy -o "$bench_index"
cd .benchmark/mypy
```

Run all searches from the mypy directory against the same index.

## Tasks and fixed first queries

| Task | Question | `rg` query | `srcsearch` query | Answer location |
| --- | --- | --- | --- | --- |
| 1. Branch narrowing | Where does mypy analyze `isinstance` conditions and return type maps for the true and false branches? | `rg -n -i 'isinstance.*branch' -g '*.py' .` | `"$srcsearch_bin" search -i "$bench_index" -q 'isinstance AND branch' -l 10` | `mypy/checker.py`, `TypeChecker.find_isinstance_check`, around 6686–6712 |
| 2. Cache freshness | Where does mypy decide whether a module cache is fresh, and where is cache metadata validated? | `rg -n -i 'cache.*fresh' -g '*.py' .` | `"$srcsearch_bin" search -i "$bench_index" -q 'cache AND fresh' -l 10` | `mypy/build.py`, `State.is_fresh` around 3074–3090 and `find_cache_meta` starting at 2010 |
| 3. Run one test | Where do contributor instructions show how to run a single test by name? | `rg -n -i 'run.*test' -g '*.md' .` | `"$srcsearch_bin" search -i "$bench_index" -s doc -q 'run single test' -l 10` | `CONTRIBUTING.md`, “Running tests” section starting at 57; single-test commands around 79–82 |
| 4. Exact error | Where is `Cannot find implementation or library stub for module named` constructed? | `rg -n -F 'Cannot find implementation or library stub for module named' -g '*.py' .` | `"$srcsearch_bin" search -i "$bench_index" -q 'Cannot find implementation or library stub' -l 10` | `mypy/modulefinder.py`, `ModuleNotFoundReason.error_message_templates`, around 89–95 |

Score ranks from 1. A `srcsearch` hit counts when its entity or Markdown
section contains the answer. An `rg` hit counts when its line falls within
that entity or section. Score both cache locations and record the
exact-error class and method separately. File traversal order can affect
`rg` ranks.

## Class and method searches

Run the following commands for each pair listed in the [results table](#class-and-method-queries).
Set `type_name` and `method` to the two words in the query.

```sh
type_name=State
method=is_fresh
rg -n -i "${type_name}.*${method}" -g '*.py' .
"$srcsearch_bin" search -i "$bench_index" -q "$type_name $method" -l 10
```

Score the enclosing class and method definition separately. In the results
table, the class line points to the definition. The `State` hit starts at
its decorator on line 2626.

## Current baseline

Verified on 2026-12-19 with a clean `srcsearch` debug build at commit
`ec72469e1bb920e957ed0cbb7b4d0cb300d9e8dd`, a fresh index of the pinned
mypy checkout, and `rg` 16.0.0 (revision `669cb4c755`). Each `srcsearch`
query used the default signature boost of `2.0` and returned 10 hits.
Two runs reproduced all 30 scored `srcsearch` ranks, the scored `rg` ranks,
and the hit counts.

### Fixed first queries

| Task | `srcsearch` target ranks | `rg` target ranks in this run | `rg` lines |
| --- | --- | --- | ---: |
| 1. Branch narrowing | `TypeChecker.find_isinstance_check` 2 | No line in the method | 12 |
| 2. Cache freshness | `State.is_fresh` 1; `find_cache_meta` 6 | `State.is_fresh` 3; no line in `find_cache_meta` | 3 |
| 3. Run one test | “Running tests” section 1 | First line in the section at result 1; single-test example at results 7–8 | 74 |
| 4. Exact error | `ModuleNotFoundReason` 2; `error_message_templates` 6 | Error construction at results 1–2 | 2 |

### Class and method queries

| Query | Source file | Class line | Method line | Class rank | Method rank | `rg` lines |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| `State is_fresh` | `mypy/build.py` | 2627 | 3074 | 2 | 1 | 2 |
| `FindModuleCache find_module` | `mypy/modulefinder.py` | 172 | 309 | 6 | 1 | 0 |
| `TypeChecker find_isinstance_check` | `mypy/checker.py` | 387 | 6686 | 3 | 1 | 0 |
| `ExpressionChecker check_call` | `mypy/checkexpr.py` | 288 | 1559 | 3 | 1 | 0 |
| `SemanticAnalyzer lookup_qualified` | `mypy/semanal.py` | 380 | 6844 | 2 | 1 | 1 |
| `Options clone_for_module` | `mypy/options.py` | 102 | 597 | 2 | 1 | 10 |
| `TypeInfo has_base` | `mypy/nodes.py` | 3634 | 4146 | 2 | 1 | 0 |
| `MypyFile serialize` | `mypy/nodes.py` | 444 | 572 | 2 | 1 | 1 |
| `TypeInfo serialize` | `mypy/nodes.py` | 3634 | 4232 | 2 | 1 | 1 |
| `Errors report` | `mypy/errors.py` | 436 | 594 | 4 | 1 | 51 |
| `MessageBuilder report` | `mypy/messages.py` | 163 | 239 | 5 | 1 | 0 |
| `MessageBuilder fail` | `mypy/messages.py` | 163 | 273 | 3 | 1 | 1 |

All 12 methods ranked first in `srcsearch`. The enclosing classes ranked
second through sixth. The `rg` matches contained no method definitions.
