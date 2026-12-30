#!/bin/sh
# Measure which lines of the R and the Rust code the tests run.
#
# Usage, from the package root, on Linux: tools/checks/coverage.sh <out_dir>
#
# Writes `r.xml` (Cobertura) and `rust.lcov` to `out_dir`, which
# .github/workflows/test-coverage.yaml uploads to Codecov. Rust code counts as
# run if the R tests or the Rust tests run it; the Rust tests themselves don't
# count as code.
#
# Needs the R packages covr and xml2, jq, and rustup's component llvm-tools.
set -eu

mkdir -p "$1"
out=$(cd "$1" && pwd)
root=$(pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
manifest=src/rust/Cargo.toml
llvm=$(rustc --print sysroot)/lib/rustlib/$(rustc -vV | sed -n 's/^host: //p')/bin

export NOT_CRAN=true FERRY_REQUIRE_FIXTURES=true
export FERRY_FIXTURES="${FERRY_FIXTURES:-$root/tests/testthat/fixtures}"
[ -d "$FERRY_FIXTURES" ] || Rscript tools/download-fixtures.R

# Every process that runs the Rust code writes what it ran to a file when it
# ends. src/Makevars sets RUSTFLAGS, but this variable comes before it.
export CARGO_ENCODED_RUSTFLAGS=-Cinstrument-coverage SAVVY_PROFILE=dev
export LLVM_PROFILE_FILE="$work/%p.profraw"

# The linker leaves out what writes these files unless told that it is needed.
# There is no C code but what savvy generates.
TESTTHAT_PARALLEL=false Rscript -e '
  args <- commandArgs(trailingOnly = TRUE)
  options(
    covr.flags = c(LDFLAGS = "-Wl,-u,__llvm_profile_runtime"),
    covr.gcov = ""
  )
  coverage <- covr::package_coverage(
    line_exclusions = "R/000-wrappers.R",
    install_path = args[[1L]],
    clean = FALSE,
    quiet = FALSE
  )
  print(coverage)
  covr::to_cobertura(coverage, args[[2L]])
' "$work/package" "$out/r.xml"

cargo test --manifest-path "$manifest" --workspace
tests=$(cargo test --manifest-path "$manifest" --workspace --no-run \
  --message-format=json | jq -r '.executable // empty | "-object=" + .')

# Processes that tests end by force may leave incomplete files.
"$llvm/llvm-profdata" merge -sparse -failure-mode=all "$work"/*.profraw \
  -o "$work/all.profdata"
# shellcheck disable=SC2086
"$llvm/llvm-cov" export -format=lcov -instr-profile="$work/all.profdata" \
  "$work/package/ferry/libs/ferry.so" $tests "$root/src/rust/src" \
  "$root/src/rust/crates" > "$work/all.lcov"

# Keep the counts of the lines before the tests, which are at the end of a file.
awk -v root="$root/" '
  /^SF:/ {
    file = substr($0, 4)
    n = 0
    tests = 0
    previous = ""
    while (!tests && (getline line < file) > 0) {
      n++
      if (previous == "#[cfg(test)]" && line ~ /^(pub\(crate\) )?mod .*\{$/) {
        tests = n
      }
      previous = line
    }
    close(file)
    print "SF:" substr(file, length(root) + 1)
  }
  /^DA:/ {
    split(substr($0, 4), count, ",")
    if (!tests || count[1] + 0 < tests) {
      print
      lines++
      run += count[2] > 0
    }
  }
  /^end_of_record/
  END { printf "Rust coverage: %.2f%%\n", 100 * run / lines > "/dev/stderr" }
' "$work/all.lcov" > "$out/rust.lcov"
