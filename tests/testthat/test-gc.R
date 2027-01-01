# R objects made in Rust have to be protected from R's garbage collector until
# R has them. Call `f` with it run at every 8th allocation, starting at the
# first, second, ...: at each allocation once, with some in between, as an
# object that isn't protected is only noticed once another takes its place.
with_gc_torture <- function(f, every = 8L) {
  lapply(seq_len(every), function(first) {
    gctorture2(every, wait = first)
    on.exit(gctorture2(0L))
    f()
  })
}

test_that("data is protected from the garbage collector", {
  # An attribute of a column that is lost gives way to one of the next.
  df <- data.frame(
    time = hms::hms(1:3),
    datetime = as.POSIXct("2020-01-01", tz = "UTC") + 0:2,
    date = as.Date("2020-01-01") + 0:2,
    text = c("a", NA, "b"),
    number = c(1.5, NA, 3)
  )
  path <- local_written(df, "sav")
  warnings <- ReadWarnings$new()
  options <- list(
    columns = NULL,
    skip = 0,
    n_max = NULL,
    threads = 1,
    value_labels = TRUE,
    empty_as_na = TRUE,
    user_na = FALSE,
    convert_dates = TRUE,
    catalog_file = NULL,
    encoding = NULL,
    missing_codes = NULL
  )
  read <- function() readstat_columns(path, "spss", options, warnings)
  expected <- read()

  expect_equal_data(unique(with_gc_torture(read)), list(expected))
})

test_that("metadata is protected from the garbage collector", {
  labelled <- function(x, ...) {
    haven::labelled_spss(x, labels = c(low = x[[1]], high = x[[2]]), ...)
  }
  df <- data.frame(id = 1:2)
  df$number <- labelled(c(1, 2), na_values = 9)
  df$text <- labelled(c("a", "b"), na_values = "z")
  df$range <- labelled(c(1, 2), na_range = c(8, 9))
  path <- local_written(df, "sav")
  read <- function() readstat_metadata(path, "spss", ReadWarnings$new())
  expected <- read()

  expect_equal(unique(with_gc_torture(read)), list(expected))
})

test_that("why a read failed is protected from the garbage collector", {
  path <- withr::local_tempfile(fileext = ".dta")
  haven::write_dta(data.frame(x = 1), path, version = 15)
  patch_file(path, "<release>119", charToRaw("<release>121"))
  read <- function() readstat_metadata(path, "stata", ReadWarnings$new())
  expected <- list(
    failure = list(
      id = "unsupported_version",
      details = c(version = "121"),
      in_catalog = FALSE,
      text = "unsupported version: 121"
    )
  )

  expect_equal(unique(with_gc_torture(read)), list(expected))
})

test_that("data of many batches is protected while other threads convert more", {
  n <- 8000L
  few <- c("a", NA, "a text of more than twelve bytes")
  numbers <- data.frame(
    whole = rep_len(c(1:1000, NA), n),
    fraction = with_label(rep_len(c(0.5, NA, 2:9), n), "a fraction"),
    date = as.Date("2020-01-01") + rep_len(c(0:99, NA), n),
    datetime = as.POSIXct("2020-01-01", tz = "UTC") + seq_len(n)
  )
  # R has a text only once, so those of the data would protect those read:
  # they are only made to write them and to compare.
  texts <- function() {
    data.frame(
      few = with_label(rep_len(few, n), "a few texts"),
      many = paste("text number", seq_len(n)),
      answer = rep_len(c("yes", "no", "maybe"), n)
    )
  }
  write <- function(path) {
    df <- cbind(numbers, texts())
    codes <- c(yes = 1, no = 2, maybe = 3)
    df$answer <- haven::labelled(rep_len(1:3, n), codes)
    # A batch has 4 MB of rows, so that these texts make it one of 1000.
    df$pad1 <- df$pad2 <- strrep("x", 2045)
    haven::write_dta(df, path)
  }
  path <- withr::local_tempfile(fileext = ".dta")
  write(path)
  columns <- c(names(numbers), "few", "many", "answer")
  gc()

  gctorture2(20)
  withr::defer(gctorture2(0))
  read <- read_dta(
    path,
    col_select = tidyselect::all_of(columns),
    threads = 4
  )
  gctorture2(0)

  expect_equal_data(read, cbind(numbers, texts()))
})

test_that("Arrow data is protected from the garbage collector", {
  skip_if_not_installed("nanoarrow", "0.6.0")
  df <- data.frame(time = hms::hms(c(1, 1e6)), text = c("a", NA))
  path <- local_written(df, "sav")
  warnings <- ReadWarnings$new()
  options <- list(
    columns = NULL,
    skip = 0,
    n_max = NULL,
    threads = 1,
    value_labels = TRUE,
    empty_as_na = TRUE,
    user_na = FALSE,
    convert_dates = TRUE,
    catalog_file = NULL,
    encoding = NULL,
    missing_codes = NULL
  )
  read <- function() {
    stream <- nanoarrow::nanoarrow_allocate_array_stream()
    address <- nanoarrow::nanoarrow_pointer_addr_chr(stream)
    readstat_stream(path, "spss", options, address, warnings, c("a", "b"))
  }

  expect_equal(unique(with_gc_torture(read)), list(list(lost = c(1, 0))))
})
