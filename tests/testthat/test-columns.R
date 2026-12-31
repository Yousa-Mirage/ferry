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
      expect_equal_data(read_codes(path, threads = threads), expected)
    }
  }
})

test_that("labelled columns of wide files are read as their labels in all batches", {
  # Rows are wide enough for batches of 1000.
  n <- 2500L
  long <- "a label of more than twelve bytes, \u5e74\u9f84"
  labels <- c(no = 0, yes = 1, long = 2)
  names(labels)[[3L]] <- long
  # Values with a label, also the last ones only, without one, and missing.
  few <- rep_len(c(0, 1, 1, 2, 7, 0.5, NA), n)
  late <- rep(c(7, 1), c(n - 10L, 10L))
  many <- seq_len(n) + 0.25
  few_text <- rep_len(c("no", "yes", "yes", long, "7", "0.5", NA), n)
  late_text <- rep(c("7", "yes"), c(n - 10L, 10L))
  other <- c("another set" = 7)

  n_sets <- 400L
  columns <- list(
    haven::labelled(few, labels),
    haven::labelled(late, labels),
    haven::labelled(late, other),
    haven::labelled(many, labels),
    few
  )
  texts <- list(
    few_text,
    late_text,
    rep(c("another set", "1"), c(n - 10L, 10L)),
    as.character(many),
    few
  )
  as_wide <- function(x) {
    x <- rep(x, n_sets)
    names(x) <- paste0("v", seq_along(x))
    tibble::new_tibble(x, nrow = n)
  }

  for (ext in c("dta", "sav")) {
    path <- local_written(as_wide(columns), ext)
    for (threads in c(1, 4)) {
      expect_equal_data(read_data(path, threads = threads), as_wide(texts))
    }
  }
})

test_that("some columns of compressed SPSS files are read as in the data", {
  n <- 1200L
  kinds <- list(
    small = rep_len(c(0:20, NA), n) + 0,
    stored = seq_len(n) / 8,
    text = rep_len(c("a", NA, "a text of more than twelve bytes"), n),
    long = rep_len(c(strrep("long", 120), "b"), n)
  )
  columns <- rep(kinds, 30)
  names(columns) <- paste0("v", seq_along(columns))
  df <- tibble::new_tibble(columns, nrow = n)

  for (compress in c("byte", "zsav")) {
    path <- withr::local_tempfile(fileext = ".sav")
    haven::write_sav(df, path, compress = compress)
    for (i in list(
      1L,
      120L,
      57L,
      c(119L, 3L, 4L, 60L),
      seq(2L, 120L, by = 3L)
    )) {
      for (threads in c(1, 4)) {
        read <- function(...) {
          read_codes(path, col_select = names(df)[i], threads = threads, ...)
        }
        expect_equal_data(read(), df[i])
        expect_equal_data(
          read(skip = 700, n_max = 450),
          slice_rows(df[i], 701:1150)
        )
      }
    }
  }
})

test_that("a slice of many batches has the rows asked for", {
  df <- data.frame(x = seq_len(250000L) + 0, y = as.character(1:250000))
  rows <- 90001:210000

  for (ext in c("dta", "sas7bdat", "sav", "xpt")) {
    path <- local_written(df, ext)
    expected <- data.frame(x = df$x[rows], y = df$y[rows])
    expect_equal_data(read_codes(path, skip = 90000, n_max = 120000), expected)
  }
})

test_that("a file compressed beyond what its size suggests is read", {
  n <- 200000L
  df <- data.frame(x = rep(1, n), y = rep(strrep("same", 50), n))
  path <- withr::local_tempfile(fileext = ".zsav")
  haven::write_sav(df, path, compress = "zsav")
  expect_lt(file.size(path) * 64, n * 208)

  expect_equal_data(read_codes(path), df)
  expect_equal_data(
    read_codes(path, skip = 10, n_max = 5),
    slice_rows(df, 11:15)
  )
})

test_that("compressed SPSS files that are read ahead are read as in the data", {
  # Of these, 32 MB of rows are read before threads start to read ahead, and a
  # .sav is read in blocks of 8 MB. Most of a text is blanks, which are short.
  n <- 40000L
  df <- data.frame(
    number = seq_len(n) / 8,
    text = rep_len(c("a", NA, "a text of more than twelve bytes"), n),
    small = rep_len(c(0:20, NA), n) + 0
  )
  df$text[[n]] <- strrep("long", 1000)

  for (compress in c("byte", "zsav")) {
    path <- withr::local_tempfile(fileext = ".sav")
    haven::write_sav(df, path, compress = compress)
    if (compress == "byte") {
      expect_gt(file.size(path), 2 * 2^23)
    }
    for (threads in c(1, 4)) {
      expect_equal_data(read_codes(path, threads = threads), df)
      expect_equal_data(
        read_codes(path, col_select = "small", threads = threads),
        df["small"]
      )
    }
  }
})

test_that("a compressed SPSS file that is cut off where it is read ahead is an error", {
  n <- 40000L
  df <- data.frame(x = seq_len(n) / 8, text = "a")
  df$text[[1L]] <- strrep("long", 1000)
  path <- local_written(df, "sav")
  bytes <- readBin(path, "raw", file.size(path))
  # In the second and in the last block of 8 MB, and where one ends.
  for (size in c(9e6, 2 * 2^23, length(bytes) - 10)) {
    writeBin(head(bytes, size), path)
    for (threads in c(1, 4)) {
      expect_truncated(read_sav(path, threads = threads))
    }
  }
})

test_that("a read that fails while batches are converted is an R error", {
  withr::local_dir(withr::local_tempdir())
  n <- 250000L
  df <- data.frame(x = seq_len(n) / 8, y = as.character(seq_len(n)))
  haven::write_sav(df, "whole.sav")
  bytes <- readBin("whole.sav", "raw", file.size("whole.sav"))
  writeBin(head(bytes, -1e5), "cut.sav")

  expect_error(haven::read_sav("cut.sav"))
  # With 2 threads, the first two of its three batches are converted when the
  # third fails.
  expect_snapshot(read_sav("cut.sav", threads = 2), error = TRUE)
  expect_equal_data(read_codes("whole.sav", threads = 2), df)
})

test_that("a file without rows has empty vectors of the types of its columns", {
  df <- data.frame(
    x = 1L,
    y = "a",
    date = as.Date("2020-01-01"),
    datetime = as.POSIXct("2020-01-01", tz = "UTC")
  )[0, ]
  path <- local_written(df, "dta")

  expect_equal_data(read_codes(path), df)
})

test_that("data larger than R's memory at its start is read", {
  skip_on_cran()
  n <- 1.5e6
  df <- data.frame(
    a = seq_len(n) / 8,
    b = rep_len(c(0:9, NA), n) + 0,
    c = rep_len(c("yes", "no", NA), n)
  )
  df[paste0("d", 1:4)] <- df$b
  path <- local_written(df, "dta")

  expect_equal_data(read_data(path), df)
})
