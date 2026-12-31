test_that("variables match haven", {
  for (file in haven_fixtures()) {
    path <- fixture(file)

    expect_equal_data(
      read_metadata(path)$variables,
      haven_variables(path)
    )
  }
})

test_that("variables are named after haven's columns", {
  for (file in haven_fixtures()) {
    path <- fixture(file)

    expect_equal(
      rownames(read_metadata(path)$variables),
      names(haven_reader(path)(path, n_max = 0))
    )
  }
})

test_that("value labels match haven's labels of values", {
  for (file in haven_fixtures()) {
    path <- fixture(file)

    expect_equal(
      read_metadata(path)$value_labels,
      haven_value_labels(path)
    )
  }
})

test_that("missing labels match haven's labels of tagged NAs", {
  for (file in haven_fixtures()) {
    path <- fixture(file)

    expect_equal(
      read_metadata(path)$missing_labels,
      haven_missing_labels(path)
    )
  }
})

test_that("labels of Stata special missing values are keyed by their codes", {
  path <- fixture("stata", "missing_test.dta")

  expect_equal(
    read_metadata(path)$missing_labels,
    list(var1 = c(missing = ".a"))
  )
})

test_that("labels of numbers that are missing only from Stata 8 on match haven's in older files", {
  path <- withr::local_tempfile(fileext = ".dta")
  df <- data.frame(id = 1:2)
  df$x <- haven::labelled(c(1L, 1234567L), c(low = 1L, high = 1234567L))
  haven::write_dta(df, path, version = 8)
  # Formats 113 and 111 differ only in their numbers' missing values. 2^31 - 2
  # is `.y` in 113, a number in 111.
  int32 <- function(x) writeBin(as.integer(x), raw(), endian = "little")
  patch_file(path, int32(1234567), int32(2^31 - 2))
  patch_file(path, as.raw(c(113, 2, 1, 0)), as.raw(c(111, 2, 1, 0)))

  expect_equal(
    read_metadata(path)$value_labels,
    haven_value_labels(path)
  )
  expect_equal(
    haven_value_labels(path),
    list(x = c(low = 1, high = 2^31 - 2))
  )
})

# A Stata file whose variables `first` and `other` have the same set of value
# labels.
local_shared_labels <- function(env = parent.frame()) {
  path <- withr::local_tempfile(fileext = ".dta", .local_envir = env)
  labels <- c(no = 0L, yes = 1L, unknown = 9L)
  df <- data.frame(first = 1:2)
  df$first <- haven::labelled(c(0L, 9L), labels)
  df$other <- haven::labelled(c(1L, 5L), labels)
  haven::write_dta(df, path)
  # haven writes a set for each variable, named like it: give `other` the one of
  # `first`, by the names of the sets, where the names in the file end.
  name <- function(x) c(charToRaw(x), raw(129 - nchar(x)))
  patch_file(
    path,
    c(name("first"), name("other"), charToRaw("</value_label_names>")),
    c(name("first"), name("first"), charToRaw("</value_label_names>"))
  )
  path
}

test_that("variables that share a set of Stata value labels each have haven's labels", {
  path <- local_shared_labels()

  expect_equal(
    read_metadata(path)$value_labels,
    haven_value_labels(path)
  )
  expect_equal_data(
    read_data(path),
    data.frame(first = c("no", "unknown"), other = c("yes", "5"))
  )
})

test_that("changing the labels of a variable leaves those of others that share them", {
  labels <- read_metadata(local_shared_labels())$value_labels
  labels$first[["unknown"]] <- 99
  names(labels$first)[[1]] <- "never"

  expect_equal(labels$first, c(never = 0, yes = 1, unknown = 99))
  expect_equal(labels$other, c(no = 0, yes = 1, unknown = 9))
})

test_that("a Stata value labelled twice has both labels, like in haven", {
  path <- withr::local_tempfile(fileext = ".dta")
  df <- data.frame(id = 1:2)
  df$x <- haven::labelled(c(1L, 1L), c(one = 1L, two = 1234567L))
  haven::write_dta(df, path)
  int32 <- function(x) writeBin(as.integer(x), raw(), endian = "little")
  patch_file(path, int32(1234567), int32(1))

  expect_equal(
    read_metadata(path)$value_labels,
    list(x = c(one = 1, two = 1))
  )
  expect_equal(
    read_metadata(path)$value_labels,
    haven_value_labels(path)
  )
})

test_that("dataset labels match haven", {
  for (file in haven_fixtures()) {
    path <- fixture(file)
    df <- haven_reader(path)(path, n_max = 0)

    expect_equal(
      read_metadata(path)$label,
      attr(df, "label", exact = TRUE) %||% NA_character_
    )
  }
})

test_that("n_rows is the number of rows haven reads", {
  for (file in haven_fixtures(c("dta", "sas7bdat", "sav", "zsav"))) {
    path <- fixture(file)

    expect_equal(
      read_metadata(path)$n_rows,
      nrow(haven_reader(path)(path))
    )
  }
})

test_that("n_rows is NA for SAS transport v5 and SPSS portable files, which don't record it", {
  for (file in c("sas/xpt/sample.xpt", "spss/sample.por")) {
    expect_identical(
      read_metadata(fixture(file))$n_rows,
      NA_real_
    )
  }
})

test_that("n_rows is the number of rows a SAS transport v8 file records", {
  path <- withr::local_tempfile(fileext = ".xpt")
  haven::write_xpt(data.frame(x = 1:12), path, version = 8, name = "rows")

  expect_identical(read_metadata(path)$n_rows, 12)
})

test_that("SPSS user-defined missing values match haven's na_values and na_range", {
  for (file in haven_fixtures(c("sav", "zsav", "por"))) {
    path <- fixture(file)

    expect_equal(
      read_metadata(path)[c("na_values", "na_range")],
      list(
        na_values = haven_attribute(path, "na_values", user_na = TRUE),
        na_range = haven_attribute(path, "na_range", user_na = TRUE)
      )
    )
  }
})

test_that("open-ended SPSS missing ranges (LO THRU x, x THRU HI) match haven's", {
  path <- withr::local_tempfile(fileext = ".sav")
  haven::write_sav(
    data.frame(
      lo = haven::labelled_spss(c(1, 2), na_range = c(-Inf, 0)),
      hi = haven::labelled_spss(c(1, 2), na_range = c(9, Inf))
    ),
    path
  )

  expect_equal(
    read_metadata(path)$na_range,
    haven_attribute(path, "na_range", user_na = TRUE)
  )
})

test_that("an SPSS file's encoding is the one its header records", {
  path <- fixture("spss", "sample.sav")

  # haven doesn't report the encoding.
  expect_identical(
    read_metadata(path)$encoding,
    "windows-1252"
  )
})

test_that("a SAS file with no variables has empty metadata (haven errors)", {
  path <- fixture("sas", "data_pandas", "zero_variables.sas7bdat")
  sample <- read_metadata(fixture("spss", "sample.sav"))

  # The file records one row, which has no values.
  expect_equal(
    read_metadata(path),
    structure(
      list(
        format = "sas",
        n_rows = 1,
        label = NA_character_,
        encoding = "ISO-8859-1",
        variables = sample$variables[0, ],
        value_labels = named_list(),
        missing_labels = named_list(),
        na_values = named_list(),
        na_range = named_list()
      ),
      class = "ferry_metadata"
    )
  )
})

test_that("a SAS catalog gives the value labels haven gives", {
  path <- fixture("sas", "haven", "hadley.sas7bdat")
  catalog <- fixture("sas", "haven", "formats.sas7bcat")

  expect_equal(
    read_metadata(path, catalog_file = catalog)$value_labels,
    haven_value_labels(path, catalog_file = catalog)
  )
})

test_that("a SAS catalog gives the missing labels haven gives", {
  path <- fixture("sas", "haven", "tagged-na.sas7bdat")
  catalog <- fixture("sas", "haven", "tagged-na.sas7bcat")

  expect_equal(
    read_metadata(path, catalog_file = catalog)$missing_labels,
    haven_missing_labels(path, catalog_file = catalog)
  )
})

test_that("labels of SAS special missing values are keyed by their upper-case codes", {
  path <- fixture("sas", "haven", "tagged-na.sas7bdat")
  catalog <- fixture("sas", "haven", "tagged-na.sas7bcat")

  expect_equal(
    read_metadata(path, catalog_file = catalog)$missing_labels,
    list(x = c(Apple = ".A", Zebra = ".Z"))
  )
})

test_that("encoding decodes the variables of a Stata 13 file like haven", {
  path <- withr::local_tempfile(fileext = ".dta")
  write_gbk_dta(path)

  expect_equal_data(
    read_metadata(path, encoding = "GBK")$variables,
    haven_variables(path, encoding = "GBK")
  )
})

test_that("encoding decodes the value labels of a Stata 13 file like haven", {
  path <- withr::local_tempfile(fileext = ".dta")
  write_gbk_dta(path)

  expect_equal(
    read_metadata(path, encoding = "GBK")$value_labels,
    haven_value_labels(path, encoding = "GBK")
  )
})

test_that("a Stata 13 file's encoding is reported as the one given", {
  path <- withr::local_tempfile(fileext = ".dta")
  write_gbk_dta(path)

  expect_identical(
    read_metadata(path, encoding = "gbk")$encoding,
    "GBK"
  )
})

test_that("a Stata 13 file's encoding is Windows-1252 by default", {
  path <- withr::local_tempfile(fileext = ".dta")
  write_gbk_dta(path)

  expect_identical(
    read_metadata(path)$encoding,
    "windows-1252"
  )
})

test_that("format-specific metadata readers read like read_metadata()", {
  files <- c(
    read_dta_metadata = "stata/sample.dta",
    read_stata_metadata = "stata/sample.dta",
    read_sas_metadata = "sas/haven/hadley.sas7bdat",
    read_xpt_metadata = "sas/xpt/sample.xpt",
    read_sav_metadata = "spss/sample.sav",
    read_por_metadata = "spss/sample.por"
  )
  for (reader in names(files)) {
    path <- fixture(files[[reader]])

    expect_equal(
      get(reader)(path),
      read_metadata(path)
    )
  }
})

test_that("format-specific metadata readers ignore the extension", {
  path <- withr::local_tempfile(fileext = ".bin")
  file.copy(fixture("stata", "sample.dta"), path)

  expect_equal(
    read_dta_metadata(path),
    read_metadata(fixture("stata", "sample.dta"))
  )
})

test_that("read_spss_metadata() reads .sav, .zsav and .por files", {
  for (file in c("sample.sav", "sample.zsav", "sample.por")) {
    path <- fixture("spss", file)

    expect_equal(
      read_spss_metadata(path),
      read_metadata(path)
    )
  }
})

test_that("read_sas_metadata() passes on catalog_file", {
  path <- fixture("sas", "haven", "hadley.sas7bdat")
  catalog <- fixture("sas", "haven", "formats.sas7bcat")

  expect_equal(
    read_sas_metadata(path, catalog_file = catalog),
    read_metadata(path, catalog_file = catalog)
  )
})

test_that("read_dta_metadata() passes on encoding", {
  path <- withr::local_tempfile(fileext = ".dta")
  write_gbk_dta(path)

  expect_equal(
    read_dta_metadata(path, encoding = "GBK"),
    read_metadata(path, encoding = "GBK")
  )
})

test_that("metadata has the same shape for every format", {
  expect_snapshot(
    {
      read_metadata(fixture("spss", "sample.sav")) |>
        unclass() |>
        str()
      read_metadata(fixture("stata", "missing_test.dta")) |>
        unclass() |>
        str()
      read_metadata(fixture("stata", "sample.dta")) |>
        unclass() |>
        str()
      read_metadata(fixture("sas", "xpt", "sample.xpt")) |>
        unclass() |>
        str()
    }
  )
})

test_that("SPSS display settings are read with and without widths, like haven", {
  settings <- function(variables) variables[c("measure", "alignment")]
  # The third is recorded as two variables.
  df <- data.frame(a = 1, b = "x", c = strrep("y", 300), d = "0123456789")
  path <- local_written(df, "sav")

  # Of each, how it is measured, its width and how it is aligned.
  set_sav_display(path, c(1, 5, 0, 2, 6, 1, 3, 7, 2, 3, 7, 2, 0, 9, 0))
  variables <- read_metadata(path)$variables
  expect_equal(
    settings(variables),
    settings(haven_variables(path)),
    ignore_attr = "row.names"
  )
  expect_equal(variables$measure, c("nominal", "ordinal", "scale", NA))
  expect_equal(variables$alignment, c("left", "right", "center", "left"))
  expect_equal(variables$display_width, c(5L, 6L, 7L, 9L))

  # Files of older versions don't have the widths.
  set_sav_display(path, c(3, 1, 2, 0, 1, 2, 1, 2, 2, 1))
  variables <- read_metadata(path)$variables
  expect_equal(
    settings(variables),
    settings(haven_variables(path)),
    ignore_attr = "row.names"
  )
  expect_equal(variables$measure, c("scale", "ordinal", "nominal", "ordinal"))
  expect_equal(variables$alignment, c("right", "left", "center", "right"))
  expect_equal(variables$display_width, rep(NA_integer_, 4))
})

test_that("metadata prints the label of the file", {
  withr::local_dir(withr::local_tempdir())
  haven::write_dta(data.frame(x = 1:2), "data.dta", label = "Survey of 2026")

  expect_snapshot(read_metadata("data.dta"))
})

test_that("metadata prints its file, counts and first variables", {
  meta <- read_metadata(fixture("spss", "sample.sav"))

  expect_snapshot({
    meta
    print(meta, n = 3)
    read_metadata(fixture("sas", "xpt", "sample.xpt"))
  })
})
