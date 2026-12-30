test_that("files are read into a tibble", {
  path <- fixture("spss", "sample.sav")

  expect_identical(
    read_sav(path),
    tibble::as_tibble(read_haven(path, value_labels = TRUE))
  )
})

test_that("col_select reads the columns in the requested order", {
  path <- fixture("stata", "sample.dta")
  theirs <- read_haven(path)
  # Use reversed order to test that col_select reads in the requested order.
  cols <- rev(names(theirs)[1:3])

  expect_equal_data(
    read_codes(path, col_select = tidyselect::all_of(cols)),
    theirs[cols]
  )
})

test_that("skip and n_max read a slice of rows", {
  path <- fixture("stata", "sample.dta")

  expect_equal_data(
    read_codes(path, skip = 5, n_max = 10),
    read_haven(path) |> slice_rows(6:15)
  )
})

test_that("n_max = Inf reads all rows, like haven", {
  df <- data.frame(x = c(1, 2, 3))

  expect_equal_data(read_codes(local_written(df, "dta"), n_max = Inf), df)
})

test_that("n_max = 0 reads no rows but every column with its type", {
  path <- fixture("stata", "sample.dta")

  expect_equal_data(
    read_codes(path, n_max = 0),
    read_haven(path) |> slice_rows(0)
  )
})

test_that("format-specific readers read like haven's", {
  files <- c(
    read_dta = "stata/sample.dta",
    read_stata = "stata/sample.dta",
    read_sas = "sas/haven/hadley.sas7bdat",
    read_xpt = "sas/xpt/sample.xpt",
    read_sav = "spss/sample.sav",
    read_por = "spss/sample.por"
  )
  for (reader in names(files)) {
    path <- fixture(files[[reader]])

    expect_equal_data(
      get(reader)(path, value_labels = FALSE),
      read_haven(path)
    )
  }
})

test_that("format-specific readers ignore the extension", {
  path <- withr::local_tempfile(fileext = ".bin")
  file.copy(fixture("stata", "sample.dta"), path)

  expect_equal_data(
    read_dta(path, value_labels = FALSE),
    read_haven(fixture("stata", "sample.dta"))
  )
})

test_that("read_spss() reads .sav, .zsav and .por files", {
  for (file in c("sample.sav", "sample.zsav", "sample.por")) {
    path <- fixture("spss", file)

    expect_equal_data(
      read_spss(path, value_labels = FALSE),
      read_haven(path)
    )
  }
})

test_that("threads = 1 reads like haven", {
  path <- fixture("spss", "sample_large.sav")

  expect_equal_data(
    read_codes(path, threads = 1),
    read_haven(path)
  )
})

test_that("more threads than the computer has are no problem", {
  df <- data.frame(x = seq_len(5000) + 0, y = rep(c("a", "b"), 2500))
  # Compressed, as haven writes by default, so that its rows are uncompressed
  # in groups of a batch per thread.
  path <- local_written(df, "sav")

  expect_equal_data(read_codes(path, threads = 1e15), df)
})
