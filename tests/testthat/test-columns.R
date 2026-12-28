# How the R vectors of the columns are filled.

test_that("data of many batches is read the same by any number of threads", {
  # Batches have 100,000 rows at most.
  n <- 250000L
  df <- data.frame(
    whole = rep_len(c(1:1000, NA), n),
    fraction = seq_len(n) / 8,
    few = rep_len(c("a", NA, "a text of more than twelve bytes"), n),
    many = as.character(seq_len(n) %% 99991L),
    date = as.Date("2020-01-01") + seq_len(n) %% 1000L
  )

  for (ext in c("dta", "sas7bdat", "sav", "xpt")) {
    path <- local_written(df, ext)
    # Only Stata has integers.
    expected <- df
    if (ext != "dta") {
      expected$whole <- as.numeric(df$whole)
    }

    for (threads in c(1, 2, 8)) {
      expect_equal(read_ours(path, threads = threads), expected)
    }
  }
})

test_that("a slice of many batches has the rows asked for", {
  df <- data.frame(x = seq_len(250000L) + 0, y = as.character(1:250000))
  rows <- 90001:210000

  for (ext in c("dta", "sas7bdat", "sav", "xpt")) {
    path <- local_written(df, ext)
    expected <- data.frame(x = df$x[rows], y = df$y[rows])
    expect_equal(read_ours(path, skip = 90000, n_max = 120000), expected)
  }
})

test_that("a file compressed beyond what its size suggests is read", {
  n <- 200000L
  df <- data.frame(x = rep(1, n), y = rep(strrep("same", 50), n))
  path <- withr::local_tempfile(fileext = ".zsav")
  haven::write_sav(df, path, compress = "zsav")
  expect_lt(file.size(path) * 64, n * 208)

  expect_equal(read_ours(path), df)
  expect_equal(read_ours(path, skip = 10, n_max = 5), slice_rows(df, 11:15))
})

test_that("a file without rows has empty vectors of the types of its columns", {
  df <- data.frame(
    x = 1L,
    y = "a",
    date = as.Date("2020-01-01"),
    datetime = as.POSIXct("2020-01-01", tz = "UTC")
  )[0, ]
  path <- local_written(df, "dta")

  expect_equal(read_ours(path), df)
})
