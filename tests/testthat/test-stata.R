# Stata's periods and leap seconds, which haven doesn't convert.

# Named vector of the Stata period unit ("w", "m", "q", "h" or "y") of each
# column of `path` with a %tw/%tm/%tq/%th/%ty format (also left-aligned).
stata_period_units <- function(path) {
  formats <- vapply(
    haven::read_dta(path, n_max = 0),
    haven_format,
    character(1)
  )
  formats[is.na(formats)] <- ""
  units <- sub("^%-?t([wmqhy]).*$", "\\1", formats)
  units[units != formats]
}

# First day of Stata period `x` (periods since 1960) as a Date, as Stata's
# dofw()/dofm()/dofq()/dofh() do; %ty holds the year itself. Stata years have
# 52 weeks, starting on 1 January.
stata_period_start <- function(x, unit) {
  first_of_month <- function(year, month) {
    month <- rep_len(month, length(year))
    out <- rep(as.Date(NA), length(year))
    ok <- !is.na(year)
    out[ok] <- as.Date(sprintf("%04d-%02d-01", year[ok], month[ok]))
    out
  }
  switch(
    unit,
    w = first_of_month(1960 + x %/% 52, 1) + 7 * (x %% 52),
    m = first_of_month(1960 + x %/% 12, 1 + x %% 12),
    q = first_of_month(1960 + x %/% 4, 1 + 3 * (x %% 4)),
    h = first_of_month(1960 + x %/% 2, 1 + 6 * (x %% 2)),
    y = first_of_month(x, 1)
  )
}

# The columns of `path` with a %tC format (also left-aligned), whose values
# count leap seconds.
stata_leap_second_columns <- function(path) {
  formats <- vapply(
    haven::read_dta(path, n_max = 0),
    haven_format,
    character(1)
  )
  names(formats)[grepl("^%-?tC", formats)]
}

# The datetimes that `x`, which count the leap seconds since 1972, are on a
# clock without them, by R's own list of leap seconds: as Stata's cofC() does.
without_leap_seconds <- function(x) {
  ends <- as.numeric(.leap.seconds) + seq_along(.leap.seconds)
  x - findInterval(as.numeric(x), ends)
}

test_that("Stata period formats are dates (haven returns the period count)", {
  # Three of the files also have datetimes with leap seconds, tested below.
  files <- c(
    "stata13_dates",
    "stata2_113",
    "stata2_114",
    "stata2_115",
    "stata2_117",
    "stata9_115",
    "stata9_117"
  )

  for (file in files) {
    path <- fixture("stata", paste0(file, ".dta"))
    expected <- read_haven(path)

    expect_not_equal_data(
      read_codes(path),
      expected
    )

    units <- stata_period_units(path)
    for (col in names(units)) {
      expected[[col]] <- stata_period_start(expected[[col]], units[[col]])
    }
    for (col in stata_leap_second_columns(path)) {
      expected[[col]] <- without_leap_seconds(expected[[col]])
    }

    expect_equal_data(
      read_codes(path),
      expected
    )
  }
})

test_that("Stata %tC datetimes don't count leap seconds (haven's are off by them)", {
  # 23 leap seconds were before the first one, whose value is 1479596223000
  # milliseconds since 1960, and none before the second one.
  path <- fixture("stata", "stata2_117.dta")

  expect_equal(
    as.numeric(read_codes(path)$datetime_big_c),
    as.numeric(as.POSIXct(
      c("2006-11-19 22:56:40", "1959-12-31 23:35:20.41", NA),
      tz = "UTC"
    )),
    tolerance = 1e-12
  )
})

test_that("Stata %tC datetimes around leap seconds are those R's leap seconds give", {
  path <- withr::local_tempfile(fileext = ".dta")
  # Around the end of every leap second, and far from any.
  ends <- .leap.seconds + seq_along(.leap.seconds)
  times <- c(
    outer(as.numeric(ends), c(-86400, -1.5, -1, -0.5, 0, 0.5, 86400), `+`),
    -1e9,
    0,
    4e9
  )
  times <- as.POSIXct(times, tz = "UTC")
  haven::write_dta(data.frame(x = times), path)
  patch_file(path, "%tc", charToRaw("%tC"))

  expect_equal(
    as.numeric(read_codes(path)$x),
    as.numeric(without_leap_seconds(times)),
    tolerance = 1e-14
  )
})

test_that("left-aligned Stata date formats (%-td, %-tc) are dates (haven misses them)", {
  path <- withr::local_tempfile(fileext = ".dta")

  d <- as.Date(c("2020-01-31", NA, "1959-12-31"))
  t <- as.POSIXct(
    c("2020-01-31 13:45:10", NA, "1960-01-01 08:00:00"),
    tz = "UTC"
  )
  expected <- data.frame(d = d, d_fmt = d, t = t)

  df <- expected
  attr(df$d, "format.stata") <- "%-td"
  attr(df$d_fmt, "format.stata") <- "%-tdDD/NN/CCYY"
  attr(df$t, "format.stata") <- "%-tcHH:MM:SS"
  haven::write_dta(df, path)

  # haven returns the stored days and milliseconds since 1960.
  days <- as.numeric(d - as.Date("1960-01-01"))
  ms <- as.numeric(t - as.POSIXct("1960-01-01", tz = "UTC"), units = "secs") *
    1000

  expect_equal_data(
    read_haven(path),
    data.frame(d = days, d_fmt = days, t = ms),
    tolerance = 1e-15
  )
  expect_equal_data(
    read_codes(path),
    expected
  )
})

test_that("Stata %tc is a datetime whatever its display format, like haven", {
  path <- withr::local_tempfile(fileext = ".dta")

  t <- as.POSIXct(
    c("2020-01-31 13:45:10", NA, "1960-01-01 08:00:00"),
    tz = "UTC"
  )
  df <- data.frame(t = t)
  attr(df$t, "format.stata") <- "%tcHH:MM"
  haven::write_dta(df, path)

  # The date part is kept although the display format hides it.
  expect_equal_data(
    read_codes(path),
    data.frame(t = t)
  )
  expect_equal_data(
    read_codes(path),
    read_haven(path)
  )
})

test_that("old Stata (102-111) long -2147483648 is a value, not missing", {
  # Valid in formats < 113 (only 2147483647 is missing). R uses that number for
  # NA_integer_, so these longs are doubles.
  for (version in c(102, 103, 104, 105, 108, 110, 111)) {
    path <- fixture("stata", paste0("stata_int_validranges_", version, ".dta"))

    expect_equal_data(
      read_codes(path),
      data.frame(
        byte = c(-128L, 126L),
        int = c(-32768L, 32766L),
        long = c(-2147483648, 2147483646)
      )
    )
  }
})

test_that("Stata long is double before format 113, also with no rows", {
  path <- fixture("stata", "stata_int_validranges_104.dta")
  expected <- data.frame(
    byte = c(-128L, 126L),
    int = c(-32768L, 32766L),
    long = c(-2147483648, 2147483646)
  )

  expect_identical(read_codes(path), expected)
  expect_identical(read_codes(path, n_max = 0), slice_rows(expected, 0))
})

test_that("Stata long is integer from format 113, also with no rows", {
  path <- fixture("stata", "stata_int_validranges_113.dta")
  # haven reads every number as a double.
  expected <- read_haven(path)
  expected[] <- lapply(expected, as.integer)

  expect_identical(read_codes(path), expected)
  expect_identical(read_codes(path, n_max = 0), slice_rows(expected, 0))
})

test_that("invalid bytes in Stata strings become U+FFFD (haven keeps the raw bytes)", {
  path <- fixture("stata", "stata1_encoding_118.dta")
  expected <- read_haven(path)

  expect_warning(
    df <- read_codes(path),
    class = "ferry_warning_invalid_text"
  )
  expect_not_equal_data(df, expected)

  # iconv() writes each invalid byte as "<xx>". (Its `sub` can't insert U+FFFD
  # directly: tests run in a C locale.)
  bytes_marked <- iconv(expected$kreis1849, "UTF-8", "UTF-8", sub = "byte")
  expected$kreis1849 <- gsub("<[0-9a-f]{2}>", "\uFFFD", bytes_marked)

  expect_equal_data(df, expected)
})

test_that("Stata 102 and 103 files haven can't read match newer versions", {
  # Each holds the same data as its newer twin, which haven reads.
  for (old in names(stata_twins)) {
    old_path <- fixture("stata", paste0(old, ".dta"))
    expect_error(read_haven(old_path))

    # stata-compat-102 was written without the string column `s10`.
    new_path <- fixture("stata", paste0(stata_twins[[old]], ".dta"))
    theirs <- read_haven(new_path)
    missing <- if (old == "stata-compat-102") "s10" else character()

    expect_equal_data(
      read_codes(old_path),
      theirs[setdiff(names(theirs), missing)]
    )
  }
})

test_that("value labels of old Stata files are applied like haven::as_factor()", {
  # Up to format 105 tables list 2-byte values and 8-byte labels; until 110
  # their names are 9 bytes long.
  for (version in c(104, 105, 108)) {
    path <- fixture("stata", paste0("stata4_", version, ".dta"))

    expect_equal_data(
      read_data(path),
      read_haven(path, value_labels = TRUE)
    )
  }
})

test_that("labels of Stata special missing values don't apply: the values are null (haven labels them)", {
  x <- c(1, 2, haven::tagged_na("a"))
  labels <- c(yes = 1, refused = haven::tagged_na("a"))
  path <- local_written(data.frame(x = haven::labelled(x, labels)), "dta")

  expect_equal_data(
    read_haven(path, value_labels = TRUE),
    data.frame(x = c("yes", "2", "refused"))
  )
  expect_equal_data(read_data(path), data.frame(x = c("yes", "2", NA)))
})

test_that("value labels of Stata 102 and 103 files are those of their newer twins", {
  for (version in c(102, 103)) {
    path <- fixture("stata", paste0("stata4_", version, ".dta"))

    expect_equal_data(
      read_data(path),
      read_haven(fixture("stata", "stata4_104.dta"), value_labels = TRUE)
    )
  }
})

test_that("Stata 13 Windows-1252 text that fills its width is read whole, like haven", {
  path <- withr::local_tempfile(fileext = ".dta")
  haven::write_dta(
    data.frame(city = c("Dusseldorf", "Koln")),
    path,
    version = 13
  )
  # One byte each in Windows-1252, two in UTF-8: "D\u00fcsseldorf" outgrows str10.
  patch_file(
    path,
    "Dusseldorf",
    c(charToRaw("D"), as.raw(0xfc), charToRaw("sseldorf"))
  )
  patch_file(path, "Koln", c(charToRaw("K"), as.raw(0xf6), charToRaw("ln")))

  expect_equal_data(
    read_codes(path),
    data.frame(city = c("D\u00fcsseldorf", "K\u00f6ln"))
  )
  expect_equal_data(
    read_codes(path),
    read_haven(path)
  )
})

test_that("encoding reads Stata 13 text in another code page, like haven", {
  path <- withr::local_tempfile(fileext = ".dta")
  write_gbk_dta(path)

  expect_equal_data(
    read_data(path, encoding = "GBK"),
    data.frame(
      city = with_label(rep("\u5317\u4eac", 2), "\u5317\u4eac"),
      num = c("\u5317\u4eac", "2")
    )
  )
  expect_equal_data(
    read_data(path, encoding = "GBK"),
    read_haven(path, value_labels = TRUE, encoding = "GBK")
  )
})

test_that("encoding = 'UTF-8' reads UTF-8 text haven wrote into a Stata 13 file", {
  path <- withr::local_tempfile(fileext = ".dta")
  expected <- data.frame(city = c("D\u00fcsseldorf", "K\u00f6ln"))
  haven::write_dta(expected, path, version = 13)

  expect_equal_data(
    read_codes(path, encoding = "UTF-8"),
    expected
  )
  expect_equal_data(
    read_codes(path, encoding = "UTF-8"),
    read_haven(path, encoding = "UTF-8")
  )
})

test_that("encoding reads the text of old Stata files in a DOS code page, like haven", {
  path <- withr::local_tempfile(fileext = ".dta")
  haven::write_dta(data.frame(x = "QQQQ"), path, version = 8)
  patch_file(
    path,
    "QQQQ",
    iconv("\u00e4\u00f6\u00fc\u00df", "UTF-8", "CP850", toRaw = TRUE)[[1]]
  )

  expect_equal_data(
    read_codes(path, encoding = "cp850"),
    read_haven(path, encoding = "cp850")
  )
  expect_equal_data(
    read_codes(path, encoding = "cp850"),
    data.frame(x = "\u00e4\u00f6\u00fc\u00df")
  )
})

test_that("without encoding, UTF-8 text in a Stata 13 file is read as Windows-1252, like haven", {
  path <- withr::local_tempfile(fileext = ".dta")
  utf8 <- c("D\u00fcsseldorf", "K\u00f6ln")
  haven::write_dta(data.frame(city = utf8), path, version = 13)

  expect_equal_data(
    read_codes(path),
    data.frame(city = iconv(utf8, "windows-1252", "UTF-8"))
  )
  expect_equal_data(
    read_codes(path),
    read_haven(path)
  )
})

test_that("bytes Windows-1252 doesn't define are read as C1 controls", {
  # haven's iconv errors on them on Linux and macOS, not on Windows.
  path <- withr::local_tempfile(fileext = ".dta")
  haven::write_dta(data.frame(text = "abc"), path, version = 13)
  patch_file(path, "abc", as.raw(c(0x61, 0x8d, 0x63)))

  expect_equal_data(
    read_codes(path),
    data.frame(text = "a\u008dc")
  )
})

test_that("encoding with a Stata 118 file overrides its UTF-8 too", {
  path <- withr::local_tempfile(fileext = ".dta")
  utf8 <- c("D\u00fcsseldorf", "K\u00f6ln")
  haven::write_dta(data.frame(city = utf8), path, version = 14)

  expect_equal_data(
    read_codes(path, encoding = "windows-1252"),
    data.frame(city = iconv(utf8, "windows-1252", "UTF-8"))
  )
})

test_that("a Stata 119 file with more variables than 118 allows is read like haven reads it", {
  # 1 row, 32,999 variables: 119 stores the count in 4 bytes, 118 in 2.
  path <- local_gunzipped_fixture(
    "stata",
    "stata1_119.dta.gz",
    fileext = ".dta"
  )

  # haven's datetimes are off in the last bit.
  expect_equal_data(
    read_codes(path),
    read_haven(path),
    tolerance = 1e-15
  )
})

test_that("a Stata 119 file with more variables than 118 allows has haven's variables", {
  path <- local_gunzipped_fixture(
    "stata",
    "stata1_119.dta.gz",
    fileext = ".dta"
  )

  expect_equal_data(
    read_metadata(path)$variables,
    haven_variables(path)
  )
})

test_that("a GBK character cut off at the end of a Stata string is dropped like haven", {
  path <- withr::local_tempfile(fileext = ".dta")
  write_cut_off_gbk(path, \(df) haven::write_dta(df, path, version = 13))

  expect_warning(
    df <- read_codes(path, encoding = "GBK"),
    class = "ferry_warning_cut_off_text"
  )
  expect_equal_data(df, data.frame(text = c("abc\u4e2d", "abcd")))
  expect_equal_data(df, read_haven(path, encoding = "GBK"))
})

test_that("binary strLs are read up to their first NUL, like haven", {
  path <- withr::local_tempfile(fileext = ".dta")
  text <- strrep("0123456789", 300)
  haven::write_dta(data.frame(x = c(text, "short")), path)
  # The type of a strL (0x82 for text, 0x81 for bytes) is before its length.
  bytes <- readBin(path, "raw", file.size(path))
  at <- grepRaw(charToRaw(text), bytes, fixed = TRUE)
  expect_equal(bytes[at - 5L], as.raw(0x82))
  bytes[at - 5L] <- as.raw(0x81)
  bytes[at + 5L] <- as.raw(0)
  writeBin(bytes, path)

  expect_equal_data(read_codes(path), read_haven(path))
  expect_equal(read_codes(path)$x, c("01234", "short"))
})

test_that("Stata value labels that are cut off are an error (haven leaves them out)", {
  df <- data.frame(id = 1:2)
  df$x <- haven::labelled(c(1, 2), c(no = 1, yes = 2))
  # Files from Stata 13 on have tags, with one of 12 bytes after the labels.
  for (version in c(12, 15)) {
    path <- withr::local_tempfile(fileext = ".dta")
    haven::write_dta(df, path, version = version)
    bytes <- readBin(path, "raw", file.size(path))

    for (cut in c(13, 25, 40)) {
      writeBin(utils::head(bytes, -cut), path)
      expect_truncated(read_codes(path))
    }
  }
})

test_that("a Stata value label past the end of the labels' text is an error, like in haven", {
  path <- withr::local_tempfile(fileext = ".dta")
  df <- data.frame(id = 1:2)
  df$x <- haven::labelled(c(1L, 2L), c(no = 7L, yes = 8L))
  haven::write_dta(df, path)
  # The labels start at 0 and 3 in their text; then come their values.
  int32 <- function(x) {
    writeBin(as.integer(x), raw(), size = 4, endian = "little")
  }
  patch_file(path, int32(c(0, 3, 7, 8)), int32(c(0, 300, 7, 8)))

  expect_error(read_haven(path))
  expect_damaged(read_codes(path), "value labels x are damaged")
})

test_that("some rows and columns of Stata long strings are read as written", {
  # haven writes strings that are the same once, for the first cell that has
  # them, which may be one that isn't read.
  long <- function(x) paste0(x, strrep("-", 3000))
  df <- data.frame(
    x = c(long(c("a", "b", "a", "c", "b")), "", long(c("d", "a"))),
    id = 1:8,
    y = c(long(c("e", "a", "d")), "", long(c("b", "f", "f", "c")))
  )

  for (version in c(13, 14)) {
    path <- withr::local_tempfile(fileext = ".dta")
    haven::write_dta(df, path, version = version)

    for (columns in list(c("x", "id", "y"), "x", "y", "id")) {
      for (skip in 0:8) {
        for (n_max in 0:(8 - skip)) {
          expect_equal_data(
            read_codes(
              path,
              col_select = tidyselect::all_of(columns),
              skip = skip,
              n_max = n_max,
              empty_as_na = FALSE
            ),
            slice_rows(df[columns], skip + seq_len(n_max))
          )
        }
      }
    }
  }
})

test_that("reading some rows of a Stata file only reads their long strings", {
  path <- withr::local_tempfile(fileext = ".dta")
  df <- data.frame(x = strrep(c("a", "b", "c", "d"), 3000))
  haven::write_dta(df, path)
  # "GSO" is before each string: damage that of the third.
  bytes <- readBin(path, "raw", file.size(path))
  third <- grepRaw(charToRaw("GSO"), bytes, fixed = TRUE, all = TRUE)[[3]]
  bytes[third] <- as.raw(0)
  writeBin(bytes, path)

  expect_damaged(read_codes(path), "invalid strls tag")
  expect_equal_data(read_codes(path, n_max = 0), slice_rows(df, 0))
  expect_equal_data(read_codes(path, n_max = 2), slice_rows(df, 1:2))
})
