# Evaluate a `srcsearch` change

Use the current baseline sections in the [mypy benchmark](mypy-codex.md#current-baseline)
and the [ripgrep benchmark](ripgrep-codex.md#current-baseline). Compare the
candidate against the fixed first queries and the class, type, and method
queries in both guides. The benchmarks measure retrieval ranks and hit counts.

## Set up the candidate run

1. Start at the `srcsearch` repository root. If `.benchmark/` is absent or
   empty, run `scripts/setup-ripgrep-benchmark` to fetch both pinned corpora
   and build `srcsearch`. This setup needs network access. If the checkouts
   are already present, use `git -C .benchmark/<corpus> rev-parse HEAD` to
   verify their revisions against the guides and `git -C .benchmark/<corpus>
   status --short` to check for local changes. If you have only one corpus,
   obtain the missing checkout at its documented revision before running
   its benchmark.
2. Run `cargo build` from the candidate checkout. Record its commit,
   whether it includes uncommitted changes, and the versions reported by
   `target/debug/srcsearch --version` and `rg --version`.
3. Use a fresh index built by the candidate for each corpus. Run that corpus's
   queries from its checkout with the same index and candidate binary. For
   each corpus, start at the repository root and use the following setup.
   Set `corpus=mypy` for the other run. The commands assume Cargo's default
   target directory.

   ```sh
   corpus=ripgrep
   bench_index=$(mktemp -d /tmp/srcsearch-benchmark.XXXXXXXX)
   srcsearch_bin=$(realpath target/debug/srcsearch)
   "$srcsearch_bin" index -p ".benchmark/$corpus" -o "$bench_index"
   cd ".benchmark/$corpus"
   ```

## Run and score the queries

- Use the exact query text, scope, and `-l 10` limit from the guides. Use the
  candidate's default signature boost for the main comparison and record the
  value if it changed. Save the raw output for each command.
- Score ranks from 1 using the answer locations and relevance rules in each
  guide. Record each expected location separately, including the enclosing
  class or `impl` and the method when the table scores them separately. Count
  search hits and record a target outside the cutoff as `absent from top 10`.
- Run the paired `rg` commands as a corpus and query check using the installed
  version of `rg`. When updating a result table, record the version reported
  by `rg --version` alongside the results from that run. `rg` ranks can vary
  with file traversal order.
- When evaluating signature boosting, repeat the fixed first queries with
  explicit `--signature-boost 2.0` and `--signature-boost 3.0`. Use the same
  index and alternate the order of the two settings over seven runs per
  setting.
  For mypy's exact-error query, a separate `-l 20` run can show the rank beyond
  the cutoff. Keep the top-10 score from the `-l 10` run.

## Report the comparison

For each changed result, give the corpus, query, expected location, documented
baseline rank, candidate rank, and returned hit counts. Call out targets that
entered or dropped out of the top 10, and summarize how many targets were
unchanged. Include the candidate revision, corpus revisions, tool versions,
and any deviations from the documented commands or setup.

If a difference could come from changes already present before the candidate,
rerun the affected queries against the pre-change revision with a fresh index
under the same conditions. Report that comparison alongside the documented
baseline so the reader can see which differences are attributable to the
candidate. Keep the current baseline fixed during evaluation.
