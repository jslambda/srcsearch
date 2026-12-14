# Qualified-name search benchmark report

## Summary

Top-10 coverage fell from **9 of 10 targets (90%) to 7 of 10 (70%)** against the published results in `benchmarks/`. The mypy error class fell from rank 2 to 19 and its method from 6 to 135. The ripgrep file-types guide initially fell from rank 4 to 51 and recovered to rank 8 with the selected Markdown body boost of 3.0.

A separate implementation comparison found better owner-and-method lookup and a panic during score explanation for a quoted phrase. The panic and retrieval regressions warrant investigation before shipping.

## Change and benchmark setup

Default search now indexes case-insensitive terms from Rust and Python qualified names, such as `Client::fetch` and `Client.fetch`, in a separate field with a 4.0 boost. Explicit queries such as `qualified_name:"Client::fetch"` still match the whole name case-sensitively. Existing indexes need a rebuild to include the new field.

The baseline is the published default `srcsearch` results in the [mypy benchmark](benchmarks/mypy-codex.md) and [ripgrep benchmark](benchmarks/ripgrep-codex.md). The current run used a debug build, fresh indexes, and the default signature boost of 2.0. Rankings were stable across seven runs of each fixed query.

The seven queries cover ten targets. Cache freshness and multiline search each have two implementation locations. The mypy exact-error query counts the containing class and constructing method separately. Counting only the method for that query gives 8 of 9 targets at baseline and 6 of 9 before Markdown tuning and 7 of 9 afterward.

| Corpus | Pinned revision |
| --- | --- |
| mypy | `d21cf1be4b62b4d0efe0f710468d567236fa05be` |
| ripgrep | `3fce3b5bb0236da2df6d99672afb8a719642eca7` |

## Retrieval results before Markdown tuning

| Fixed benchmark target | Baseline rank | Rank before Markdown tuning |
| --- | ---: | ---: |
| mypy branch narrowing, `TypeChecker.find_isinstance_check` | 3 | 2 |
| mypy cache freshness, `State.is_fresh` | 1 | 1 |
| mypy cache metadata, `find_cache_meta` | 6 | 4 |
| mypy contributor guide, “Running tests” | 1 | 1 |
| mypy exact error, containing class | 2 | 19 |
| mypy exact error, constructing method | 6 | 135 |
| ripgrep multiline strategy, `Searcher::search_slice` | 4 | 1 |
| ripgrep multiline implementation in `glue.rs` | 2 | 9 |
| ripgrep guide, “Manual filtering: file types” | 4 | 51 |
| ripgrep exact error, flag parsing | Outside top 10 | Outside top 10 |

Three targets improved, four declined, and three stayed at the same rank or remained outside the top 10. The multiline query had mixed results. The strategy in `mod.rs` rose from rank 4 to 1, while the implementation in `glue.rs` fell from 2 to 9. Increasing the result limit confirmed the two mypy error ranks.

The ripgrep guide query (`-s doc -q 'search for file'`) tests whether someone unfamiliar with the `--type` flag can find the section that explains it. All ten results were Rust source entities. The `doc` scope includes source documentation comments as well as Markdown. Raising the result limit to 2,000 revealed “Manual filtering: file types” at `GUIDE.md:324`, ranked 51st. The section was indexed, but the scores that put source documentation ahead of it need further investigation.

## Follow-up with a higher Markdown body boost

Raising `body_text` from 2.0 to 3.0 only in `--scope doc` brought the ripgrep guide back into the top 10 at rank 8, four places below the published baseline. Increasing the boost again to 4.0 left the ripgrep guide at rank 8. All seven results above it were Markdown sections. At 40.0 the ripgrep guide fell to rank 10. The mypy contributor guide stayed at rank 1 across all settings. Both queries used the same indexes as the original run. Source documentation retained its 2.0 boost. The other five queries use the unchanged default scope, giving overall coverage of 7 of 10 targets.

## Separate implementation comparison

The additional probes, performance measurements, and quoted-phrase check below compare the current build with an earlier build that retained Rust method extraction and exact qualified-name lookup. Both used fresh indexes and a signature boost of 2.0. These measurements are separate from the published benchmark baseline.

In that comparison, the mypy error targets retained their scores while other results overtook them after qualified-name terms began contributing to the query. The guide was outside the top 10 in both builds. The published results establish the guide regression, but the comparison does not identify its cause.

| Additional probe | Earlier build rank | Current rank |
| --- | ---: | ---: |
| `client fetch` → `Client::fetch` in a small fixture | 3 | 1 |
| `searcher search path` → `Searcher::search_path` | Outside top 10 | 1 |
| `state is fresh` → `State.is_fresh` | 1 | 1 |

### Runtime and index size

CLI search latency was measured across 14 runs per variant and query, alternating execution order. On fixed queries that slowed down, median latency increased by 0.5–3.6 ms. The ripgrep documentation query was about 0.2 ms faster. These measurements include CLI startup and reflect local debug builds.

| Corpus | Median fresh build, earlier build → current | Index size, earlier build → current |
| --- | ---: | ---: |
| mypy | 10.14 s → 10.11 s | 9.61 MB → 9.83 MB (+2.2%) |
| ripgrep | 1.95 s → 1.97 s | 2.86 MB → 2.91 MB (+1.9%) |

Build medians came from three fresh indexes per variant.

### Quoted-phrase regression

In the larger Rust and Python fixture, a query containing the literal quotes `"client fetch"` returned zero hits on the earlier build and panicked on the current build. The panic occurred in Tantivy’s phrase scorer during score explanation. Plain `client fetch` and explicit `qualified_name:"Client::fetch"` worked. The source change passed all 58 tests, and the benchmark reproduced the quoted failure separately.

## Recommendation

Keep qualified-name search and revise the ranking. Try a smaller boost that rewards matching both the owner and the method within the same qualified name. Investigate why source comments outrank the file-types guide and why the multiline implementation fell to rank 9. Fix the quoted-phrase panic and add a regression test that exercises the CLI search path. Then rerun the fixed benchmark queries and owner-and-method probes to check whether the lookup gains hold and the mypy error targets return to the top 10 while the ripgrep guide stays there.
