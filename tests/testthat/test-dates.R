test_that("a date with a fraction of a day is the day it's in, as R prints haven's", {
  dates <- structure(c(100.6, -100.6, 0.5, -0.5, -3653.4), class = "Date")
  expected <- data.frame(d = as.Date(format(dates)))

  for (ext in c("sas7bdat", "xpt", "sav", "dta")) {
    path <- local_written(data.frame(d = dates), ext)

    expect_warning(
      df <- read_codes(path),
      class = "ferry_warning_date_fraction"
    )
    expect_equal_data(df, expected)
    expect_equal(format(df$d), format(read_haven(path)$d))
  }
})

test_that("fractions of seconds are rounded to the unit they're read in, like haven", {
  # haven writes these as seconds, or milliseconds in Stata; the nearest
  # double to a decimal fraction can be just below it.
  millis <- c(0.001, 0.29, 1.001, 1.005, 4.35, 1e9 + 0.123, -1.001)
  expected <- data.frame(t = as.POSIXct(millis, tz = "UTC"))

  for (ext in c("sas7bdat", "xpt", "sav", "dta")) {
    path <- local_written(expected, ext)

    expect_equal_data(read_codes(path), expected, tolerance = 1e-15)
    # haven's own conversion of SPSS datetimes is off by up to a microsecond.
    expect_equal_data(read_codes(path), read_haven(path), tolerance = 1e-5)
  }
})

test_that("times of day keep their fraction of a second, like haven", {
  seconds <- c(0.001, 0.29, 1.005, 4.35, 86399.999, 90000.5, 1 / 3)
  expected <- data.frame(t = hms::hms(seconds))

  for (ext in c("sas7bdat", "xpt", "sav")) {
    path <- local_written(expected, ext)

    expect_equal_data(read_codes(path), expected, tolerance = 1e-9)
    expect_equal_data(read_codes(path), read_haven(path), tolerance = 1e-9)
  }
})

test_that("microseconds of SPSS and SAS datetimes are kept, like haven", {
  expected <- data.frame(
    t = as.POSIXct(c(0.123456, -1.5, 2.000007), tz = "UTC")
  )

  for (ext in c("sas7bdat", "xpt", "sav")) {
    path <- local_written(expected, ext)

    # As exactly as SPSS files can: it counts from 1582.
    expect_equal_data(read_codes(path), expected, tolerance = 1e-6)
    expect_equal_data(read_codes(path), read_haven(path), tolerance = 1e-6)
  }
})

test_that("times of any length are read as they are, like haven", {
  # From 104 days they aren't whole nanoseconds in a double, and from 292
  # years they don't fit a 64-bit integer of them.
  expected <- data.frame(t = hms::hms(c(9e6 + 0.5, 1e10 + 0.25, -1e10, 1e14)))

  for (ext in c("sas7bdat", "xpt", "sav")) {
    path <- local_written(expected, ext)

    expect_no_warning(df <- read_codes(path))
    expect_equal_data(df, expected, tolerance = 1e-15)
    expect_equal_data(df, read_haven(path), tolerance = 1e-15)
  }
})

test_that("SPSS durations of any length are read as they are", {
  seconds <- c(0.25, 9e6 + 0.5, 1e14, -1e14)
  path <- local_written(
    data.frame(t = structure(seconds, format.spss = "DTIME20")),
    "sav"
  )
  expected <- data.frame(t = as.difftime(seconds, units = "secs"))

  expect_no_warning(df <- read_codes(path))
  expect_equal_data(df, expected, tolerance = 1e-15)
})

test_that("SAS formats decide what is a date, a datetime or a time, like haven", {
  formats <- c(
    # Datetimes
    "DATETIME20",
    "DTDATE9",
    "DTYYQC6",
    "DATEAMPM22",
    "MDYAMPM25",
    "NLDATM30",
    "NLDATMW30",
    "E8601DT19",
    "B8601DZ20",
    "IS8601DT19",
    # Dates
    "DATE9",
    "DAY2",
    "DDMMYYD10",
    "DOWNAME9",
    "E8601DA10",
    "IS8601DA10",
    "JULIAN7",
    "MONNAME9",
    "MONYY7",
    "NLDATE20",
    "NLDATEW20",
    "PDJULG4",
    "QTRR3",
    "WEEKDATX29",
    "WEEKV5",
    "WORDDATE18",
    "YEAR4",
    "YYMMDDN8",
    "YYQRS6",
    "YYWEEKU5",
    # Times
    "TIME8",
    "TIMEAMPM11",
    "TOD8",
    "HHMM5",
    "HOUR2",
    "MMSS5",
    "NLTIME20",
    "E8601TM8",
    "B8601LZ14",
    # Neither
    "BEST12",
    "COMMA12",
    "F8",
    "DAYSV"
  )
  columns <- lapply(formats, \(format) structure(19000, format.sas = format))
  df <- tibble::new_tibble(rlang::set_names(columns, tolower(formats)))

  for (ext in c("sas7bdat", "xpt")) {
    path <- local_written(df, ext)
    expect_equal_data(read_codes(path), read_haven(path))
  }
})

test_that("user-defined SAS formats named like SAS's leave numbers as they are", {
  df <- tibble::tibble(
    a = structure(19000, format.sas = "DATEFMT"),
    b = structure(19000, format.sas = "TIMESX"),
    c = structure(19000, format.sas = "DTGROUP")
  )
  path <- local_written(df, "sas7bdat")
  expect_equal_data(
    read_codes(path),
    tibble::tibble(a = 19000, b = 19000, c = 19000)
  )
})

test_that("convert_dates = FALSE reads the numbers that are stored, in every format", {
  sas <- data.frame(
    date = structure(c(21000.5, -1), format.sas = "DATE9"),
    datetime = structure(c(1.5e9 + 0.25, 0), format.sas = "DATETIME20"),
    time = structure(c(3600.5, 90000), format.sas = "TIME8"),
    number = c(1.5, 2)
  )
  spss <- data.frame(
    date = structure(c(13e9 + 0.5, -1), format.spss = "DATE11"),
    datetime = structure(c(13e9 + 0.25, 0), format.spss = "DATETIME20"),
    time = structure(c(3600.5, 90000), format.spss = "TIME8"),
    duration = structure(c(1e6 + 0.5, -1), format.spss = "DTIME20"),
    number = c(1.5, 2)
  )
  stata <- data.frame(
    day = structure(c(21000.5, -1), format.stata = "%td"),
    week = structure(c(2601, -601), format.stata = "%tw"),
    month = structure(c(600, -60), format.stata = "%tm"),
    quarter = structure(c(58, -18), format.stata = "%tq"),
    half = structure(c(100, -10), format.stata = "%th"),
    year = structure(c(2010, 1959), format.stata = "%ty"),
    datetime = structure(c(1.5e12 + 0.25, 0), format.stata = "%tc"),
    leap_seconds = structure(c(1.5e12 + 0.25, 0), format.stata = "%tC"),
    number = c(1.5, 2)
  )
  written <- list(sas7bdat = sas, xpt = sas, sav = spss, dta = stata)

  for (ext in names(written)) {
    df <- written[[ext]]
    path <- local_written(df, ext)
    stored <- as.data.frame(lapply(df, as.vector))

    expect_equal_data(read_codes(path, convert_dates = FALSE), stored)
    # By default, all but the last column are times.
    types <- read_data(path, n_max = 0)
    is_number <- vapply(types, is.numeric, logical(1))
    expect_named(which(is_number), "number")
  }
})

test_that("convert_dates = FALSE reads the numbers that .por files store", {
  # haven can't write these files. Its dates are turned back into what SPSS
  # stores: seconds since 1582-10-14.
  path <- test_file("haven", "spss", "sample.por")
  expected <- read_haven(path)
  days <- 141428
  expected$MYDATE <- with_label(
    (as.numeric(expected$MYDATE) + days) * 86400,
    "date"
  )
  expected$DTIME <- with_label(
    as.numeric(expected$DTIME) + days * 86400,
    "datetime"
  )
  expected$MYTIME <- with_label(as.numeric(expected$MYTIME), "time")

  expect_equal_data(read_codes(path, convert_dates = FALSE), expected)
})

test_that("convert_dates = FALSE can be used with missing_codes", {
  df <- data.frame(
    day = structure(
      c(haven::tagged_na("a"), 21000.5),
      format.stata = "%td"
    )
  )
  path <- local_written(df, "dta")

  expect_equal_data(
    read_codes(path, convert_dates = FALSE, missing_codes = TRUE),
    data.frame(day = c(NA, 21000.5), day_missing = c(".a", NA))
  )
})

test_that("convert_dates = FALSE reads Arrow data as numbers, too", {
  skip_if_not_installed("nanoarrow", "0.6.0")
  df <- data.frame(
    date = structure(c(21000.5, -1), format.sas = "DATE9"),
    time = structure(c(3600.5, 90000), format.sas = "TIME8")
  )
  path <- local_written(df, "sas7bdat")

  # The time of more than 24 hours is no time of day in Arrow.
  expect_no_warning(stream <- read_data_arrow(path, convert_dates = FALSE))
  expect_equal_data(
    as.data.frame(stream),
    as.data.frame(lapply(df, as.vector))
  )
})

test_that("col_select sees dates as numbers with convert_dates = FALSE", {
  df <- data.frame(d = structure(21000.5, format.sas = "DATE9"), x = 1)
  path <- local_written(df, "sas7bdat")

  stored <- read_data(
    path,
    col_select = where(is.numeric),
    convert_dates = FALSE
  )
  expect_named(stored, c("d", "x"))
  expect_named(read_data(path, col_select = where(is.numeric)), "x")
})

test_that("dates with a fraction are counted by column, in every format", {
  sas <- data.frame(
    half = structure(c(21000.5, 1, NA, -0.5), format.sas = "DATE9"),
    whole = structure(c(21000, 1, NA, -1), format.sas = "DATE9"),
    datetime = structure(c(1.5, 2, NA, -0.5), format.sas = "DATETIME20"),
    time = structure(c(1.5, 2, NA, -0.5), format.sas = "TIME8"),
    number = c(1.5, 2, NA, -0.5)
  )
  day <- 86400
  spss <- data.frame(
    half = structure(c(150000.5, 1, NA, -0.5) * day, format.spss = "DATE11"),
    whole = structure(c(150000, 1, NA, -1) * day, format.spss = "DATE11"),
    datetime = structure(c(1.5, 2, NA, -0.5), format.spss = "DATETIME20"),
    time = structure(c(1.5, 2, NA, -0.5), format.spss = "TIME8"),
    duration = structure(c(1.5, 2, NA, -0.5), format.spss = "DTIME20"),
    number = c(1.5, 2, NA, -0.5)
  )
  stata <- data.frame(
    half = structure(c(21000.5, 1, NA, -0.5), format.stata = "%td"),
    whole = structure(c(21000, 1, NA, -1), format.stata = "%td"),
    datetime = structure(c(1500, 2000, NA, -500), format.stata = "%tc"),
    number = c(1.5, 2, NA, -0.5)
  )
  written <- list(sas7bdat = sas, xpt = sas, sav = spss, dta = stata)

  for (ext in names(written)) {
    path <- local_written(written[[ext]], ext)

    warning <- expect_warning(
      df <- read_codes(path),
      class = "ferry_warning_date_fraction"
    )
    expect_match(conditionMessage(warning), "2 dates of")
    expect_match(conditionMessage(warning), "In column `half` \\(2 values\\)")
    # haven keeps the fractions.
    expected <- read_haven(path)
    expected$half <- as.Date(floor(as.numeric(expected$half)))
    expect_equal_data(df[c("half", "whole")], expected[c("half", "whole")])
  }
})

test_that("dates with a fraction in .por files are warned about", {
  path <- withr::local_tempfile(fileext = ".por")
  file.copy(test_file("haven", "spss", "sample.por"), path)
  # The first date, in base 30, becomes one with a time of day.
  patch_file(path, "IPJ2+3", charToRaw("IPJ3AK"))
  dates <- as.numeric(read_haven(path)$MYDATE)
  expect_equal(sum(dates != floor(dates), na.rm = TRUE), 1)

  expect_warning(
    df <- read_codes(path),
    class = "ferry_warning_date_fraction"
  )
  expect_equal(df$MYDATE, with_label(as.Date(floor(dates)), "date"))
})

test_that("dates with a fraction are all counted in files of many batches", {
  n <- 300000
  dates <- rep_len(c(21000, 21000.25, 21001), n)
  df <- data.frame(d = structure(dates, format.sas = "DATE9"))
  path <- local_written(df, "sas7bdat")

  for (threads in c(1, 4)) {
    expect_warning(
      read_data(path, threads = threads),
      "100,000 dates",
      class = "ferry_warning_date_fraction"
    )
  }
})

test_that("only dates that are read as dates are warned about", {
  df <- data.frame(
    d = structure(c(21000.5, 21001), format.sas = "DATE9"),
    x = 1:2
  )
  path <- local_written(df, "sas7bdat")

  expect_no_warning(read_data(path, convert_dates = FALSE))
  expect_no_warning(read_data(path, col_select = "x"))
  expect_no_warning(read_data(path, skip = 1))
})
