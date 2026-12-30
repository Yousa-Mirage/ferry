#!/bin/sh
# Fuzz the parsers: libFuzzer changes the test files again and again, towards
# those that run other code, and each must be data or an error (see
# fuzz/src/lib.rs). Run this after a change to a parser.
#
# Usage, from the package root:
#   tools/checks/fuzz.sh [seconds] [targets]
#
# `seconds` is how long, by default 60, and `targets` which of
# fuzz/fuzz_targets/ (e.g. "dta sav"), all by default, at the same time. It
# needs a nightly Rust and cargo-fuzz:
#   rustup toolchain install nightly --profile minimal
#   cargo install cargo-fuzz
#
# What it finds is kept in fuzz/corpus/, where the next run goes on, and a file
# that shows a bug in fuzz/artifacts/. To read that file again:
#   cargo +nightly fuzz run --fuzz-dir fuzz <target> <file>

set -eu

seconds=${1:-60}
targets=${2:-dta sas7bdat sas7bcat xpt sav por}

# The files to start from: small ones, as they are read thousands of times.
files=tests/testthat/files
if [ ! -d fuzz/seeds ]; then
  mkdir -p fuzz/seeds/readstat
  tar -xf "$files/readstat/files.tar.xz" -C fuzz/seeds/readstat
fi
for target in $targets; do
  mkdir -p "fuzz/seeds/$target" "fuzz/corpus/$target"
  find "$files/haven" tests/testthat/fixtures fuzz/seeds/readstat -type f \
    \( -name "*.$target" -o -name "*.z$target" \) -size -200k \
    -exec cp {} "fuzz/seeds/$target" \;
done

cargo +nightly fuzz build --fuzz-dir fuzz

logs=$(mktemp -d)
for target in $targets; do
  (
    if cargo +nightly fuzz run --fuzz-dir fuzz "$target" \
      "fuzz/corpus/$target" "fuzz/seeds/$target" -- \
      -max_total_time="$seconds" -timeout=10 -malloc_limit_mb=1024 \
      > "$logs/$target" 2>&1; then
      echo "$target: no bugs, $(grep -E '^Done' "$logs/$target")"
    else
      echo "$target: FOUND A BUG, see $logs/$target"
      grep -E 'panicked at|SUMMARY|^artifact_prefix|Test unit written' \
        -A 1 "$logs/$target" | head -n 8
      touch "$logs/failed"
    fi
  ) &
done
wait
[ ! -e "$logs/failed" ]
