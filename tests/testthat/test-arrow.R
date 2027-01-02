# `read_data_arrow()`: the data as an Arrow stream, which nanoarrow turns into R
# vectors here.

skip_if_not_installed("nanoarrow", "0.6.0")

# The stream as a data frame like those of `read_data()`: with the labels of the
# variables, which the fields have in their metadata.
stream_data <- function(stream) {
  fields <- stream$get_schema()$children
  df <- as.data.frame(nanoarrow::convert_array_stream(stream))
  for (name in names(df)) {
    attr(df[[name]], "label") <- fields[[name]]$metadata$label
  }
  # nanoarrow's seconds can be the double next to the nearest one.
  in_micros(df)
}

read_arrow_codes <- function(path, ...) {
  stream_data(read_data_arrow(path, value_labels = FALSE, ...))
}

# `df` with its times in whole microseconds, as Arrow has them.
in_micros <- function(df) {
  is_time <- vapply(df, inherits, logical(1), c("POSIXct", "difftime"))
  df[is_time] <- lapply(df[is_time], function(x) {
    micros <- round(as.numeric(x) * 1e6) / 1e6
    # Not `x[] <- micros`, with which hms loses the label.
    mostattributes(micros) <- attributes(x)
    micros
  })
  df
}

test_that("Arrow data of every test file of haven is what haven reads", {
  for (file in haven_test_files()) {
    path <- test_file(file)

    expect_equal_data(read_arrow_codes(path), in_micros(read_haven(path)))
  }
})

test_that("Arrow data of real files is what haven reads", {
  skip_on_cran()
  for (file in setdiff(haven_fixtures(), differs_from_haven)) {
    path <- fixture(file)

    without_data_warnings(
      # haven rounds the numbers of portable files.
      expect_equal_data(
        read_arrow_codes(path),
        in_micros(read_haven(path)),
        tolerance = if (endsWith(path, ".por")) 1e-15 else 0
      )
    )
  }
})

test_that("Arrow data has value labels as text", {
  # Not of files with labels of missing values, which only haven applies.
  for (file in grep("/spss/", haven_test_files(), value = TRUE, fixed = TRUE)) {
    path <- test_file(file)

    expect_equal_data(
      stream_data(read_data_arrow(path)),
      in_micros(read_haven(path, value_labels = TRUE))
    )
  }
})

test_that("Arrow data of every type and of many batches is what was written", {
  n <- 250000L
  i <- seq_len(n)
  df <- data.frame(
    number = ifelse(i %% 7L == 0L, NA, i / 3),
    few_texts = c("a", NA, "a text of more than 12 bytes")[i %% 3L + 1L],
    many_texts = paste("text", i),
    date = as.Date("1950-01-01") + i %% 50000L,
    datetime = as.POSIXct("1999-12-31 23:59:59", tz = "UTC") + i * 1000,
    time = hms::hms(as.numeric(i %% 86400L)),
    all_missing = NA_real_
  )

  for (format in list(
    list("sas7bdat"),
    list("sav", compress = "byte"),
    list("sav", compress = "zsav")
  )) {
    path <- do.call(local_written, c(list(df), format))

    expect_equal_data(stream_data(read_data_arrow(path)), df)
    expect_equal_data(stream_data(read_data_arrow(path, threads = 1)), df)
  }
})

test_that("columns have the Arrow types of what they hold", {
  df <- data.frame(
    integer = 1L,
    number = 1.5,
    text = "a",
    date = as.Date("2020-01-01"),
    datetime = as.POSIXct("2020-01-01", tz = "UTC"),
    time = hms::hms(1)
  )
  types <- function(path) {
    fields <- read_data_arrow(path)$get_schema()$children
    vapply(
      fields,
      \(field) nanoarrow::nanoarrow_schema_parse(field)$type,
      character(1)
    )
  }

  expect_equal(
    types(local_written(df, "sav")),
    c(
      integer = "double",
      number = "double",
      text = "string_view",
      date = "date32",
      datetime = "timestamp",
      time = "time64"
    )
  )
  # haven writes integers as the smallest type that has room for them.
  integers <- data.frame(small = 1L, middle = 1000L, large = 100000L)
  expect_equal(
    types(local_written(integers, "dta")),
    c(small = "int8", middle = "int16", large = "int32")
  )
})

test_that("SPSS durations are Arrow durations", {
  files <- Filter(is_spss_file, readstat_files())
  is_duration <- function(file) {
    formats <- read_metadata(file$path)$variables$format
    any(startsWith(formats, "DTIME"), na.rm = TRUE)
  }
  files <- Filter(is_duration, files)

  expect_gt(length(files), 0L)
  for (file in files) {
    # `test-readstat.R` checks what `read_data()` reads.
    expect_equal_data(
      read_arrow_codes(file$path),
      read_codes(file$path),
      tolerance = 1e-15
    )
  }
})

test_that("Arrow data can be some of the columns and rows, renamed", {
  path <- local_written(iris, "sav")
  expected <- iris[c("Species", "Petal.Width")]
  names(expected) <- c("kind", "width")
  expected$kind <- as.character(expected$kind)

  data <- stream_data(read_data_arrow(
    path,
    col_select = c(kind = Species, width = Petal.Width),
    skip = 3,
    n_max = 10
  ))

  expect_equal_data(data, slice_rows(expected, 4:13))
})

test_that("columns of missing codes are named after renamed columns", {
  path <- test_file("haven/stata/tagged-na-int.dta")
  codes <- haven_missing_codes(path)
  name <- names(codes)[[1L]]

  data <- stream_data(read_data_arrow(
    path,
    col_select = c(new = 1),
    missing_codes = TRUE,
    value_labels = FALSE
  ))

  expect_named(data, c("new", "new_missing"))
  expect_equal(data$new_missing, codes[[name]])
})

test_that("a file without rows is a stream without rows", {
  df <- data.frame(x = numeric(), y = character())

  data <- stream_data(read_data_arrow(local_written(df, "sav")))

  expect_equal_data(data, df)
})

test_that("times that Arrow has no value for are null, with a warning", {
  df <- data.frame(
    time = hms::hms(c(1, 25 * 3600, NA, -5)),
    other = hms::hms(c(86400, 0, 1, 2)),
    text = "a"
  )
  path <- local_written(df, "sav")
  withr::local_dir(dirname(path))
  file.copy(path, "times.sav")
  withr::defer(unlink("times.sav"))

  expect_snapshot(
    data <- stream_data(read_data_arrow("times.sav")),
    cnd_class = TRUE
  )
  df$time[c(2, 4)] <- NA
  df$other[1] <- NA
  expect_equal_data(data, df)
})

test_that("errors and warnings name the function that was called", {
  truncated <- withr::local_tempfile(fileext = ".sav")
  bytes <- readBin(local_written(iris, "sav"), raw(), 3000)
  writeBin(bytes, truncated)
  called <- function(cnd) as.character(cnd$call[[1L]])

  # As another package would.
  read_it <- function(path, ...) {
    read_data_arrow(path, ..., call = rlang::current_env())
  }
  error <- expect_error(
    read_data_arrow(truncated),
    class = "ferry_error_truncated"
  )
  expect_equal(called(error), "read_data_arrow")
  error <- expect_error(read_it(truncated), class = "ferry_error_truncated")
  expect_equal(called(error), "read_it")
  error <- expect_error(read_it(truncated, n_max = -1))
  expect_equal(called(error), "read_it")

  times <- local_written(data.frame(time = hms::hms(1e6)), "sav")
  warning <- expect_warning(
    read_it(times),
    class = "ferry_warning_times_out_of_range"
  )
  expect_equal(called(warning), "read_it")
})

test_that("the warnings of a read are raised for Arrow data too", {
  path <- local_written(data.frame(x = "abc"), "dta", version = 14)
  bytes <- readBin(path, raw(), file.size(path))
  at <- grepRaw("abc", bytes, fixed = TRUE)
  bytes[at] <- as.raw(0xff)
  writeBin(bytes, path)

  expect_warning(
    data <- stream_data(read_data_arrow(path)),
    class = "ferry_warning_invalid_text"
  )
  expect_equal(data$x, "\ufffdbc")
})

test_that("the small batches of very wide rows become one", {
  # A row takes 160,000 bytes, and batches have a few hundred of them, on one
  # thread too, where they are larger.
  n <- 500
  long <- strrep("a text longer than 12 bytes ", 72)
  text <- lapply(1:80, function(i) {
    text <- paste(c("short", "one of the longer texts"), seq_len(n) %% (i + 1))
    text[seq_len(n) %% 9 == 0] <- NA
    text[i * 6] <- substr(long, i, 2000)
    text
  })
  names(text) <- paste0("text", 1:80)
  df <- tibble::tibble(
    number = replace(seq_len(n) / 8, c(1, 250, n), NA),
    !!!text,
    labelled = haven::labelled(rep(c(1, 2, NA, 3), n / 4), c(no = 1, yes = 2)),
    date = as.Date("2026-12-31") + seq_len(n),
    datetime = as.POSIXct("2026-12-31", tz = "UTC") + seq_len(n) * 0.5,
    time = hms::hms(replace(seq_len(n), 350, NA))
  )
  path <- local_written(df, "sav")
  df$labelled <- c("no", "yes", NA, "3")[rep(1:4, n / 4)]

  expect_equal_data(stream_data(read_data_arrow(path)), in_micros(df))
  expect_equal_data(
    stream_data(read_data_arrow(path, threads = 1)),
    in_micros(df)
  )
  expect_equal(read_data_arrow(path)$get_next()$length, n)
})

test_that("the small batches of a wide Stata file keep its types of integers", {
  n <- 500
  i <- seq_len(n)
  text <- lapply(1:80, function(column) {
    paste0(strrep("a wide column ", 145), (i + column) %% 7)
  })
  names(text) <- paste0("text", 1:80)
  df <- tibble::tibble(
    small = replace(i %% 100L, c(1, 300), NA),
    middle = replace(i, 350, NA),
    large = replace(i * 1000L, n, NA),
    !!!text
  )
  stream <- read_data_arrow(local_written(df, "dta"))
  types <- vapply(
    stream$get_schema()$children[1:3],
    \(field) nanoarrow::nanoarrow_schema_parse(field)$type,
    character(1)
  )
  batch <- stream$get_next()

  expect_equal(types, c(small = "int8", middle = "int16", large = "int32"))
  expect_equal(batch$length, n)
  expect_equal_data(as.data.frame(batch), df)
})

test_that("a file of an unknown format is an error that suggests no reader", {
  withr::local_dir(withr::local_tempdir())
  file.create("data.bin")
  read_data_polars <- function(path, ...) {
    read_data_arrow(path, ..., call = rlang::current_env())
  }

  expect_snapshot(
    {
      read_data_arrow("data.bin")
      read_data_polars("data.bin")
    },
    error = TRUE
  )
})
