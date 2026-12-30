# haven's own test files, and the expectations of its tests about them.

test_that("every test file of haven is read like haven reads it", {
  for (file in haven_test_files()) {
    path <- test_file(file)

    expect_equal_data(read_codes(path), read_haven(path))
  }
})

test_that("every test file of haven has the variables haven reads", {
  for (file in haven_test_files()) {
    path <- test_file(file)
    variables <- read_readstat_metadata(path)$variables
    rownames(variables) <- NULL

    expect_equal_data(variables, haven_variables(path))
  }
})

test_that("every test file of haven has the value labels haven reads", {
  for (file in haven_test_files()) {
    path <- test_file(file)
    meta <- read_readstat_metadata(path)

    expect_equal(meta$value_labels, haven_value_labels(path))
    expect_equal(meta$missing_labels, haven_missing_labels(path))
  }
})

test_that("skipping up to and past the last row of haven's test files leaves the rows haven reads", {
  for (file in haven_test_files()) {
    path <- test_file(file)
    df <- read_haven(path)
    n <- nrow(df)

    for (skip in unique(c(0, 1, n - 1, n, n + 1))) {
      expect_equal_data(
        read_codes(path, skip = skip),
        slice_rows(df, seq_len(n) > skip)
      )
    }
  }
})

test_that("limiting the rows of haven's test files up to and past the last reads the rows haven reads", {
  for (file in haven_test_files()) {
    path <- test_file(file)
    df <- read_haven(path)
    n <- nrow(df)

    for (n_max in unique(c(0, 1, n, n + 1))) {
      expect_equal_data(
        read_codes(path, n_max = n_max),
        slice_rows(df, seq_len(n) <= n_max)
      )
    }
  }
})

test_that("each column of haven's test files can be read alone", {
  for (file in haven_test_files()) {
    path <- test_file(file)
    df <- read_haven(path)

    for (name in names(df)) {
      expect_equal_data(
        read_codes(path, col_select = tidyselect::all_of(name)),
        df[name]
      )
    }
  }
})

# SAS ----------------------------------------------------------------------

test_that("SAS variables have their labels", {
  meta <- read_sas_metadata(test_file("haven/sas/hadley.sas7bdat"))

  expect_equal(
    meta$variables[c("gender", "q1"), "label"],
    c(NA, "The instructor was well prepared")
  )
})

test_that("a SAS catalog labels numeric and character columns", {
  data <- test_file("haven/sas/hadley.sas7bdat")
  catalog <- test_file("haven/sas/formats.sas7bcat")
  meta <- read_sas_metadata(data, catalog_file = catalog)

  expect_equal(
    meta$value_labels[c("gender", "workshop")],
    list(gender = c(Female = "f", Male = "m"), workshop = c(R = 1, SAS = 2))
  )
  expect_equal_data(
    read_sas(data, catalog_file = catalog, col_select = "workshop"),
    read_haven(data, catalog_file = catalog, value_labels = TRUE)["workshop"]
  )
})

test_that("a SAS catalog labels all columns that have the same format", {
  with_format <- function(x, format) structure(x, format.sas = format)
  df <- data.frame(
    number1 = with_format(c(1, 2, 3, NA), "WORKSHOP"),
    text1 = with_format(c("f", "m", "x", ""), "$GENDER"),
    number2 = with_format(c(2, 9, 1, 1), "WORKSHOP"),
    text2 = with_format(c("m", "m", "f", "y"), "$GENDER"),
    plain = c(1, 2, 1, 2)
  )
  path <- local_written(df, "sas7bdat")
  catalog <- test_file("haven/sas/formats.sas7bcat")
  expected <- read_haven(path, catalog_file = catalog, value_labels = TRUE)

  expect_equal_data(read_sas(path, catalog_file = catalog), expected)
  expect_equal(expected$number2, c("SAS", "9", "R", "R"))
  expect_equal(expected$text2, c("Male", "Male", "Female", "y"))
})

test_that("a SAS catalog that doesn't record its encoding is read in the data file's", {
  meta <- read_sas_metadata(
    test_file("haven/sas/utf8-catalog.sas7bdat"),
    catalog_file = test_file("haven/sas/utf8-catalog.sas7bcat")
  )

  expect_equal(meta$missing_labels$x, c("\u00c1ple" = ".A", Zebra = ".Z"))
})

test_that("SAS dates and times are the ones haven's tests expect", {
  df <- read_codes(test_file("haven/sas/datetime.sas7bdat"))

  expect_equal_data(
    df[1, 1:5],
    data.frame(
      VAR1 = ISOdatetime(2015, 02, 02, 14, 42, 12, "UTC"),
      VAR2 = as.Date("2015-02-02"),
      VAR3 = as.Date("2015-02-02"),
      VAR4 = as.Date("2015-02-02"),
      VAR5 = hms::hms(52932)
    )
  )
})

test_that("SAS dates after year 4000 are the ones haven's tests expect", {
  dates <- as.Date(c("2022-08-10", "7777-07-07", "9999-09-09"))

  expect_equal_data(
    read_codes(test_file("haven/sas/far-future-dates.xpt")),
    data.frame(
      date = dates,
      datetime = as.POSIXct(paste(dates, "12:00"), tz = "UTC")
    )
  )
})

test_that("SAS special missing values have the codes haven's tests expect", {
  df <- read_codes(
    test_file("haven/sas/tagged-na.sas7bdat"),
    missing_codes = "x"
  )
  meta <- read_sas_metadata(
    test_file("haven/sas/tagged-na.sas7bdat"),
    catalog_file = test_file("haven/sas/tagged-na.sas7bcat")
  )

  expect_equal(df$x_missing, c(rep(NA, 5), ".A", ".H", ".Z"))
  expect_equal(unname(meta$missing_labels$x), c(".A", ".Z"))
})

test_that("SAS files report the encoding their text is read in", {
  latin1 <- test_file("haven/sas/hadley.sas7bdat")
  utf8 <- test_file("haven/sas/utf8-catalog.sas7bdat")
  undeclared <- withr::local_tempfile(fileext = ".sas7bdat")
  file.copy(latin1, undeclared)
  set_sas_encoding(undeclared, 0)

  expect_equal(read_sas_metadata(latin1)$encoding, "WINDOWS-1252")
  expect_equal(read_sas_metadata(utf8)$encoding, "UTF-8")
  expect_equal(read_sas_metadata(undeclared)$encoding, "WINDOWS-1252")
})

# SPSS ---------------------------------------------------------------------

test_that("SPSS labels in another encoding are UTF-8", {
  meta <- read_sav_metadata(test_file("haven/spss/umlauts.sav"))

  expect_equal(meta$variables$label[[1]], "This is an \u00e4-umlaut")
  expect_equal(names(meta$value_labels[[1]])[[1]], "the \u00e4 umlaut")
})

test_that("SPSS dates and times are the ones haven's tests expect", {
  df <- read_codes(test_file("haven/spss/datetime.sav"))

  expect_equal(df$date[[1]], as.Date("2014-09-22"))
  expect_equal(
    df$date.posix[[2]],
    as.POSIXct("2014-09-23 15:59:20", tz = "UTC")
  )
  expect_equal(floor(as.numeric(df$time[[1]])), 43870)
})

test_that("SPSS user-defined missing values are kept only when asked for", {
  path <- test_file("haven/spss/labelled-num-na.sav")

  expect_equal(read_codes(path)[[1]], with_label(c(1, NA), "Only one value"))
  expect_equal(
    read_codes(path, user_na = TRUE)[[1]],
    with_label(c(1, 9), "Only one value")
  )
})

# Stata --------------------------------------------------------------------

test_that("old Stata %d dates are dates", {
  expect_equal_data(
    read_codes(test_file("haven/stata/datetime-d.dta"))["date"],
    data.frame(date = as.Date("2015-11-02"))
  )
})

test_that("Stata special missing values of any numeric type have the codes haven's tests expect", {
  for (type in c("double", "int")) {
    path <- test_file("haven/stata", paste0("tagged-na-", type, ".dta"))

    expect_equal(
      read_codes(path, missing_codes = "x")$x_missing,
      c(rep(NA, 5), ".a", ".h", ".z")
    )
    expect_equal(
      unname(read_dta_metadata(path)$missing_labels$x),
      c(".a", ".z")
    )
  }
})

test_that("Stata files have their file label", {
  expect_equal(
    read_dta_metadata(test_file("haven/stata/notes.dta"))$label,
    "This is a test dataset."
  )
})
