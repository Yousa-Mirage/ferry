# Data written by haven must be read back as it was: the expected values are
# the data itself. Most cases are those of haven's own roundtrip tests.

# Every kind of file haven writes: its extension and the writer's arguments.
written_formats <- list(
  list(ext = "sas7bdat"),
  list(ext = "sas7bdat", compress = "char"),
  list(ext = "sas7bdat", compress = "binary"),
  list(ext = "xpt", version = 5, name = "data"),
  list(ext = "xpt", version = 8, name = "data"),
  list(ext = "sav", compress = "byte"),
  list(ext = "sav", compress = "none"),
  list(ext = "sav", compress = "zsav"),
  list(ext = "dta", version = 8),
  list(ext = "dta", version = 10),
  list(ext = "dta", version = 12),
  list(ext = "dta", version = 13),
  list(ext = "dta", version = 14),
  list(ext = "dta", version = 15)
)

# Expect ferry to read `expected` (by default `df` itself) from `df` written
# by haven in each of `formats`.
expect_roundtrip <- function(
  df,
  expected = df,
  formats = written_formats,
  ...
) {
  for (format in formats) {
    path <- do.call(local_written, c(list(df), format))
    expect_equal(
      read_ours(path, ...),
      expected,
      label = paste("reading", paste(format, collapse = " "))
    )
  }
}

formats_with <- function(ext) {
  Filter(function(format) format$ext %in% ext, written_formats)
}

test_that("numbers, logicals and strings are read as written", {
  x <- withr::with_seed(1, runif(26))
  expect_roundtrip(
    data.frame(
      dbl = x,
      whole = 1:26,
      lgl = rep(c(TRUE, FALSE), 13),
      chr = letters
    ),
    data.frame(dbl = x, whole = 1:26, lgl = rep(1:0, 13), chr = letters)
  )
})

test_that("missing values are read as NA", {
  expect_roundtrip(
    data.frame(dbl = c(1, NA), whole = c(NA, 1L), lgl = NA, chr = c("a", NA)),
    data.frame(
      dbl = c(1, NA),
      whole = c(NA, 1),
      lgl = NA_real_,
      chr = c("a", NA)
    )
  )
})

test_that("missing strings are empty when empty strings are kept, as files have no other", {
  expect_roundtrip(
    data.frame(chr = c(NA, "", "a")),
    data.frame(chr = c("", "", "a")),
    empty_string_as_null = FALSE
  )
})

test_that("dates and datetimes are read as written", {
  dates <- as.Date(c(
    "1960-01-01",
    "1959-12-31",
    "1582-10-15",
    "2010-01-01",
    NA
  ))
  df <- data.frame(
    date = dates,
    datetime = as.POSIXct(paste(dates, "09:00:01"), tz = "UTC", optional = TRUE)
  )
  df$datetime[is.na(dates)] <- NA

  expect_roundtrip(df)
})

test_that("times are read as written, also over 24 hours", {
  expect_roundtrip(
    data.frame(time = hms::hms(c(1, NA, 86400, 100000))),
    formats = formats_with(c("sas7bdat", "xpt", "sav"))
  )
})

test_that("infinite numbers, which haven writes as missing, are read as NA", {
  expect_roundtrip(
    data.frame(x = c(Inf, 0, -Inf)),
    data.frame(x = c(NA, 0, NA))
  )
})

test_that("numbers at the limits of Stata's storage types are read as written", {
  x <- c(-127, 100, 101, -32767, 32740, 32741, -2147483647, 2147483620)

  for (n in seq_along(x)) {
    expect_roundtrip(data.frame(x = x[[n]]), formats = formats_with("dta"))
  }
  expect_roundtrip(data.frame(x = 2147483621), formats = formats_with("dta"))
})

test_that("compressed rows of repeated bytes are read as written", {
  expect_roundtrip(
    data.frame(x = strrep("a", 200), y = rep(0, 1000)),
    formats = formats_with(c("sas7bdat", "sav"))
  )
})

test_that("long strings are read as written", {
  withr::local_seed(2)
  random <- function(n) paste(sample(LETTERS, n, TRUE), collapse = "")
  for (n in c(244, 245, 255, 256, 800, 2045, 2046, 10000, 30000)) {
    # Older Stata and SAS transport formats have no strings this long.
    formats <- Filter(
      \(f) {
        !(f$ext == "dta" && f$version < 13 && n > 244) &&
          !(f$ext == "xpt" && f$version == 5 && n > 200)
      },
      written_formats
    )
    expect_roundtrip(data.frame(x = c(random(n), "b", NA)), formats = formats)
  }
})

test_that("short, missing and long strings in one strL column are read as written", {
  expect_roundtrip(
    data.frame(x = c("a", NA, strrep("a", 2046))),
    formats = Filter(\(f) f$version >= 13, formats_with("dta"))
  )
})

test_that("SPSS long strings whose short names could collide are told apart", {
  df <- data.frame(Q2 = strrep("a", 800), Q23 = strrep("b", 300))

  expect_roundtrip(df, formats = formats_with("sav"))
})

test_that("a character column with a SAS date format is read as text", {
  df <- data.frame(id = 1:2)
  df$date <- structure(c("20424", "20487"), class = "Date")

  expect_roundtrip(
    df,
    data.frame(id = 1:2, date = c("20424", "20487")),
    formats = formats_with(c("sas7bdat", "xpt"))
  )
})

test_that("factors are read as their labels, or their codes without value_labels", {
  df <- data.frame(f = factor(c("a", "b"), levels = letters[1:3]))
  formats <- formats_with(c("sav", "dta"))

  expect_roundtrip(df, data.frame(f = 1:2), formats = formats)
  expect_roundtrip(
    df,
    data.frame(f = c("a", "b")),
    formats = formats,
    value_labels = TRUE
  )
})

test_that("non-ASCII text and labels are read as written", {
  text <- c("\u00e9\u00e8", "\u00e0", "\u00ef")
  df <- data.frame(
    x = text,
    y = haven::labelled(3:1, stats::setNames(1:3, text))
  )

  expect_roundtrip(
    df,
    data.frame(x = text, y = rev(text)),
    # haven writes UTF-8 into the older Stata files too, where it isn't valid.
    formats = Filter(
      \(f) f$ext == "sav" || f$version >= 14,
      formats_with(c("sav", "dta"))
    ),
    value_labels = TRUE
  )
})

test_that("value labels are read as written", {
  labels <- list(
    num = c(a = 1, b = 3),
    chr = c(a = "b", b = "a"),
    long = c(`8 week` = "client_status_arm_1")
  )
  df <- tibble::tibble(
    num = haven::labelled(c(1, 2), labels$num),
    chr = haven::labelled(c("a", "b"), labels$chr),
    long = haven::labelled("24_week_arm_1", labels$long)
  )

  for (format in formats_with("sav")) {
    path <- do.call(local_written, c(list(df), format))
    expect_equal(read_sav_metadata(path)$value_labels, labels)
  }
})

test_that("Stata value labels at the limits of its integers are read as written", {
  labels <- c(a = -2147483647, b = 2147483620)
  df <- tibble::tibble(x = haven::labelled(c(1, 2), labels))

  for (format in formats_with("dta")) {
    path <- do.call(local_written, c(list(df), format))
    expect_equal(read_dta_metadata(path)$value_labels, list(x = labels))
  }
})

test_that("special missing values of SAS transport files are missing", {
  tagged <- haven::tagged_na("_", "a", "z")
  df <- data.frame(x = c(1, tagged, NA, 0))

  for (format in formats_with("xpt")) {
    path <- do.call(local_written, c(list(df), format))
    expect_equal(read_ours(path), data.frame(x = c(1, NA, NA, NA, NA, 0)))
  }
})

test_that("SPSS user-defined missing values of numbers are read as written", {
  df <- tibble::tibble(
    x = haven::labelled_spss(
      c(1, 2, 1, 9, 80, 85, 90),
      na_values = 9,
      na_range = c(80, 90)
    )
  )

  for (format in formats_with("sav")) {
    path <- do.call(local_written, c(list(df), format))
    meta <- read_sav_metadata(path)

    expect_equal(read_ours(path), data.frame(x = c(1, 2, 1, NA, NA, NA, NA)))
    expect_equal(
      read_ours(path, user_na = TRUE),
      data.frame(x = c(1, 2, 1, 9, 80, 85, 90))
    )
    expect_equal(meta$na_values, list(x = 9))
    expect_equal(meta$na_range, list(x = c(80, 90)))
  }
})

test_that("SPSS user-defined missing values of strings are read as written", {
  df <- tibble::tibble(
    x = haven::labelled_spss(c("1", "2", "3", "99"), na_values = "99")
  )

  for (format in formats_with("sav")) {
    path <- do.call(local_written, c(list(df), format))

    expect_equal(read_ours(path), data.frame(x = c("1", "2", "3", NA)))
    expect_equal(
      read_ours(path, user_na = TRUE),
      data.frame(x = c("1", "2", "3", "99"))
    )
    expect_equal(read_sav_metadata(path)$na_values, list(x = "99"))
  }
})

test_that("SPSS user-defined missing values of long strings are read as written", {
  df <- tibble::tibble(
    x = haven::labelled_spss(
      c("a long enough value", "none", "refused"),
      na_values = c("none", "refused")
    )
  )

  for (format in formats_with("sav")) {
    path <- do.call(local_written, c(list(df), format))

    expect_equal(
      read_ours(path),
      data.frame(x = c("a long enough value", NA, NA))
    )
    expect_equal(
      read_sav_metadata(path)$na_values,
      list(x = c("none", "refused"))
    )
  }
})

test_that("display formats and widths are read as written", {
  spss <- tibble::tibble(
    a = structure(c(1, 1, 2), format.spss = "F1.0", display_width = 10),
    b = structure(4:6, format.spss = "F2.1", display_width = 11),
    c = structure(7:9, format.spss = "N2", display_width = 12),
    d = structure(c("Text", "Text", ""), format.spss = "A4")
  )
  sas <- tibble::tibble(
    a = structure("111111111111111", format.sas = "$CHAR15"),
    b = structure(as.Date("2020-01-01"), format.sas = "DATE9"),
    c = structure(100.12345, format.sas = "10.3"),
    d = structure(100.12345, format.sas = "F10.3"),
    e = structure(100.12345, format.sas = "COMMA10.3")
  )

  spss_meta <- read_sav_metadata(local_written(spss, "sav"))$variables
  sas_meta <- read_xpt_metadata(local_written(sas, "xpt"))$variables

  expect_equal(spss_meta$format, c("F1.0", "F2.1", "N2", "A4"))
  expect_equal(spss_meta$display_width[1:3], 10:12)
  expect_equal(
    sas_meta$format,
    c("$CHAR15.", "DATE9.", "10.3", "F10.3", "COMMA10.3")
  )
})

test_that("variable and file labels are read as written", {
  df <- tibble::tibble(x = structure(1, label = "abc"), y = 2)

  for (format in written_formats[-(1:3)]) {
    path <- do.call(local_written, c(list(df), format, list(label = "a file")))
    meta <- read_readstat_metadata(path)

    expect_equal(meta$variables$label, c("abc", NA))
    expect_equal(meta$label, "a file")
  }
})
