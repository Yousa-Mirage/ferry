test_that("every fixture is read like haven reads it", {
  for (file in setdiff(haven_fixtures(), differs_from_haven)) {
    path <- fixture(file)

    expect_equal_data(
      without_data_warnings(read_codes(path)),
      read_haven(path)
    )
  }
})

test_that("empty_as_na = FALSE keeps empty strings like haven", {
  files <- c(
    "sas/data_pandas/test1.sas7bdat",
    "spss/sample_missing.sav",
    "stata/stata12_118.dta"
  )

  for (file in files) {
    path <- fixture(file)

    expect_equal_data(
      read_codes(path, empty_as_na = FALSE),
      read_haven(path, empty_as_na = FALSE)
    )
  }
})

test_that("every fixture is read with its value labels like haven::as_factor() gives them", {
  for (file in setdiff(haven_fixtures(), differs_from_haven)) {
    path <- fixture(file)

    expect_equal_data(
      without_data_warnings(read_data(path)),
      read_haven(path, value_labels = TRUE)
    )
  }
})

test_that("columns and rows of every fixture are read with their value labels like haven", {
  for (file in setdiff(haven_fixtures(), differs_from_haven)) {
    path <- fixture(file)
    theirs <- read_haven(path, value_labels = TRUE)
    # Not those of names that the file has twice, which can't be selected.
    names <- setdiff(names(theirs), names(theirs)[duplicated(names(theirs))])
    rows <- intersect(2:51, seq_len(nrow(theirs)))

    expect_equal_data(
      without_data_warnings(read_data(
        path,
        col_select = rev(names),
        skip = 1,
        n_max = 50,
        threads = 2
      )),
      slice_rows(theirs[rev(names)], rows)
    )
  }
})

test_that("datetimes keep their clock time in any session time zone, like haven", {
  path <- fixture("spss", "datetime.sav")
  withr::local_timezone("Asia/Shanghai")

  expect_equal_data(
    read_codes(path),
    read_haven(path)
  )
})

test_that("user_na = TRUE keeps SPSS user-defined missing values like haven", {
  for (file in haven_fixtures(c("sav", "zsav", "por"))) {
    path <- fixture(file)

    expect_equal_data(
      without_data_warnings(read_codes(path, user_na = TRUE)),
      read_haven(path, user_na = TRUE)
    )
  }
})

test_that("user_na = TRUE with value labels returns kept missing values' labels like haven", {
  for (file in haven_fixtures(c("sav", "zsav", "por"))) {
    path <- fixture(file)

    expect_equal_data(
      without_data_warnings(read_data(path, user_na = TRUE)),
      read_haven(path, value_labels = TRUE, user_na = TRUE)
    )
  }
})

test_that("user-defined missing values are null by default, unlike with user_na = TRUE", {
  path <- fixture("spss", "sample_missing.sav")

  expect_equal_data(
    read_codes(path),
    read_haven(path)
  )
  expect_not_equal_data(
    read_codes(path),
    read_codes(path, user_na = TRUE)
  )
})
