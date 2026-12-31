# Changing the bytes of files: to write what haven doesn't, or as damaged files
# are.

# Replace every occurrence of the ASCII text `from` in the file at `path` with
# the bytes `to`, of the same length: to write text in encodings haven doesn't
# (e.g. Windows-1252 in a Stata 13 file, as Stata 13 itself did).
patch_file <- function(path, from, to) {
  bytes <- readBin(path, "raw", file.size(path))
  if (is.character(from)) {
    from <- charToRaw(from)
  }
  stopifnot(length(to) == length(from))
  at <- seq_along(from) - 1L
  starts <- Filter(
    function(i) identical(bytes[i + at], from),
    which(bytes == from[[1L]])
  )
  stopifnot(length(starts) > 0L)
  for (i in starts) {
    bytes[i + at] <- to
  }
  writeBin(bytes, path)
}

# Write a Stata 13 (format 117) file whose text is in GBK, as Stata 13 wrote
# it on a Chinese system: the city, its variable label and a value label are
# "北京" (Beijing).
write_gbk_dta <- function(path) {
  df <- data.frame(
    city = "QQQQ",
    num = haven::labelled(c(1L, 2L), c(QQQQ = 1L))
  )
  attr(df$city, "label") <- "QQQQ"
  haven::write_dta(df, path, version = 13)
  patch_file(path, "QQQQ", as.raw(c(0xb1, 0xb1, 0xbe, 0xa9)))
}

# Overwrite the row count in the header of the SPSS file at `path` (-1: the
# writer didn't know it, as when the data is streamed).
set_sav_row_count <- function(path, n) {
  bytes <- readBin(path, "raw", file.size(path))
  bytes[81:84] <- writeBin(as.integer(n), raw(), size = 4, endian = "little")
  writeBin(bytes, path)
}

# The GBK bytes of `x` (one string).
gbk_bytes <- function(x) {
  iconv(x, "UTF-8", "GBK", toRaw = TRUE)[[1L]]
}

# Write the strings "abc中" and "abcd" plus the first byte of "中" in GBK, as a
# writer leaves a GBK character it cut off at the field's width, using
# `write` (a haven writer called with the data frame) to `path`. Returns the
# path.
write_cut_off_gbk <- function(path, write) {
  write(data.frame(text = c("abcQQ", "abcdQ")))
  zhong <- gbk_bytes("\u4e2d")
  patch_file(path, "abcQQ", c(charToRaw("abc"), zhong))
  patch_file(path, "abcdQ", c(charToRaw("abcd"), zhong[[1L]]))
  path
}

# Replace the character encoding record (type 7, subtype 20) of the SPSS file
# at `path`, which haven writes as "UTF-8", by one naming `encoding`, or remove
# it if that is NULL. Records follow one another with no offsets, so the record
# can change length.
set_sav_encoding <- function(path, encoding) {
  bytes <- readBin(path, "raw", file.size(path))
  int32 <- function(i) writeBin(as.integer(i), raw(), size = 4L)
  record <- function(name) {
    c(int32(c(7L, 20L, 1L, nchar(name))), charToRaw(name))
  }
  old <- record("UTF-8")
  start <- grepRaw(old, bytes, fixed = TRUE)
  stopifnot(length(start) == 1L)
  before <- bytes[seq_len(start - 1L)]
  after <- bytes[-seq_len(start + length(old) - 1L)]
  writeBin(c(before, if (!is.null(encoding)) record(encoding), after), path)
}

# Have the SPSS file at `path`, written by haven, record these display settings
# (type 7, subtype 11): the integers `values`, some for each variable, with one
# more variable for every further 252 bytes of a text column.
set_sav_display <- function(path, values) {
  bytes <- readBin(path, "raw", file.size(path))
  int32 <- function(i) writeBin(as.integer(i), raw(), size = 4L)
  head <- int32(c(7L, 11L, 4L))
  start <- grepRaw(head, bytes, fixed = TRUE)
  stopifnot(length(start) == 1L)
  count_at <- start + length(head)
  count <- readBin(bytes[count_at + 0:3], "integer", size = 4L)
  before <- bytes[seq_len(start - 1L)]
  after <- bytes[-seq_len(count_at + 3L + 4L * count)]
  record <- c(head, int32(c(length(values), values)))
  writeBin(c(before, record, after), path)
}

# Make the SPSS file at `path`, written by haven, one that only says which
# `code_page` its text is in (in its record of type 7, subtype 3), as older
# files do.
set_sav_code_page <- function(path, code_page) {
  set_sav_encoding(path, NULL)
  bytes <- readBin(path, "raw", file.size(path))
  int32 <- function(i) writeBin(as.integer(i), raw(), size = 4L)
  head <- int32(c(7L, 3L, 4L, 8L))
  start <- grepRaw(head, bytes, fixed = TRUE)
  stopifnot(length(start) == 1L)
  # The last of its 8 integers.
  at <- start + length(head) + 7L * 4L
  bytes[at + 0:3] <- int32(code_page)
  writeBin(bytes, path)
}

# Set the encoding code of the SAS file at `path` (header byte 70; haven
# writes 20, UTF-8), e.g. 125 for GB18030.
set_sas_encoding <- function(path, code) {
  bytes <- readBin(path, "raw", file.size(path))
  bytes[[71L]] <- as.raw(code)
  writeBin(bytes, path)
}

# Have the header of the SAS file at `path` record `n` rows.
set_sas_row_count <- function(path, n) {
  bytes <- readBin(path, "raw", file.size(path))
  layout <- sas_layout(bytes)
  int <- layout$int
  at <- sas_row_size_at(bytes, layout) + 6L * int
  bytes[at + seq_len(int)] <- layout$int_bytes(int, n)
  writeBin(bytes, path)
}

# Where the subheader with the size of a row is in the SAS file whose bytes are
# `bytes`: its 6th integer is that, the next the number of rows, and then that
# of the deleted ones among them.
sas_row_size_at <- function(bytes, layout) {
  at <- Filter(
    \(at) all(bytes[at + 1:4] == as.raw(0xf7)),
    layout$pointers$offset
  )
  stopifnot(length(at) == 1L)
  at
}

# Leave a page without rows in the middle of the uncompressed SAS file at
# `path`: the third page of data records that it has none.
empty_sas_page <- function(path) {
  bytes <- readBin(path, "raw", file.size(path))
  layout <- sas_layout(bytes)
  type_at <- layout$pages + 4L * layout$int
  types <- vapply(type_at, layout$read_int, numeric(1), n = 2L)
  at <- type_at[types == 0x100][[3L]] + 2L
  on_page <- layout$read_int(at, 2L)
  bytes[at + 1:2] <- layout$int_bytes(2L, 0)
  writeBin(bytes, path)
  set_sas_row_count(path, read_metadata(path)$n_rows - on_page)
}

# Mark all rows as deleted of the first page of data that has deleted rows in
# the uncompressed SAS file at `path`.
delete_sas_page <- function(path) {
  bytes <- readBin(path, "raw", file.size(path))
  layout <- sas_layout(bytes)
  int <- layout$int
  read_int <- layout$read_int
  type_at <- layout$pages + 4L * int
  types <- vapply(type_at, read_int, numeric(1), n = 2L)
  page <- layout$pages[types == 0x180][[1L]]
  on_page <- read_int(page + 4L * int + 2L, 2L)
  row_size_at <- sas_row_size_at(bytes, layout)

  # A bit per row, after the rows and some unused bytes.
  rows_length <- on_page * read_int(row_size_at + 5L * int, int)
  unused <- read_int(page + 3L * int, int)
  bits_at <- page + 4L * int + 8L + rows_length + unused
  bits <- bits_at + seq_len(ceiling(on_page / 8))
  deleted <- sum(as.integer(rawToBits(bytes[bits])))
  bytes[bits] <- as.raw(0xff)
  count_at <- row_size_at + 7L * int
  count <- read_int(count_at, int) + on_page - deleted
  bytes[count_at + seq_len(int)] <- layout$int_bytes(int, count)
  writeBin(bytes, path)
}

# Integers in the SAS file (or catalog) whose bytes are `bytes`:
# `read_int(at, n)` and `int_bytes(n, value)` read and write integers of `n`
# bytes at 0-based offsets in its byte order, and `int` is its integer size.
sas_ints <- function(bytes) {
  little <- bytes[[38L]] == as.raw(1L)
  list(
    read_int = function(at, n) {
      b <- as.integer(bytes[at + seq_len(n)])
      if (!little) {
        b <- rev(b)
      }
      sum(b * 256^(seq_len(n) - 1L))
    },
    int_bytes = function(n, value) {
      b <- as.raw(value %/% 256^(seq_len(n) - 1L) %% 256)
      if (little) b else rev(b)
    },
    int = if (bytes[[33L]] == charToRaw("3")) 8L else 4L
  )
}

# The layout of the SAS file whose bytes are `bytes`, as far as tests that
# damage one need it: its `sas_ints()`, where its `pages` start, their
# `page_length`, and its subheader `pointers` in file order: `at` (where the
# pointer is), `offset` (where its subheader is, from the start of the file),
# `length`, `compression` and `type`.
sas_layout <- function(bytes) {
  ints <- sas_ints(bytes)
  read_int <- ints$read_int
  int <- ints$int
  align <- if (bytes[[36L]] == charToRaw("3")) 4L else 0L
  header_length <- read_int(196L + align, 4L)
  page_length <- read_int(200L + align, 4L)
  pointers_at <- 4L * int + 8L
  pages <- seq(header_length, length(bytes) - page_length, by = page_length)
  pointers <- do.call(
    rbind,
    lapply(pages, function(page) {
      count <- read_int(page + pointers_at - 4L, 2L)
      at <- page + pointers_at + (seq_len(count) - 1L) * 3L * int
      data.frame(
        at = at,
        offset = page + vapply(at, read_int, numeric(1), n = int),
        length = vapply(at + int, read_int, numeric(1), n = int),
        compression = as.integer(bytes[at + 2L * int + 1L]),
        type = as.integer(bytes[at + 2L * int + 2L])
      )
    })
  )
  c(
    ints,
    list(pages = pages, page_length = page_length, pointers = pointers)
  )
}

# Damage the compressed SAS file at `path` as a damaged file can be: the
# subheader pointers of rows `rows` (1-based) record a length 0x3000 longer,
# far longer than a row. Those with `cut` TRUE (recycled along `rows`) also
# point at the page's last byte, so they can't be decoded. In the fixtures
# every row is a compressed-row pointer, so the pointers in file order are the
# rows.
corrupt_sas_row_lengths <- function(path, rows, cut = FALSE) {
  bytes <- readBin(path, "raw", file.size(path))
  layout <- sas_layout(bytes)
  int <- layout$int
  pointers <- layout$pointers
  pointers <- pointers$at[pointers$compression == 4L & pointers$type == 1L]
  stopifnot(length(pointers) == read_metadata(path)$n_rows)

  cut <- rep_len(cut, length(rows))
  for (i in seq_along(rows)) {
    at <- pointers[[rows[[i]]]]
    length_at <- at + int + seq_len(int)
    longer <- layout$read_int(at + int, int) + 0x3000
    bytes[length_at] <- layout$int_bytes(int, longer)
    if (cut[[i]]) {
      bytes[at + seq_len(int)] <- layout$int_bytes(int, layout$page_length - 1L)
    }
  }
  writeBin(bytes, path)
  path
}

# Work in a temporary directory for the rest of the calling test, holding a
# copy of the RLE-compressed SAS fixture whose rows `rows` have a corrupt
# length (see `corrupt_sas_row_lengths()`), and return its name, relative to
# that directory so that messages don't depend on where it is.
local_corrupt_sas <- function(rows, cut = FALSE, env = parent.frame()) {
  original <- normalizePath(fixture("sas", "data_pandas", "test2.sas7bdat"))
  withr::local_dir(withr::local_tempdir(.local_envir = env), .local_envir = env)
  path <- "corrupt.sas7bdat"
  file.copy(original, path)
  corrupt_sas_row_lengths(path, rows, cut = cut)
}

# Damage the SAS file at `path` so that the names of columns `columns`
# (1-based) point at column text block 99, past the file's blocks.
corrupt_sas_column_names <- function(path, columns) {
  bytes <- readBin(path, "raw", file.size(path))
  layout <- sas_layout(bytes)
  int <- layout$int
  # A column name subheader's signature is all 0xFF; its entries of 8 bytes
  # (text block index, offset, length of 2 bytes each) start 8 bytes on.
  signature <- rep(as.raw(0xff), int)
  starts <- Filter(
    function(offset) identical(bytes[offset + seq_len(int)], signature),
    layout$pointers$offset
  )
  stopifnot(length(starts) == 1L)
  for (column in columns) {
    entry <- starts + int + 8L + (column - 1L) * 8L
    bytes[entry + 1:2] <- layout$int_bytes(2L, 99)
  }
  writeBin(bytes, path)
  path
}

# Damage the SAS file at `path` so that column `column` (1-based) is at `offset`
# in the rows, or has `length` bytes.
corrupt_sas_column <- function(path, column, offset = NULL, length = NULL) {
  bytes <- readBin(path, "raw", file.size(path))
  layout <- sas_layout(bytes)
  int <- layout$int
  # A column attributes subheader's signature is -4; its entries (an offset, a
  # length of 4 bytes, and 4 of flags and the type) start 8 bytes on.
  signature <- rep(as.raw(0xff), int)
  signature[layout$int_bytes(int, 1) == as.raw(1)] <- as.raw(0xfc)
  starts <- Filter(
    function(offset) identical(bytes[offset + seq_len(int)], signature),
    layout$pointers$offset
  )
  stopifnot(length(starts) == 1L)
  entry <- starts + int + 8L + (column - 1L) * (int + 8L)
  if (!is.null(offset)) {
    bytes[entry + seq_len(int)] <- layout$int_bytes(int, offset)
  }
  if (!is.null(length)) {
    bytes[entry + int + 1:4] <- layout$int_bytes(4L, length)
  }
  writeBin(bytes, path)
  path
}

# Damage the SAS format catalog at `path` (32-bit, as the fixtures are): the
# block of format `format` records one more label than it holds.
corrupt_catalog_label_count <- function(path, format) {
  bytes <- readBin(path, "raw", file.size(path))
  stopifnot(bytes[[33L]] != charToRaw("3"))
  ints <- sas_ints(bytes)
  # The format's name is 8 bytes into its block, padded with spaces.
  name <- charToRaw(formatC(format, width = -8L))
  at <- seq_along(name) - 1L
  starts <- Filter(
    function(i) identical(bytes[i + at], name),
    which(bytes == name[[1L]])
  )
  stopifnot(length(starts) == 1L)
  block <- starts - 9L
  flags <- ints$read_int(block + 2L, 2L)
  pad <- if (bitwAnd(flags, 0x08) != 0L) 4L else 0L
  used_at <- block + 42L + pad
  used <- ints$read_int(used_at, 4L)
  bytes[used_at + 1:4] <- ints$int_bytes(4L, used + 1L)
  writeBin(bytes, path)
  path
}
