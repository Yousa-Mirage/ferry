# Numbers of which only missing values have labels stay numbers: these values are
# read as `NA`, so that no label would show.

# Four incomes, of which -99 has a label.
incomes <- c(52000, 61000.5, -99, NA)

local_spss_incomes <- function(
  labels = c(refused = -99),
  ...,
  env = parent.frame()
) {
  income <- haven::labelled_spss(incomes, labels, ..., label = "Income")
  local_written(tibble::tibble(income = income), "sav", env = env)
}

income_data <- function(income) {
  data.frame(income = with_label(income, "Income"))
}

# haven's sample.por, in which 1, -2 and -3 have labels in the variable MYORD,
# whose values are 1, 2, 3, 1 and 1, with `record` after its formats.
local_portable <- function(record, env = parent.frame()) {
  replace <- function(text, from, to) {
    stopifnot(grepl(from, text, fixed = TRUE))
    sub(from, to, text, fixed = TRUE)
  }
  lines <- readLines(
    test_file("haven", "spss", "sample.por"),
    encoding = "bytes",
    warn = FALSE
  )
  # The first five have the table of characters, whose end begins the sixth.
  text <- paste(sub("\r$", "", lines[-(1:5)]), collapse = "") |>
    replace("1/3/low2/6/medium3/4/high", "1/3/low-2/6/medium-3/4/high") |>
    replace("5/MYORD5/8/2/5/8/2/", paste0("5/MYORD5/8/2/5/8/2/", record))
  starts <- seq(1, nchar(text), by = 80)
  path <- withr::local_tempfile(fileext = ".por", .local_envir = env)
  writeLines(
    c(sub("\r$", "", lines[1:5]), substring(text, starts, starts + 79)),
    path,
    useBytes = TRUE
  )
  path
}

test_that("SPSS numbers stay numbers if only defined missing values have labels", {
  numbers <- income_data(c(52000, 61000.5, NA, NA))

  expect_equal_data(
    read_data(local_spss_incomes(na_values = -99)),
    numbers
  )
  expect_equal_data(
    read_data(local_spss_incomes(na_range = c(-Inf, -90))),
    numbers
  )
  # A range and a value, each with a label.
  expect_equal_data(
    read_data(local_spss_incomes(
      c(refused = -99, unknown = -95, other = 999),
      na_range = c(-99, -95),
      na_values = 999
    )),
    numbers
  )
})

test_that("SPSS numbers become text if a value that isn't missing has a label", {
  text <- income_data(c("52000", "61000.5", NA, NA))

  # It needn't be in the data.
  expect_equal_data(
    read_data(local_spss_incomes(c(none = 0, refused = -99), na_values = -99)),
    text
  )
  expect_equal_data(
    read_data(local_spss_incomes(
      c(refused = -99, none = -94.5),
      na_range = c(-99, -95)
    )),
    text
  )
  expect_equal_data(
    read_data(local_spss_incomes()),
    income_data(c("52000", "61000.5", "refused", NA))
  )
})

test_that("labels of SPSS missing values are used with user_na = TRUE", {
  expect_equal_data(
    read_data(local_spss_incomes(na_values = -99), user_na = TRUE),
    income_data(c("52000", "61000.5", "refused", NA))
  )
})

test_that("SPSS dates stay dates if only missing values have labels", {
  # Seconds since 1582-10-14.
  seconds <- as.numeric(as.Date("2026-12-31") - as.Date("1582-10-14")) * 86400
  day <- haven::labelled_spss(
    c(seconds, 0),
    c(unknown = 0),
    na_values = 0,
    label = "Day"
  )
  attr(day, "format.spss") <- "DATE11"
  path <- local_written(tibble::tibble(day = day), "sav")

  expect_equal_data(
    read_data(path),
    data.frame(day = with_label(as.Date(c("2026-12-31", NA)), "Day"))
  )
})

test_that("SPSS variables that share labels but not missing values each have their type", {
  labels <- c(refused = -99)
  df <- tibble::tibble(
    missing = haven::labelled_spss(c(1, -99), labels, na_values = -99),
    value = haven::labelled(c(1, -99), labels)
  )

  expect_equal_data(
    read_data(local_written(df, "sav")),
    data.frame(missing = c(1, NA), value = c("1", "refused"))
  )
})

test_that("portable numbers stay numbers if only defined missing values have labels", {
  # From -9 to 1.
  path <- local_portable("B-9/1/")

  expect_equal(
    read_data(path)$MYORD,
    with_label(c(NA, 2, 3, NA, NA), "ordinal")
  )
  expect_equal(
    read_data(path, user_na = TRUE)$MYORD,
    with_label(c("low", "2", "3", "low", "low"), "ordinal")
  )
  # Only 1.
  expect_equal(
    read_data(local_portable("81/"))$MYORD,
    with_label(c(NA, "2", "3", NA, NA), "ordinal")
  )
})

test_that("Stata numbers stay numbers if only special missing values have labels", {
  a <- haven::tagged_na("a")
  dates <- as.Date("2026-12-31") - as.Date("1960-01-01")
  day <- haven::labelled(c(as.numeric(dates), a), c(refused = a))
  attr(day, "format.stata") <- "%td"
  df <- tibble::tibble(
    income = haven::labelled(c(61000.5, a), c(refused = a)),
    day = day,
    mixed = haven::labelled(c(1, a), c(yes = 1, refused = a))
  )

  for (version in c(8, 15)) {
    expect_equal_data(
      read_data(local_written(df, "dta", version = version)),
      data.frame(
        income = c(61000.5, NA),
        day = as.Date(c("2026-12-31", NA)),
        mixed = c("yes", NA)
      )
    )
  }
})

test_that("SAS numbers stay numbers if only special missing values have labels", {
  path <- test_file("haven", "sas", "tagged-na.sas7bdat")
  catalog <- test_file("haven", "sas", "tagged-na.sas7bcat")

  expect_equal_data(
    read_data(path, catalog_file = catalog),
    data.frame(x = c(1:5, NA, NA, NA) + 0)
  )
  expect_equal_data(
    read_data(path, catalog_file = local_catalog_with_a_labelled_5()),
    data.frame(x = c("1", "2", "3", "4", "Zebra", NA, NA, NA))
  )
})

test_that("missing_codes = TRUE adds the codes next to numbers with labels of missing values", {
  expect_equal_data(
    read_data(local_spss_incomes(na_values = -99), missing_codes = TRUE),
    data.frame(
      income = with_label(c(52000, 61000.5, NA, NA), "Income"),
      income_missing = c(NA, NA, "-99", NA)
    )
  )
})

test_that("which rows and columns are read doesn't change the type of a column", {
  a <- haven::tagged_na("a")
  df <- tibble::tibble(
    id = c(1, 2, 3),
    missing = haven::labelled(c(1, a, 3), c(refused = a)),
    value = haven::labelled(c(1, 2, 3), c(one = 1, refused = a))
  )
  path <- local_written(df, "dta")
  expected <- data.frame(
    id = 1:3 + 0,
    missing = c(1, NA, 3),
    value = c("one", "2", "3")
  )

  # Rows without the labelled value, or without any.
  expect_equal_data(read_data(path, skip = 2), slice_rows(expected, 3))
  expect_equal_data(read_data(path, n_max = 0), slice_rows(expected, 0))
  expect_equal_data(
    read_data(path, col_select = where(is.numeric)),
    expected[c("id", "missing")]
  )
})

test_that("labels of missing values are in the metadata", {
  path <- local_spss_incomes(na_values = -99)

  expect_equal(
    read_metadata(path)$value_labels,
    list(income = c(refused = -99))
  )
})

test_that("Arrow data has the same numbers as tibbles", {
  skip_if_not_installed("nanoarrow", "0.6.0")
  stream <- read_data_arrow(local_spss_incomes(na_values = -99))

  expect_equal(
    as.data.frame(nanoarrow::convert_array_stream(stream)),
    data.frame(income = c(52000, 61000.5, NA, NA))
  )
})
