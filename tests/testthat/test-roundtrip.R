# Data written by haven must be read back as it was: the expected values are
# the data itself. Most cases are those of haven's own roundtrip tests.

# Expect ferry to read `expected` (by default `df` itself) from `df` written
# by haven in each of `formats`.
expect_roundtrip <- function(
  df,
  expected = df,
  formats = written_formats,
  value_labels = FALSE,
  ...
) {
  for (format in formats) {
    path <- do.call(local_written, c(list(df), format))
    expect_equal_data(
      read_data(path, value_labels = value_labels, ...),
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
    empty_as_na = FALSE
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

test_that("long strings that are in many rows and columns are read as written", {
  # More rows than a batch has. Rows with the same text share a strL.
  texts <- c("a text that is in many rows", NA, strrep("much longer ", 200))
  df <- data.frame(x = rep(texts, length.out = 150000))
  df$y <- rev(df$x)
  path <- withr::local_tempfile(fileext = ".dta")
  haven::write_dta(df, path, strl_threshold = 10)
  expect_lt(file.size(path), 4e6)

  expect_equal_data(read_dta(path), df)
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
    expect_equal_data(read_codes(path), data.frame(x = c(1, NA, NA, NA, NA, 0)))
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

    expect_equal_data(
      read_codes(path),
      data.frame(x = c(1, 2, 1, NA, NA, NA, NA))
    )
    expect_equal_data(
      read_codes(path, user_na = TRUE),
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

    expect_equal_data(read_codes(path), data.frame(x = c("1", "2", "3", NA)))
    expect_equal_data(
      read_codes(path, user_na = TRUE),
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

    expect_equal_data(
      read_codes(path),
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
    meta <- read_metadata(path)

    expect_equal(meta$variables$label, c("abc", NA))
    expect_equal(meta$label, "a file")
  }
})

# A column of `n` random values of a random type, some of them missing. Text is
# ASCII if `ascii`, and has up to `longest` characters.
random_column <- function(n, ascii, longest) {
  chars <- c(letters, LETTERS, 0:9, " ", ".", "'", "\"")
  if (!ascii) {
    chars <- c(chars, "\u00e9", "\u4e2d", "\u20ac", "\U1f600")
  }
  text <- function(width) {
    size <- sample.int(width + 1L, n, replace = TRUE) - 1L
    x <- vapply(size, FUN.VALUE = character(1), function(size) {
      paste(sample(chars, size, replace = TRUE), collapse = "")
    })
    # Most formats pad text with spaces.
    trimws(x, "right")
  }
  kind <- sample(
    c("dbl", "big", "cents", "int", "chr", "long", "date", "datetime", "time"),
    1L
  )
  x <- switch(
    kind,
    dbl = rnorm(n),
    big = runif(n) * 10^sample(-60:60, 1L),
    cents = round(runif(n) * 1e5) / 100,
    int = sample(c(-2147483000:-2147482900, -100:100), n, replace = TRUE),
    chr = text(sample(c(1L, 7L, 8L, 9L, 40L), 1L)),
    long = text(min(
      sample(c(60L, 254L, 255L, 256L, 700L, 2100L), 1L),
      longest
    )),
    date = as.Date("1970-01-01") + sample(-60000:60000, n, replace = TRUE),
    datetime = as.POSIXct(round(runif(n, -5e9, 5e9)), tz = "UTC"),
    time = hms::hms(round(runif(n) * 86399))
  )
  x[runif(n) < sample(c(0, 0.2, 0.9, 1), 1L, prob = c(4, 4, 1, 1))] <- NA
  x
}

test_that("random data written by haven is read like haven", {
  skip_on_cran()
  # haven reads the long text of Stata 13 files as UTF-8, though it isn't, and
  # can't read compressed SAS files with very short rows: hence `ascii` and `id`.
  random_df <- function(...) {
    n <- sample(c(0L, 1L, 7L, 300L, 999L, 1500L), 1L)
    m <- sample(c(1L, 5L, 12L), 1L)
    columns <- lapply(seq_len(m), \(i) random_column(n, ...))
    names(columns) <- paste0("v", seq_len(m))
    tibble::tibble(id = as.numeric(seq_len(n)), !!!columns)
  }

  withr::local_seed(1)
  for (i in 1:15) {
    for (format in written_formats) {
      version <- if (format$ext == "dta") format$version else Inf
      df <- random_df(
        ascii = version == 13,
        # Text of Stata files takes up to 244 bytes before version 13.
        longest = if (version < 13) 60L else 2100L
      )
      path <- do.call(local_written, c(list(df), format))
      expect_equal_data(
        read_codes(path),
        read_haven(path),
        label = paste("reading", paste(format, collapse = " "), "file", i)
      )
    }
  }
})

test_that("columns of every type have the labels haven wrote, like haven", {
  df <- data.frame(
    number = with_label(c(1.5, NA), "A number"),
    text = with_label(c("a", "b"), "Une cha\u00eene"),
    date = with_label(as.Date(c("2020-01-01", NA)), "A date"),
    datetime = with_label(
      as.POSIXct(c("2020-01-01 12:00:00", NA), tz = "UTC"),
      "A datetime"
    ),
    unlabelled = c(1, 2)
  )

  for (ext in c("dta", "sas7bdat", "sav", "xpt")) {
    path <- local_written(df, ext)

    expect_equal_data(read_codes(path), df)
    expect_equal_data(read_codes(path), read_haven(path))
  }
})

test_that("a column of value labels keeps the variable's label", {
  df <- data.frame(
    x = haven::labelled(c(1, 2), c(yes = 1, no = 2), label = "An answer")
  )

  for (ext in c("dta", "sav")) {
    path <- local_written(df, ext)

    expect_equal_data(
      read_data(path),
      data.frame(x = with_label(c("yes", "no"), "An answer"))
    )
  }
})

test_that("a column of missing codes has no label", {
  df <- data.frame(
    x = haven::labelled_spss(c(1, 9), na_values = 9, label = "An answer")
  )
  path <- local_written(df, "sav")

  expect_equal_data(
    read_codes(path, missing_codes = TRUE),
    data.frame(x = with_label(c(1, NA), "An answer"), x_missing = c(NA, "9"))
  )
})

test_that("spaces at the end of strings are kept in Stata files, as others fill up with them", {
  df <- data.frame(x = c("a  ", "  b", "   ", "abcd"))
  trimmed <- data.frame(x = c("a", "  b", "", "abcd"))

  expect_roundtrip(df, formats = formats_with("dta"), empty_as_na = FALSE)
  expect_roundtrip(
    df,
    trimmed,
    formats = formats_with(c("sas7bdat", "xpt", "sav")),
    empty_as_na = FALSE
  )
})
