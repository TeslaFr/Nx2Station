#!/usr/bin/env sh
# Tests the dependency-free core even when crates.io is unavailable.
set -eu
cd "$(dirname "$0")/.."
build_dir=$(mktemp -d "${TMPDIR:-/tmp}/nx2station-tests.XXXXXX")
trap 'rm -rf "$build_dir"' EXIT HUP INT TERM
rustc --edition=2024 --deny warnings --crate-name nx2_station --crate-type lib src/lib.rs -o "$build_dir/libnx2_station.rlib"
for suite in protocols robustness services; do
    rustc --edition=2024 --deny warnings --test "tests/$suite.rs" --extern "nx2_station=$build_dir/libnx2_station.rlib" -o "$build_dir/$suite"
    if [ "${1:-}" = "--pure" ] && [ "$suite" = "services" ]; then
        "$build_dir/$suite" bounded_history_and_config
    else
        "$build_dir/$suite"
    fi
done
