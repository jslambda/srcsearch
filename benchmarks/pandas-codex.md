# Sandbox-local pandas search benchmark

These fixed queries cover quantile binning, method lookup, and a merge
validation error. The queries were selected after inspecting the corpus.

## Corpus and setup

From the srcsearch repository root, use `scripts/setup-benchmarks` to
obtain pandas at `cf335f519551a2c0aaa6b05d0ff032b955b0d57c`. Build a fresh
index and use it for every query.

```sh
CARGO_INCREMENTAL=0 cargo build
bench_index=$(mktemp -d)
srcsearch_bin=$(realpath target/debug/srcsearch)
"$srcsearch_bin" index -p .benchmark/pandas -o "$bench_index"
cd .benchmark/pandas
```

## Fixed queries

Pass each query in the results tables as a single argument. Keep the quotes
inside the field query and the error phrase.

```sh
query='quantile AND bins'
"$srcsearch_bin" search -i "$bench_index" -q "$query" -l 10
"$srcsearch_bin" search -i "$bench_index" -q "$query" -l 1 --explain
"$srcsearch_bin" search -i "$bench_index" -q 'dataframe merge' -l 10 --json

message='Merge keys are not unique in left dataset; not a one-to-one merge'
"$srcsearch_bin" search -i "$bench_index" -q "\"$message\"" -l 10
```

For each regex in the tables, substitute the pattern below. Use the
separate fixed-string commands for the helper, qualified name, and error.
When copying from raw Markdown, remove the backslash before each table
pattern's `|` so rg treats it as alternation.

```sh
pattern='quantile.*bins|bins.*quantile'
rg --sort path --no-heading -n -g '*.py' -i "$pattern" .
rg -n -F 'def _bins_to_cuts' pandas/core/reshape/tile.py
rg --sort path --no-heading -n -g '*.py' -F 'DataFrame.merge' .
rg --sort path --no-heading -n -g '*.py' -F "$message" .
```

Ranks start at 1. Count up to 10 ranked records for srcsearch and all
matching Python lines in path order for rg. For definition lookups, score
the named record and the actual `def` line separately. A record can start
at a decorator. For calculations and errors, score the enclosing record
and the line performing the operation. Counts describe different units.

## Current baseline

Verified on 2026-12-26 with a srcsearch 0.2.0 debug build at
`4afdcf635b8420a0c9fbf2201857031ab979528f`, the default signature boost
of `2.0`, and ripgrep 16.0.0 (revision `669cb4c755`). The pandas checkout
had an untracked `.srcsearch/` directory. All queries used the fresh
external index.

### Quantile binning

| srcsearch query | Records | srcsearch results | rg pattern | Lines | rg results |
| --- | ---: | --- | --- | ---: | --- |
| `quantile bins` | 10 | All ten methods named `quantile`. No `qcut` in the top 10. | `quantile\|bins` | 1,375 | Bin calculation 407, expected edges 1,201 |
| `quantile AND bins` | 10 | `qcut` 1, `cut` 2, `test_qcut` 3, `IntervalArray` 4 | `quantile.*bins\|bins.*quantile` | 2 | Bin calculation 1, expected edges 2 |
| `qcut AND duplicates` | 8 | `qcut` 1, `test_qcut_duplicates_bin` 2 | `qcut.*duplicates\|duplicates.*qcut` | 5 | Test definition 3, no `qcut` definition |
| `_bins_to_cuts` | 3 | Helper 1, `qcut` 2, `cut` 3 | `def _bins_to_cuts` (fixed, in `tile.py`) | 1 | Helper definition 1 |

In `pandas/core/reshape/tile.py`, the records for `qcut`, `cut`, and
`_bins_to_cuts` start at lines 308, 62, and 498. The two test records in
`pandas/tests/reshape/test_qcut.py` start at lines 13 and 222. The
duplicate-bin test's `def` is on line 231.

The article's shorter pipeline `rg -tpy -e quantile | grep bin` found
the same two lines as the two-order regex for `quantile AND bins` on this
checkout, the calculation in `tile.py:402` and the expected edges in
`test_qcut.py:19`. The pipeline leaves file order unspecified.

For `quantile AND bins`, `--explain` reported a score of 34.544434 for
`qcut`. The field contributions below are rounded.

| Term | Docstring | Code |
| --- | ---: | ---: |
| `quantile` | 8.34 | 7.21 |
| `bins` | 9.73 | 9.27 |

### Class and method queries

Both srcsearch forms match either word. Explicit `OR` skips the bonus
for matching both words in one qualified name. Each query below returned
10 records. For rg, the ordered pattern follows the mypy benchmark's
class-then-method convention. The alternation matches either word on a
line and provides a second comparison for both srcsearch forms.

| srcsearch query | Target | Record rank | rg pattern | Lines | rg definition rank |
| --- | --- | ---: | --- | ---: | ---: |
| `dataframe merge` | `DataFrame.merge` | 1 | `dataframe.*merge` | 15 | Absent |
| `dataframe OR merge` | `DataFrame.merge` | 3 | `dataframe\|merge` | 24,115 | 2,203 |
| `series apply` | `Series.apply` | 1 | `series.*apply` | 136 | Absent |
| `series OR apply` | `Series.apply` | 5 | `series\|apply` | 33,712 | 5,753 |
| `dataframe groupby` | `DataFrame.groupby` | 1 | `dataframe.*groupby` | 236 | Absent |
| `dataframe OR groupby` | `DataFrame.groupby` | 1 | `dataframe\|groupby` | 26,751 | 2,209 |

The method definitions are in `pandas/core/frame.py:16359`,
`pandas/core/series.py:5593`, and `pandas/core/frame.py:13916`,
respectively. The `DataFrame.groupby` record starts at line 13913.

| srcsearch query | Records | srcsearch results | rg pattern | Lines | rg results |
| --- | ---: | --- | --- | ---: | --- |
| `merge` | 10 | Top-level `merge` 1, `AbstractHolidayCalendar.merge` 2, `DataFrame.merge` 3 | `merge` | 1,540 | Same definitions at 179, 1,518, and 112, respectively |
| `qualified_name:"DataFrame.merge"` | 1 | `DataFrame.merge` 1 | `DataFrame.merge` (fixed) | 4 | Four documentation references, no method definition |

Here are all ten results for `dataframe merge` alongside the definition
ranks for the rg alternation. The ordered regex missed all ten definitions.
The top-level `merge` definition is on line 155, after its decorator.
Ranks 3–5 tied at
149.8414 in the JSON output. Their order varied across fresh indexes.

| srcsearch rank | Result | Record start | rg rank (either word) |
| ---: | --- | --- | ---: |
| 1 | `DataFrame.merge` | `pandas/core/frame.py:16359` | 2,203 |
| 2 | `Merge.time_merge_dataframe_integer_2key` | `asv_bench/benchmarks/join_merge.py:260` | 309 |
| 3 | `Merge.time_merge_dataframe_integer_key` | `asv_bench/benchmarks/join_merge.py:263` | 311 |
| 4 | `Merge.time_merge_dataframe_empty_left` | `asv_bench/benchmarks/join_merge.py:269` | 315 |
| 5 | `Merge.time_merge_dataframe_empty_right` | `asv_bench/benchmarks/join_merge.py:266` | 313 |
| 6 | `test_merge_antijoin_empty_dataframe` | `pandas/tests/reshape/merge/test_merge_antijoin.py:232` | 21,955 |
| 7 | `TestMerge.test_merge_empty_dataframe` | `pandas/tests/reshape/merge/test_merge.py:406` | 21,201 |
| 8 | `TestMerge.test_left_merge_empty_dataframe` | `pandas/tests/reshape/merge/test_merge.py:396` | 21,196 |
| 9 | `merge` | `pandas/core/reshape/merge.py:154` | 4,159 |
| 10 | `AbstractHolidayCalendar.merge` | `pandas/tseries/holiday.py:1082` | 24,070 |

### Exact merge error

The quoted query `"Merge keys are not unique in left dataset; not a one-to-one merge"`
returned six records. The method that constructs the error,
`_MergeOperation._validate_validate_kwd` in `pandas/core/reshape/merge.py:1972`,
ranked third, behind `MergeError` and `test_join_on_single_col_dup_on_left`.
The path-sorted `rg -F` search returned four lines. The first was the
error construction at `pandas/core/reshape/merge.py:2010`.
