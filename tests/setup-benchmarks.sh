#!/usr/bin/env bash
set -euo pipefail

workspace=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
scratch=$(mktemp -d)

fixture() {
    local dir
    dir=$(mktemp -d "$scratch/case.XXXXXX")
    mkdir -p "$dir/scripts"
    cp "$workspace/scripts/setup-benchmarks" "$dir/scripts/"
    printf '%s\n' "$dir"
}

git() {
    printf 'git %s\n' "$*" >> "$command_log"
    if [[ "$1" == init ]]; then
        mkdir -p "$2"
    fi
}

rg() {
    printf 'ripgrep 15.2.0\n'
}

cargo() {
    printf 'cargo %s\n' "$*" >> "$command_log"
    mkdir -p "$test_workspace/target/debug"
    printf '#!/bin/sh\nprintf "srcsearch 0.2.0\\n"\n' > "$test_workspace/target/debug/srcsearch"
    chmod +x "$test_workspace/target/debug/srcsearch"
}

export -f git rg cargo

for benchmark_state in absent empty; do
    test_workspace=$(fixture)
    command_log="$test_workspace/commands"
    export test_workspace command_log
    if [[ "$benchmark_state" == empty ]]; then
        mkdir -p "$test_workspace/.benchmark"
    fi
    output=$("$test_workspace/scripts/setup-benchmarks")
    [[ -d "$test_workspace/.benchmark/ripgrep" ]]
    [[ -d "$test_workspace/.benchmark/mypy" ]]
    [[ -d "$test_workspace/.benchmark/pandas" ]]
    [[ "$output" == *'ripgrep 15.2.0'* ]]
    [[ "$output" == *'srcsearch 0.2.0'* ]]
    ripgrep_dir="$test_workspace/.benchmark/ripgrep"
    mypy_dir="$test_workspace/.benchmark/mypy"
    pandas_dir="$test_workspace/.benchmark/pandas"
    ripgrep_commit=3fce3b5bb0236da2df6d99672afb8a719642eca7
    mypy_commit=d21cf1be4b62b4d0efe0f710468d567236fa05be
    pandas_commit=cf335f519551a2c0aaa6b05d0ff032b955b0d57c
    command grep -Fxq "git -C $ripgrep_dir remote add origin https://github.com/BurntSushi/ripgrep.git" "$command_log"
    command grep -Fxq "git -C $ripgrep_dir fetch --depth=1 --no-tags origin $ripgrep_commit" "$command_log"
    command grep -Fxq "git -C $ripgrep_dir checkout --detach $ripgrep_commit" "$command_log"
    command grep -Fxq "git -C $mypy_dir remote add origin https://github.com/python/mypy.git" "$command_log"
    command grep -Fxq "git -C $mypy_dir fetch --depth=1 --no-tags origin $mypy_commit" "$command_log"
    command grep -Fxq "git -C $mypy_dir checkout --detach $mypy_commit" "$command_log"
    command grep -Fxq "git -C $pandas_dir remote add origin https://github.com/pandas-dev/pandas.git" "$command_log"
    command grep -Fxq "git -C $pandas_dir fetch --depth=1 --no-tags origin $pandas_commit" "$command_log"
    command grep -Fxq "git -C $pandas_dir checkout --detach $pandas_commit" "$command_log"
    command grep -q '^cargo build --manifest-path ' "$command_log"
done

for entry in visible .hidden; do
    test_workspace=$(fixture)
    command_log="$test_workspace/commands"
    export test_workspace command_log
    mkdir -p "$test_workspace/.benchmark"
    touch "$test_workspace/.benchmark/$entry"
    if "$test_workspace/scripts/setup-benchmarks" > "$test_workspace/output" 2>&1; then
        printf 'Expected nonempty .benchmark to fail.\n' >&2
        exit 1
    fi
    [[ ! -e "$command_log" ]]
    command grep -q 'is not empty' "$test_workspace/output"
done

test_workspace=$(fixture)
command_log="$test_workspace/commands"
export test_workspace command_log
ln -s "$test_workspace/elsewhere" "$test_workspace/.benchmark"
if "$test_workspace/scripts/setup-benchmarks" > "$test_workspace/output" 2>&1; then
    printf 'Expected symlinked .benchmark to fail.\n' >&2
    exit 1
fi
[[ ! -e "$command_log" ]]
command grep -q 'not a file or symlink' "$test_workspace/output"

printf 'setup-benchmarks tests passed\n'
