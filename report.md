# Qualified-name search benchmark report

## Summary

Indexing qualified names as searchable terms improved owner-and-method lookup. The plain query `client fetch` moved `Client::fetch` from rank 3 to rank 1 in the test fixture, and `searcher search path` moved `Searcher::search_path` from outside the top 10 to rank 1 in ripgrep.

The current implementation needs more work before shipping. Top-10 coverage on the fixed benchmark set fell from 8 of 10 target locations to 6 of 10, and a quoted phrase triggered a Tantivy panic during score explanation.

> **Note** — The `client fetch` result comes from a separate probe using a synthetic test fixture in [src/lib.rs](src/lib.rs#L1574). Neither [the ripgrep benchmark](benchmarks/ripgrep-codex.md) nor [the mypy benchmark](benchmarks/mypy-codex.md) includes this query.

## Change and benchmark setup

Default search now indexes case-insensitive terms from Rust and Python qualified names, such as `Client::fetch` and `Client.fetch`, in a separate field with a 4.0 boost. Explicit queries such as `qualified_name:"Client::fetch"` still match the whole name case-sensitively. Existing indexes need a rebuild to include the new field.

The baseline retained Rust method extraction and exact qualified-name lookup. Both variants used debug builds, fresh indexes, and the default signature boost of 2.0. The comparison used all seven fixed queries from the [mypy benchmark](benchmarks/mypy-codex.md) and [ripgrep benchmark](benchmarks/ripgrep-codex.md), plus targeted owner-and-method probes.

| Corpus | Pinned revision |
| --- | --- |
| mypy | `d21cf1be4b62b4d0efe0f710468d567236fa05be` |
| ripgrep | `3fce3b5bb0236da2df6d99672afb8a719642eca7` |

## Retrieval results

| Fixed benchmark target | Baseline rank | Current rank |
| --- | ---: | ---: |
| mypy branch narrowing, `TypeChecker.find_isinstance_check` | 3 | 2 |
| mypy cache freshness, `State.is_fresh` | 1 | 1 |
| mypy cache metadata, `find_cache_meta` | 6 | 4 |
| mypy contributor guide, “Running tests” | 1 | 1 |
| mypy exact error, containing class | 2 | 19 |
| mypy exact error, constructing method | 6 | 135 |
| ripgrep multiline strategy, `Searcher::search_slice` | 2 | 1 |
| ripgrep multiline implementation in `glue.rs` | 4 | 9 |
| ripgrep guide, “Manual filtering: file types” | Outside top 10 | Outside top 10 |
| ripgrep exact error, flag parsing | Outside top 10 | Outside top 10 |

The mypy error targets retained their original scores. Other results overtook them after qualified-name terms began contributing to the query. The two ranks beyond 10 came from rerunning that query with a larger result limit.

| Additional probe | Baseline rank | Current rank |
| --- | ---: | ---: |
| `client fetch` → `Client::fetch` in a small fixture | 3 | 1 |
| `searcher search path` → `Searcher::search_path` | Outside top 10 | 1 |
| `state is fresh` → `State.is_fresh` | 1 | 1 |

## Runtime and index size

CLI search latency was measured across 14 runs per variant and query, alternating execution order. On fixed queries that slowed down, median latency increased by 0.5–3.6 ms. The ripgrep documentation query was about 0.2 ms faster. These measurements include CLI startup and reflect local debug builds.

| Corpus | Median fresh build, baseline → current | Index size, baseline → current |
| --- | ---: | ---: |
| mypy | 10.14 s → 10.11 s | 9.61 MB → 9.83 MB (+2.2%) |
| ripgrep | 1.95 s → 1.97 s | 2.86 MB → 2.91 MB (+1.9%) |

Build medians came from three fresh indexes per variant.

## Quoted-phrase regression

In the larger Rust and Python fixture, a query containing the literal quotes `"client fetch"` returned zero hits on the baseline and panicked on the current build. The panic occurred in Tantivy’s phrase scorer during score explanation. Plain `client fetch` and explicit `qualified_name:"Client::fetch"` worked. The source change passed all 58 tests, and the benchmark reproduced the quoted failure separately.

## Recommendation

Keep qualified-name search and revise the ranking. Try a smaller boost that rewards matching both the owner and the method within the same qualified name. Fix the quoted-phrase panic and add a regression test that exercises the CLI search path. Then rerun the fixed benchmark queries and owner-and-method probes to check whether the lookup gains hold and the mypy error targets return to the top 10.
