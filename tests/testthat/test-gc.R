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
    empty_string_as_null = TRUE,
    user_na = FALSE,
    catalog_file = NULL,
    encoding = NULL,
    missing_codes = NULL
  )
  read <- function() readstat_columns(path, "spss", options, warnings)
  expected <- read()

  expect_equal(unique(with_gc_torture(read)), list(expected))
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
  read <- function() readstat_metadata(path, "spss", NULL, NULL)
  expected <- read()

  expect_equal(unique(with_gc_torture(read)), list(expected))
})
