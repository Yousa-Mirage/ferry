test_that("SPSS dates, datetimes and times have the classes haven gives them", {
  path <- fixture("spss", "datetime.sav")

  expect_identical(
    lapply(read_codes(path), class),
    lapply(read_haven(path), class)
  )
})

test_that("SPSS portable files read a slice of rows and columns", {
  path <- fixture("spss", "sample.por")
  cols <- c("MYORD", "MYCHAR")

  expect_equal_data(
    read_codes(
      path,
      skip = 1,
      n_max = 2,
      col_select = tidyselect::all_of(cols)
    ),
    read_haven(path)[cols] |> slice_rows(2:3)
  )
})

test_that("SPSS portable files with no rows read keep every column with its type", {
  path <- fixture("spss", "sample.por")

  expect_equal_data(
    read_codes(path, n_max = 0),
    read_haven(path) |> slice_rows(0)
  )
  expect_equal_data(
    read_codes(path, skip = 100),
    read_haven(path) |> slice_rows(0)
  )
})

test_that("SPSS files that don't record their row count are read whole, like haven", {
  df <- data.frame(x = c(1.5, NA, 3, 4), s = c("a", "bb", "", "ccc"))
  for (compress in c("none", "byte", "zsav")) {
    ext <- if (compress == "zsav") ".zsav" else ".sav"
    path <- withr::local_tempfile(fileext = ext)
    haven::write_sav(df, path, compress = compress)
    set_sav_row_count(path, -1L)
    expected <- read_haven(path)

    expect_equal_data(
      read_codes(path),
      expected
    )
    expect_equal_data(
      read_codes(path, skip = 1, n_max = 2),
      slice_rows(expected, 2:3)
    )
  }
})

test_that("some rows of a large SPSS file that doesn't record their number are read", {
  # More than a batch, and than a block of the file.
  n <- 250000
  df <- data.frame(x = seq_len(n) + 0.5, s = as.character(seq_len(n)))
  for (ext in c(".sav", ".zsav")) {
    path <- withr::local_tempfile(fileext = ext)
    haven::write_sav(df, path)
    set_sav_row_count(path, -1L)

    expect_equal_data(read_codes(path), df)
    expect_equal_data(read_codes(path, n_max = 5), df[1:5, ])
    expect_equal_data(
      read_codes(path, skip = 120000, n_max = 101000),
      slice_rows(df, 120001:221000)
    )
    expect_equal_data(
      read_codes(path, skip = n - 2, n_max = 5),
      slice_rows(df, (n - 1):n)
    )
    expect_equal_data(read_codes(path, skip = n), df[0, ])
  }
})

test_that("the first rows of an SPSS file that is cut off are read, with or without a row count", {
  df <- data.frame(x = c(1.5, 2.5, 3.5), y = c(1.5, 2.5, 3.5))
  path <- withr::local_tempfile(fileext = ".sav")
  haven::write_sav(df, path)
  writeBin(readBin(path, "raw", file.size(path) - 4), path)

  expect_equal_data(read_codes(path, n_max = 2), df[1:2, ])
  set_sav_row_count(path, -1L)
  expect_equal_data(read_codes(path, n_max = 2), df[1:2, ])
  expect_truncated(read_codes(path))
})

test_that("an SPSS file that is cut off inside a row is an error, with or without a row count", {
  df <- data.frame(x = c(1.5, 2.5, 3.5), y = c(1.5, 2.5, 3.5))
  for (compress in c("none", "byte")) {
    path <- withr::local_tempfile(fileext = ".sav")
    haven::write_sav(df, path, compress = compress)
    bytes <- readBin(path, "raw", file.size(path))
    # The data ends with the numbers of the last row. Compressed, codes that
    # announce them are before them.
    expect_equal(
      utils::tail(bytes, 16L),
      writeBin(c(3.5, 3.5), raw(), endian = "little")
    )
    for (cut in c(4L, 8L, 12L, if (compress == "byte") 16L)) {
      writeBin(utils::head(bytes, -cut), path)
      expect_truncated(read_codes(path))
      set_sav_row_count(path, -1L)
      expect_truncated(read_codes(path))
    }
  }
})

test_that("a compressed SPSS file with fewer rows than it records is an error, like haven", {
  withr::local_dir(withr::local_tempdir())
  df <- data.frame(x = 1:10 + 0, y = "a")
  for (path in c("few.sav", "few.zsav")) {
    haven::write_sav(df, path)
    set_sav_row_count(path, 11)

    expect_error(haven::read_sav(path), "expected number of rows")
    expect_snapshot(read_sav(path), error = TRUE)
    expect_equal_data(
      read_codes(path, skip = 2, n_max = 8),
      slice_rows(df, 3:10)
    )
  }
})

test_that("SPSS row counts the header doesn't record are counted for the metadata", {
  for (compress in c("none", "byte", "zsav")) {
    ext <- if (compress == "zsav") ".zsav" else ".sav"
    path <- withr::local_tempfile(fileext = ext)
    haven::write_sav(data.frame(x = 1:5), path, compress = compress)
    set_sav_row_count(path, -1L)

    expect_identical(read_metadata(path)$n_rows, 5)
  }
})

test_that("names and labels in SPSS files that aren't UTF-8 are read like haven", {
  path <- withr::local_tempfile(fileext = ".sav")
  gbk <- function(x) iconv(x, "UTF-8", "GBK", toRaw = TRUE)[[1L]]
  text <- strrep("0123456789", 30)
  df <- tibble::tibble(
    # A short name, a long one, and one of a string stored in several pieces.
    NAME = structure(c("a", "b"), label = "a labelQQQQ"),
    a_long_name_QQQQ = haven::labelled_spss(
      c("a long value", "none at all"),
      labels = c(labelQQQQ = "a long value"),
      na_values = "none at all"
    ),
    VLONG = c(text, "short")
  )
  haven::write_sav(df, path, label = "file QQQQ")
  patch_file(path, "QQQQ", gbk("\u5e74\u9f84"))
  patch_file(path, "NAME", gbk("\u59d3\u540d"))
  patch_file(path, "VLON", gbk("\u5907\u6ce8"))
  patch_file(path, "UTF-8", charToRaw("GBK  "))
  meta <- read_metadata(path)

  expect_equal_data(read_codes(path), read_haven(path))
  expect_equal(meta$label, "file \u5e74\u9f84")
  expect_equal(meta$value_labels, haven_attribute(path, "labels"))
  expect_equal(
    meta$na_values,
    haven_attribute(path, "na_values", user_na = TRUE)
  )
})

test_that("names keep their case in SPSS files without a record of long names", {
  path <- withr::local_tempfile(fileext = ".sav")
  haven::write_sav(data.frame(ABCD = 1:2, Q = c("a", "b")), path)
  patch_file(path, "ABCD", charToRaw("abcd"))
  bytes <- readBin(path, "raw", file.size(path))
  # Record 7 of subtype 13 becomes one of a subtype nobody knows.
  record <- grepRaw(as.raw(c(7, 0, 0, 0, 13, 0, 0, 0)), bytes, fixed = TRUE)
  bytes[record + 4L] <- as.raw(99)
  writeBin(bytes, path)

  expect_equal_data(read_codes(path), read_haven(path))
  expect_named(read_codes(path), c("abcd", "Q"))
})

test_that("invalid UTF-8 in SPSS strings becomes U+FFFD and the rest is kept", {
  # haven errors ("Unable to convert string to the requested encoding").
  path <- withr::local_tempfile(fileext = ".sav")
  haven::write_sav(data.frame(text = c("abcdef", "QQxyz")), path)
  # A byte that never starts a sequence, and a cut-off 3-byte sequence.
  patch_file(path, "abcdef", as.raw(c(0x61, 0x62, 0xff, 0x64, 0x65, 0x66)))
  patch_file(path, "QQxyz", as.raw(c(0xe4, 0xb8, 0x78, 0x79, 0x7a)))

  expect_warning(
    df <- read_codes(path),
    class = "ferry_warning_invalid_text"
  )
  expect_equal_data(df, data.frame(text = c("ab\ufffddef", "\ufffdxyz")))
})

test_that("a UTF-8 character cut off at the end of an SPSS string is dropped like haven", {
  # What a writer leaves when it cuts a multi-byte character at the field width.
  path <- withr::local_tempfile(fileext = ".sav")
  haven::write_sav(data.frame(text = c("abc\u4e2d", "xyz")), path)
  patch_file(
    path,
    "abc\u4e2d",
    as.raw(c(0x61, 0x62, 0x63, 0xe4, 0xb8, 0x20))
  )

  expect_warning(
    df <- read_codes(path),
    class = "ferry_warning_cut_off_text"
  )
  expect_equal_data(df, data.frame(text = c("abc", "xyz")))
  expect_equal_data(df, read_haven(path))
})

test_that("a GBK character cut off at the end of an SPSS string is dropped like haven", {
  path <- withr::local_tempfile(fileext = ".sav")
  write_cut_off_gbk(path, \(df) haven::write_sav(df, path, compress = "none"))
  set_sav_encoding(path, "GBK")

  expect_warning(
    df <- read_codes(path),
    class = "ferry_warning_cut_off_text"
  )
  expect_equal_data(df, data.frame(text = c("abc\u4e2d", "abcd")))
  expect_equal_data(df, read_haven(path))
})

# The strings `x` with labels and missing values that differ from others by the
# spaces before them, written to a .sav file.
write_leading_spaces <- function(x, env = parent.frame()) {
  path <- withr::local_tempfile(fileext = ".sav", .local_envir = env)
  spaced <- paste0(c(" ", "", "  "), x)
  df <- data.frame(id = 1:4)
  df$labelled <- haven::labelled(
    c(spaced, "b"),
    c(one = spaced[[1]], none = spaced[[2]], "  two" = spaced[[3]]),
    label = "  a label"
  )
  df$missing <- haven::labelled_spss(c(spaced, "b"), na_values = spaced[[1]])
  haven::write_sav(df, path)
  path
}

test_that("SPSS string values with spaces before them have their own labels, like in haven", {
  # Strings of more than 8 bytes have their labels in another record.
  for (x in c("A", "a long value")) {
    path <- write_leading_spaces(x)

    expect_equal_data(
      read_data(path, col_select = "labelled"),
      data.frame(
        labelled = with_label(c("one", "none", "  two", "b"), "  a label")
      )
    )
    expect_equal_data(
      read_data(path, col_select = "labelled"),
      read_haven(path, value_labels = TRUE)["labelled"]
    )
  }
})

test_that("SPSS string missing values with spaces before them are the ones missing, like in haven", {
  path <- write_leading_spaces("A")

  expect_equal_data(
    read_codes(path, col_select = "missing"),
    data.frame(missing = c(NA, "A", "  A", "b"))
  )
  expect_equal_data(
    read_codes(path, col_select = "missing"),
    read_haven(path)["missing"]
  )
})

test_that("an SPSS string that isn't as long as its segments is an error (haven takes variables after it)", {
  path <- withr::local_tempfile(fileext = ".sav")
  df <- data.frame(s = strrep("a", 400), n = 1, t = strrep("b", 255), u = 2)
  haven::write_sav(df, path)
  expect_equal_data(read_codes(path), df)

  # The first needs a third segment, but a number is next. The second needs a
  # shorter last one.
  for (length in c("00700", "00300")) {
    damaged <- withr::local_tempfile(fileext = ".sav")
    file.copy(path, damaged)
    patch_file(damaged, "S=00400", charToRaw(paste0("S=", length)))

    expect_damaged(read_codes(damaged), "aren't the rest of a string of")
  }
})

test_that("negative zero is the same SPSS value as zero, like in haven", {
  path <- withr::local_tempfile(fileext = ".sav")
  x <- c(-0, 0, 1)
  df <- tibble::tibble(
    single = haven::labelled_spss(x, na_values = 0),
    negative = haven::labelled_spss(x, na_values = -0),
    range = haven::labelled_spss(x, na_range = c(0, 0.5)),
    labelled = haven::labelled(x, c(zero = 0)),
    unlabelled = haven::labelled(x, c(one = 1))
  )
  # Compressed, it would be written as 0.
  haven::write_sav(df, path, compress = "none")
  expect_identical(1 / unclass(haven::read_sav(path)$unlabelled)[[1L]], -Inf)

  expect_equal_data(read_codes(path), read_haven(path))
  expect_equal_data(
    read_data(path),
    read_haven(path, value_labels = TRUE)
  )
  expect_equal_data(
    read_codes(path, missing_codes = TRUE),
    add_missing_codes(read_haven(path), haven_missing_codes(path))
  )
})

test_that("an SPSS portable file with other variables than it records is an error, like haven", {
  # It has 7.
  sample <- normalizePath(test_file("haven", "spss", "sample.por"))
  withr::local_dir(withr::local_tempdir())
  for (n in c("6", "8")) {
    path <- paste0(n, "-variables.por")
    file.copy(sample, path)
    patch_file(path, "47/5B/", charToRaw(sprintf("4%s/5B/", n)))

    expect_error(haven::read_por(path), "Failed to parse")
    expect_snapshot(read_por(path), error = TRUE)
  }
})

test_that("SPSS variables that share a set of value labels all have them, like in haven", {
  path <- withr::local_tempfile(fileext = ".sav")
  int32 <- function(i) {
    writeBin(as.integer(i), raw(), size = 4, endian = "little")
  }
  labels <- c(one = 1, two = 2)
  df <- data.frame(x = 1:3 + 0, y = 3:1 + 0, z = 1)
  df$x <- haven::labelled(df$x, labels)
  haven::write_sav(df, path)
  # The record after the labels has the positions of their variables: haven only
  # writes one there.
  bytes <- readBin(path, "raw", file.size(path))
  at <- grepRaw(int32(c(4, 1, 1)), bytes, fixed = TRUE)
  after <- bytes[(at + 12L):length(bytes)]
  writeBin(c(bytes[seq_len(at - 1L)], int32(c(4, 2, 1, 2)), after), path)

  expect_equal_data(
    read_data(path),
    read_haven(path, value_labels = TRUE)
  )
  expect_equal(
    read_metadata(path)$value_labels,
    list(x = labels, y = labels)
  )
})

# Replace the first `old` in the portable file at `path`, whose text goes on over
# lines of 80 characters.
patch_por <- function(path, old, new) {
  bytes <- readBin(path, "raw", file.size(path))
  bytes <- bytes[!bytes %in% charToRaw("\r\n")]
  at <- grepRaw(old, bytes, fixed = TRUE)
  after <- bytes[-seq_len(at + nchar(old) - 1L)]
  bytes <- c(bytes[seq_len(at - 1L)], charToRaw(new), after)
  bytes <- c(bytes, rep(charToRaw("Z"), -length(bytes) %% 80))
  writeBin(c(rbind(matrix(bytes, 80), charToRaw("\n"))), path)
}

test_that("SPSS portable variables that share a set of value labels all have them, like in haven", {
  path <- withr::local_tempfile(fileext = ".por")
  file.copy(test_file("haven", "spss", "sample.por"), path)
  # The labels of MYLABL are also those of MYNUM and, before its own, MYORD.
  patch_por(path, "D1/6/MYLABL", "D3/6/MYLABL5/MYNUM5/MYORD")

  expect_equal_data(
    read_data(path),
    read_haven(path, value_labels = TRUE)
  )
  sexes <- c(Male = 1, Female = 2)
  expect_equal(
    read_metadata(path)$value_labels,
    list(
      MYNUM = sexes,
      MYLABL = sexes,
      MYORD = c(sexes, low = 1, medium = 2, high = 3)
    )
  )
})

test_that("empty SPSS strings that have a label are read as the label, like in haven", {
  path <- withr::local_tempfile(fileext = ".sav")
  # Strings of more than 8 bytes have their labels in another record.
  labels <- c(Yes = "yes", "No answer" = "")
  df <- tibble::tibble(
    short = haven::labelled(c("yes", "", "no"), labels),
    long = haven::labelled(c("yes", "", "no, not at all"), labels),
    unlabelled = haven::labelled(c("yes", "", "no"), labels["Yes"])
  )
  haven::write_sav(df, path)

  expect_equal_data(
    read_data(path),
    data.frame(
      short = c("Yes", "No answer", "no"),
      long = c("Yes", "No answer", "no, not at all"),
      unlabelled = c("Yes", NA, "no")
    )
  )
  expect_equal_data(
    read_data(path),
    read_haven(path, value_labels = TRUE)
  )
})

test_that("empty SPSS strings that have a label are NA without value labels", {
  path <- withr::local_tempfile(fileext = ".sav")
  df <- tibble::tibble(x = haven::labelled(c("a", ""), c("No answer" = "")))
  haven::write_sav(df, path)

  expect_equal_data(read_codes(path), data.frame(x = c("a", NA)))
})

test_that("empty SPSS strings defined as missing are NA even if they have a label", {
  path <- withr::local_tempfile(fileext = ".sav")
  df <- tibble::tibble(
    x = haven::labelled_spss(c("a", ""), c("No answer" = ""), na_values = "")
  )
  haven::write_sav(df, path)

  expect_equal_data(read_data(path), data.frame(x = c("a", NA)))
  expect_equal_data(
    read_data(path, user_na = TRUE),
    data.frame(x = c("a", "No answer"))
  )
})

test_that("the ends of a range of missing SPSS portable strings are NA, like in haven", {
  path <- withr::local_tempfile(fileext = ".por")
  file.copy(test_file("haven", "spss", "sample.por"), path)
  # In MYCHAR, from "a" to "b", and "d".
  patch_por(path, "C9/character", "B1/a1/b81/dC9/character")

  expect_equal(
    read_data(path)$MYCHAR,
    c(NA, NA, "c", NA, "e"),
    ignore_attr = "label"
  )
  expect_equal_data(read_codes(path), read_haven(path))
})

test_that("empty SPSS portable strings that have a label are read as the label, like in haven", {
  path <- withr::local_tempfile(fileext = ".por")
  file.copy(test_file("haven", "spss", "sample.por"), path)
  patch_por(path, "D1/6/MYLABL", "D1/6/MYCHAR1/1/ 9/No answerD1/6/MYLABL")
  patch_por(path, "1/c-13A.9/", "1/ -13A.9/")

  expect_equal(
    read_data(path)$MYCHAR,
    c("a", "b", "No answer", "d", "e"),
    ignore_attr = "label"
  )
  expect_equal_data(
    read_data(path),
    read_haven(path, value_labels = TRUE)
  )
})

test_that("SPSS files with the bytes of numbers in the opposite order are read like haven", {
  long <- strrep("a", 40)
  df <- data.frame(number = c(1.5, NA, 3, 250))
  df$values <- haven::labelled_spss(
    c(1, 2, 98, 99),
    c(one = 1, refused = 99),
    na_values = c(98, 99),
    label = "A number"
  )
  df$range <- haven::labelled_spss(
    c(1, 2, 7, 9),
    c(one = 1),
    na_range = c(7, Inf)
  )
  df$text <- haven::labelled(c("a", "", "yes", "b"), c(Yes = "yes"))
  df$long <- haven::labelled_spss(
    c(long, "b", "", "c"),
    stats::setNames(long, "A"),
    na_values = "b"
  )
  df$very_long <- c(strrep("x", 600), "y", "", strrep("z", 256))
  df$date <- as.Date("2020-01-01") + 0:3
  for (compress in c("none", "byte")) {
    path <- withr::local_tempfile(fileext = ".sav")
    haven::write_sav(df, path, compress = compress)
    big_endian <- withr::local_tempfile(fileext = ".sav")
    write_big_endian_sav(path, big_endian)

    expect_equal_data(read_codes(big_endian), read_haven(big_endian))
    expect_equal_data(
      read_sav(big_endian, user_na = TRUE),
      read_haven(big_endian, value_labels = TRUE, user_na = TRUE)
    )
    expect_equal(read_sav_metadata(big_endian), read_sav_metadata(path))
  }
})
