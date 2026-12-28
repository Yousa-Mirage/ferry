#!/bin/sh
# Export the test cases of ReadStat (https://github.com/WizardMac/ReadStat) to
# tests/testthat/files/readstat, from a checkout of it.
#
# Usage, from the package root: tools/readstat-cases/make.sh <ReadStat checkout>
#
# Needs a C compiler, iconv, zlib, Python 3, and R with jsonlite.
set -eu

checkout=$1
src=$checkout/src
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/files"

cc -w -O1 -std=gnu11 -DHAVE_ZLIB=1 -I"$src" -I"$src/test" \
  -o "$work/export" tools/readstat-cases/export.c \
  "$src"/*.c "$src"/sas/*.c "$src"/spss/*.c "$src"/stata/*.c \
  "$src"/test/test_buffer.c "$src"/test/test_buffer_io.c \
  "$src"/test/test_dta.c "$src"/test/test_error.c "$src"/test/test_read.c \
  "$src"/test/test_sas.c "$src"/test/test_sav.c "$src"/test/test_write.c \
  ${LIBS:--liconv -lz -lm}
# The files hold the time they say they were written at in local time.
TZ=UTC "$work/export" "$work/files"
cp "$checkout"/resources/*.dta "$checkout"/resources/*.sav \
  "$checkout"/resources/*.sas7bdat "$checkout"/resources/*.sas7bcat \
  "$work/files"

dest=tests/testthat/files/readstat
mkdir -p "$dest"
cp "$checkout/LICENSE" "$dest/LICENSE"
Rscript tools/readstat-cases/cases.R "$work/files" "$dest"
python3 tools/readstat-cases/pack.py "$work/files" "$dest/files.tar.xz"
