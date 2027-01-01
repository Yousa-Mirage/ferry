test_that("skip and n_max count only rows not marked deleted, like haven", {
  # Header: 2097 physical rows, 9 marked deleted (rows 69-72, 97, 1218-1221 of
  # the physical ones). SAS itself reports 2088.
  path <- fixture("sas", "data_pandas", "load_log.sas7bdat")
  expected <- read_haven(path)

  expect_equal_data(
    read_codes(path, skip = 60, n_max = 40),
    slice_rows(expected, 61:100)
  )
  expect_equal_data(
    read_codes(path, skip = 2080),
    slice_rows(expected, 2081:2088)
  )
  expect_equal_data(
    read_codes(path, n_max = 0),
    slice_rows(expected, 0)
  )
})

test_that("SAS MONNAME columns are dates in the year and quarter of their rows", {
  # The file has these as columns, too.
  df <- read_codes(fixture("sas", "data_pandas", "productsales.sas7bdat"))

  expect_equal_data(
    data.frame(
      YEAR = as.numeric(format(df$MONTH, "%Y")),
      QUARTER = as.numeric(substr(quarters(df$MONTH), 2, 2))
    ),
    data.frame(YEAR = as.vector(df$YEAR), QUARTER = as.vector(df$QUARTER))
  )
})

test_that("SAS dates and datetimes after year 4000 are the dates written, like haven", {
  # SAS has no 29 February in the years 4000 and 8000.
  dates <- as.Date(c(
    "3999-12-31",
    "4000-02-28",
    "4000-03-01",
    "7777-07-07",
    "8000-02-28",
    "8000-03-01",
    "9999-12-31"
  ))
  expected <- data.frame(
    date = dates,
    datetime = as.POSIXct(paste(dates, "12:30:15"), tz = "UTC")
  )
  sas7bdat <- withr::local_tempfile(fileext = ".sas7bdat")
  xpt <- withr::local_tempfile(fileext = ".xpt")
  haven::write_sas(expected, sas7bdat)
  haven::write_xpt(expected, xpt, name = "dates")

  for (path in c(sas7bdat, xpt)) {
    expect_equal_data(read_codes(path), expected)
    expect_equal_data(read_codes(path), read_haven(path))
  }
})

test_that("empty rows at the end of a SAS transport v8 file are kept, like haven", {
  path <- withr::local_tempfile(fileext = ".xpt")
  for (text in list(c("a", "", ""), c("", "", ""))) {
    df <- data.frame(x = text)
    haven::write_xpt(df, path, version = 8, name = "blank")

    expect_equal_data(read_codes(path, empty_as_na = FALSE), df)
    expect_equal_data(
      read_codes(path, empty_as_na = FALSE),
      read_haven(path, empty_as_na = FALSE)
    )
  }
})

test_that("empty rows at the end of a SAS transport v5 file are kept if too long for padding, like haven", {
  path <- withr::local_tempfile(fileext = ".xpt")
  df <- data.frame(x = c(strrep("a", 80), "", ""))
  haven::write_xpt(df, path, version = 5, name = "blank")

  expect_equal_data(read_codes(path, empty_as_na = FALSE), df)
  expect_equal_data(
    read_codes(path, empty_as_na = FALSE),
    read_haven(path, empty_as_na = FALSE)
  )
})

test_that("short empty rows at the end of a SAS transport v5 file are taken for padding, like haven", {
  path <- withr::local_tempfile(fileext = ".xpt")
  haven::write_xpt(
    data.frame(x = c("a", "", "")),
    path,
    version = 5,
    name = "blank"
  )

  expect_equal_data(read_codes(path), data.frame(x = "a"))
  expect_equal_data(read_codes(path), read_haven(path))
})

test_that("empty rows of a SAS transport v5 file that can't be padding are read (haven drops them)", {
  path <- withr::local_tempfile(fileext = ".xpt")
  # 4 rows of 50 bytes, padded with 40 bytes: too few for another row.
  df <- data.frame(x = c(strrep("a", 50), "", "", ""))
  haven::write_xpt(df, path, version = 5, name = "blank")

  expect_equal_data(read_codes(path, empty_as_na = FALSE), df)
  expect_equal(nrow(haven::read_xpt(path)), 1L)
})

test_that("a SAS file with no variables reads as an empty data frame (haven errors)", {
  path <- fixture("sas", "data_pandas", "zero_variables.sas7bdat")

  # haven's ReadStat also prints the parse error to R's standard output.
  expect_output(
    expect_error(haven::read_sas(path)),
    "Error parsing page 0"
  )
  expect_equal_data(
    read_codes(path),
    data.frame()
  )
})

test_that("catalog_file labels SAS columns like haven", {
  path <- fixture("sas", "haven", "hadley.sas7bdat")
  catalog <- fixture("sas", "haven", "formats.sas7bcat")

  expect_equal_data(
    read_data(path, catalog_file = catalog),
    read_haven(path, value_labels = TRUE, catalog_file = catalog)
  )
})

test_that("catalog_file with value_labels = FALSE keeps the codes", {
  path <- fixture("sas", "haven", "hadley.sas7bdat")
  catalog <- fixture("sas", "haven", "formats.sas7bcat")

  expect_equal_data(
    read_codes(path, catalog_file = catalog),
    read_codes(path)
  )
})

test_that("catalog_file labels SAS columns with no rows too", {
  path <- fixture("sas", "haven", "hadley.sas7bdat")
  catalog <- fixture("sas", "haven", "formats.sas7bcat")

  expect_equal_data(
    read_data(path, catalog_file = catalog, n_max = 0),
    read_haven(path, value_labels = TRUE, catalog_file = catalog) |>
      slice_rows(0)
  )
})

test_that("empty SAS strings that have a label are read as the label, like in haven", {
  path <- test_file("haven", "sas", "hadley.sas7bdat")
  catalog <- withr::local_tempfile(fileext = ".sas7bcat")
  file.copy(test_file("haven", "sas", "formats.sas7bcat"), catalog)
  # The label of "m", "Male", becomes that of the empty string.
  value <- formatC("m", width = -16L)
  patch_file(catalog, value, charToRaw(strrep(" ", 16L)))

  expect_equal(
    read_data(path, catalog_file = catalog)$gender,
    c("Female", "Female", "Female", "Male", "m", "m", "m", "m"),
    ignore_attr = "label"
  )
  expect_equal_data(
    read_data(path, catalog_file = catalog),
    read_haven(path, value_labels = TRUE, catalog_file = catalog)
  )
})

test_that("labels of SAS special missing values don't apply: the values are null (haven labels them)", {
  path <- test_file("haven", "sas", "tagged-na.sas7bdat")
  catalog <- local_catalog_with_a_labelled_5()

  expect_equal_data(
    read_haven(path, value_labels = TRUE, catalog_file = catalog),
    data.frame(x = c("1", "2", "3", "4", "Zebra", "Apple", NA, NA))
  )
  expect_equal_data(
    read_data(path, catalog_file = catalog),
    data.frame(x = c("1", "2", "3", "4", "Zebra", NA, NA, NA))
  )
})

test_that("a GB18030 character cut off at the end of a SAS string is dropped like haven", {
  path <- withr::local_tempfile(fileext = ".sas7bdat")
  write_cut_off_gbk(path, \(df) haven::write_sas(df, path))
  set_sas_encoding(path, 125)

  expect_warning(
    df <- read_codes(path),
    class = "ferry_warning_cut_off_text"
  )
  expect_equal_data(df, data.frame(text = c("abc\u4e2d", "abcd")))
  expect_equal_data(df, read_haven(path))
})

test_that("numbers in compressed SAS files that look like SAS's own signatures are read, like haven", {
  # The first bytes of these are those of the subheaders that hold metadata;
  # the numbers are from ReadStat's tests. SAS stores such short rows
  # uncompressed, among the metadata.
  df <- data.frame(
    x = c(
      100,
      0.0010449746331455659,
      -1.3177858745490654e-51,
      4.4841929648653507e-13
    )
  )

  for (compress in c("char", "binary")) {
    path <- local_written(df, "sas7bdat", compress = compress)
    expect_equal_data(read_codes(path), df)
  }
})

test_that("a SAS column past the end of the rows is an error, like in haven", {
  path <- withr::local_tempfile(fileext = ".sas7bdat")
  haven::write_sas(data.frame(a = 1:2, b = c("x", "y"), c = 3:4), path)
  corrupt_sas_column(path, 3, offset = 1000)

  expect_error(read_haven(path))
  expect_damaged(read_codes(path), "column 3 has 8 bytes at 1000, past the end")
})

test_that("a SAS numeric column of more than 8 bytes is an error, like in haven", {
  path <- withr::local_tempfile(fileext = ".sas7bdat")
  haven::write_sas(data.frame(a = 1:2, b = c("x", "y"), c = 3:4), path)
  corrupt_sas_column(path, 1, length = 9)

  expect_error(read_haven(path))
  expect_damaged(read_codes(path), "column 1 has numbers of 9 bytes")
})

test_that("a SAS file whose dataset name isn't ASCII is read, like in haven", {
  path <- withr::local_tempfile(fileext = ".sas7bdat")
  haven::write_sas(data.frame(x = c("a", "b"), y = 1:2), path)
  set_sas_encoding(path, 29)
  # The dataset's name, which haven leaves empty.
  bytes <- readBin(path, "raw", file.size(path))
  bytes[93:96] <- charToRaw("Ma\xdfe")
  writeBin(bytes, path)

  expect_equal_data(read_codes(path), read_haven(path))
})

test_that("a SAS row moved to a page no file can have is an error, like in haven", {
  path <- withr::local_tempfile(fileext = ".sas7bdat")
  df <- data.frame(x = 1:4, y = strrep("a", 200))
  haven::write_sas(df, path, compress = "char")
  bytes <- readBin(path, "raw", file.size(path))
  layout <- sas_layout(bytes)
  int <- layout$int
  rows <- which(layout$pointers$compression == 4L)
  # The second row was moved to where the last one is, 2^64 bytes on: its page
  # and subheader, counted from 1, and the code of a reference.
  at <- layout$pointers$at[[rows[[2L]]]]
  page <- 2^64 / layout$page_length + 1
  bytes[at + seq_len(int)] <- layout$int_bytes(int, page)
  bytes[at + int + seq_len(int)] <- layout$int_bytes(int, rows[[4L]])
  bytes[at + 2L * int + 1L] <- as.raw(3L)
  writeBin(bytes, path)

  expect_error(read_haven(path))
  expect_damaged(read_codes(path), "no file has a page 281474976710656")
})

# Write `df` with haven to a compressed SAS file at `path`, and make its rows
# `longer` times 4112 bytes longer: each ends in as many commands (0x6FFF) for
# that many spaces, which no column is in, and which aren't there if not
# `stored`, as if the length of the rows were damaged.
write_long_sas_rows <- function(df, path, longer, stored = TRUE) {
  haven::write_sas(df, path, compress = "char")
  bytes <- readBin(path, "raw", file.size(path))
  layout <- sas_layout(bytes)
  int <- layout$int
  row_size <- layout$pointers$offset[[which(layout$pointers$length == 808)]]
  length_at <- row_size + 5L * int
  row_length <- layout$read_int(length_at, int) + 4112 * longer
  bytes[length_at + seq_len(int)] <- layout$int_bytes(int, row_length)

  rows <- layout$pointers[layout$pointers$compression == 4L, ]
  end <- min(rows$offset)
  for (i in seq_len(if (stored) nrow(rows) else 0L)) {
    row <- c(
      bytes[rows$offset[[i]] + seq_len(rows$length[[i]])],
      rep(as.raw(c(0x6f, 0xff)), longer)
    )
    end <- end - length(row)
    bytes[end + seq_along(row)] <- row
    at <- rows$at[[i]]
    page <- layout$page_length
    # Pages start after a header of a page's length.
    bytes[at + seq_len(int)] <- layout$int_bytes(int, end %% page)
    bytes[at + int + seq_len(int)] <- layout$int_bytes(int, length(row))
  }
  writeBin(bytes, path)
  layout$page_length
}

test_that("compressed SAS rows longer than a page are read, like in haven", {
  path <- withr::local_tempfile(fileext = ".sas7bdat")
  df <- data.frame(x = 1:3, y = c("a", "b", "c"))
  page_length <- write_long_sas_rows(df, path, longer = 100)
  expect_lt(page_length, 4112 * 100)

  expect_equal_data(read_codes(path), df)
  expect_equal_data(read_haven(path), df)
})

test_that("compressed SAS rows too short for the length of a row are an error", {
  path <- withr::local_tempfile(fileext = ".sas7bdat")
  df <- data.frame(x = 1:3, y = c("a", "b", "c"))
  write_long_sas_rows(df, path, longer = 1e5, stored = FALSE)

  expect_damaged(read_codes(path), "bytes can't decode to 411200")
})

test_that("SAS transport files have the same numbers as in haven, of any size", {
  withr::local_seed(1)
  n <- 20000L
  path <- withr::local_tempfile(fileext = ".xpt")
  haven::write_xpt(data.frame(x = rep(0, n)), path)
  # Any sign, exponent and digits, the first of which isn't zero.
  numbers <- matrix(as.raw(sample(0:255, 8L * n, replace = TRUE)), 8L)
  numbers[2L, ] <- as.raw(sample(16:255, n, replace = TRUE))
  # Numbers with few digits.
  numbers[-(1:3), seq_len(n / 2L)] <- as.raw(0)
  bytes <- readBin(path, "raw", file.size(path))
  data <- length(bytes) - 8L * n
  writeBin(c(bytes[seq_len(data)], numbers), path)

  expected <- read_haven(path)
  expect_gt(length(unique(expected$x)), n * 0.95)
  expect_equal_data(read_data(path), expected)
})

test_that("a SAS file with more rows than it records is read up to those, like haven", {
  uncompressed <- withr::local_tempfile(fileext = ".sas7bdat")
  suppressWarnings(haven::write_sas(
    data.frame(x = seq_len(50000) + 0),
    uncompressed
  ))
  compressed <- withr::local_tempfile(fileext = ".sas7bdat")
  file.copy(fixture("sas", "data_AHS2013", "ratiov.sas7bdat"), compressed)
  for (file in c(uncompressed, compressed)) {
    set_sas_row_count(file, 3000)
    for (threads in c(1, 4)) {
      ours <- read_codes(file, threads = threads)

      expect_equal(nrow(ours), 3000)
      expect_equal_data(ours, read_haven(file))
    }
  }
})

test_that("a SAS file with more rows is read alike by several threads, like haven", {
  path <- withr::local_tempfile(fileext = ".sas7bdat")
  suppressWarnings(haven::write_sas(data.frame(x = seq_len(3e5) + 0), path))
  # Several batches of at most 100,000 rows: only these use more threads.
  set_sas_row_count(path, 250000)

  expected <- read_haven(path)
  expect_equal(nrow(expected), 250000)
  for (threads in c(1, 4)) {
    expect_equal_data(read_codes(path, threads = threads), expected)
  }
})

test_that("a SAS page without rows isn't the end of the file, like in haven", {
  path <- withr::local_tempfile(fileext = ".sas7bdat")
  suppressWarnings(haven::write_sas(data.frame(x = seq_len(5e4) + 0), path))
  empty_sas_page(path)

  expected <- read_haven(path)
  expect_gt(nrow(expected), 3e4)
  expect_equal_data(read_codes(path), expected)
  expect_equal_data(
    read_codes(path, skip = 3e4),
    slice_rows(expected, 30001:nrow(expected))
  )
})

test_that("rows from anywhere in a large SAS file are those haven reads", {
  path <- withr::local_tempfile(fileext = ".sas7bdat")
  suppressWarnings(haven::write_sas(data.frame(x = seq_len(4e5) + 0), path))
  # So that rows aren't where the number of rows of a page says.
  empty_sas_page(path)

  expected <- read_haven(path)
  n <- nrow(expected)
  expect_gt(n, 3.9e5)
  for (skip in c(1, 1e5, 123456, 2.5e5, n - 5)) {
    expect_equal_data(
      read_codes(path, skip = skip, threads = 4),
      slice_rows(expected, (skip + 1):n)
    )
    expect_equal_data(
      read_codes(path, skip = skip, n_max = 5, threads = 4),
      slice_rows(expected, skip + 1:5)
    )
  }
})

test_that("a SAS page whose rows are all deleted isn't the end, like in haven", {
  path <- withr::local_tempfile(fileext = ".sas7bdat")
  file.copy(fixture("sas", "data_pandas", "load_log.sas7bdat"), path)
  delete_sas_page(path)

  expected <- read_haven(path)
  expect_lt(nrow(expected), 2088)
  expect_equal_data(read_codes(path), expected)
  expect_equal_data(
    read_codes(path, skip = nrow(expected) - 100),
    slice_rows(expected, nrow(expected) - 99:0)
  )
})

test_that("a SAS file with fewer rows than it records is an error, like in haven", {
  uncompressed <- withr::local_tempfile(fileext = ".sas7bdat")
  suppressWarnings(haven::write_sas(
    data.frame(x = seq_len(50000) + 0),
    uncompressed
  ))
  compressed <- withr::local_tempfile(fileext = ".sas7bdat")
  file.copy(fixture("sas", "data_AHS2013", "ratiov.sas7bdat"), compressed)
  for (file in c(uncompressed, compressed)) {
    set_sas_row_count(file, 50001)
    for (threads in c(1, 4)) {
      expect_truncated(read_sas(file, threads = threads))
    }
    expect_error(haven::read_sas(file), "expected number of rows")
  }
})
