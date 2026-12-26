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

Run these line searches from the same directory.

```sh
rg -tpy -e quantile | grep bin
rg -n -F 'def _bins_to_cuts' pandas/core/reshape/tile.py
rg --sort path --no-heading -n -g '*.py' -F "$message" .
```

Count ranks from 1. Score each named definition separately and count
returned records up to the limit of 10. For line searches, count matching
lines and check the exact locations below. Unsorted file order can vary.

## Current baseline

Verified on 2026-12-26 with a srcsearch 0.2.0 debug build at
`4afdcf635b8420a0c9fbf2201857031ab979528f`, the default signature boost
of `2.0`, and ripgrep 16.0.0 (revision `669cb4c755`). The pandas checkout
had an untracked `.srcsearch/` directory. All queries used the fresh
external index.

### Quantile binning

| Query | Hits | Target ranks |
| --- | ---: | --- |
| `quantile bins` | 10 | `qcut` absent from top 10. All ten hits were methods named `quantile`. |
| `quantile AND bins` | 10 | `qcut` 1, `cut` 2, `test_qcut` 3, `IntervalArray` 4 |
| `qcut AND duplicates` | 8 | `qcut` 1, `test_qcut_duplicates_bin` 2 |

In `pandas/core/reshape/tile.py`, `qcut` starts at line 308 and `cut` at
line 62. The two tests start at lines 13 and 222 of
`pandas/tests/reshape/test_qcut.py`. The `rg` and `grep` pipeline returned
two lines, the bin calculation in `tile.py:402` and the expected edges in
`test_qcut.py:19`. The fixed-string search for `def _bins_to_cuts` found
one definition at `tile.py:498`.

For `quantile AND bins`, `--explain` reported a score of 34.544434 for
`qcut`. The field contributions below are rounded.

| Term | Docstring | Code |
| --- | ---: | ---: |
| `quantile` | 8.34 | 7.21 |
| `bins` | 9.73 | 9.27 |

### Class and method queries

Both forms match either word. In this build, explicit `OR` skips the
bonus for matching both words in one qualified name. Each of the six
queries returned 10 hits.

| Target | Source | Plain query | Rank | Explicit OR query | Rank |
| --- | --- | --- | ---: | --- | ---: |
| `DataFrame.merge` | `pandas/core/frame.py:16359` | `dataframe merge` | 1 | `dataframe OR merge` | 3 |
| `Series.apply` | `pandas/core/series.py:5593` | `series apply` | 1 | `series OR apply` | 5 |
| `DataFrame.groupby` | `pandas/core/frame.py:13913` | `dataframe groupby` | 1 | `dataframe OR groupby` | 1 |

The single-word query `merge` returned 10 hits. Its first three results
were the top-level `merge`, `AbstractHolidayCalendar.merge`, and
`DataFrame.merge`, in the same order as `dataframe OR merge`.
The field query `qualified_name:"DataFrame.merge"` returned only
`DataFrame.merge`.

Here are all ten results for `dataframe merge`. Ranks 3–5 tied at
149.8414 in the JSON output. Their order varied across fresh indexes.

| Rank | Result | Source |
| ---: | --- | --- |
| 1 | `DataFrame.merge` | `pandas/core/frame.py:16359` |
| 2 | `Merge.time_merge_dataframe_integer_2key` | `asv_bench/benchmarks/join_merge.py:260` |
| 3 | `Merge.time_merge_dataframe_integer_key` | `asv_bench/benchmarks/join_merge.py:263` |
| 4 | `Merge.time_merge_dataframe_empty_left` | `asv_bench/benchmarks/join_merge.py:269` |
| 5 | `Merge.time_merge_dataframe_empty_right` | `asv_bench/benchmarks/join_merge.py:266` |
| 6 | `test_merge_antijoin_empty_dataframe` | `pandas/tests/reshape/merge/test_merge_antijoin.py:232` |
| 7 | `TestMerge.test_merge_empty_dataframe` | `pandas/tests/reshape/merge/test_merge.py:406` |
| 8 | `TestMerge.test_left_merge_empty_dataframe` | `pandas/tests/reshape/merge/test_merge.py:396` |
| 9 | `merge` | `pandas/core/reshape/merge.py:154` |
| 10 | `AbstractHolidayCalendar.merge` | `pandas/tseries/holiday.py:1082` |

### Exact merge error

The quoted query `"Merge keys are not unique in left dataset; not a one-to-one merge"`
returned six records. The method that constructs the error,
`_MergeOperation._validate_validate_kwd` in `pandas/core/reshape/merge.py:1972`,
ranked third, behind `MergeError` and `test_join_on_single_col_dup_on_left`.
The path-sorted `rg -F` search returned four lines. The first was the
error construction at `pandas/core/reshape/merge.py:2010`.
