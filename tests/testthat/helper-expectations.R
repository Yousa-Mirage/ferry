# Reading with ferry, and comparing what is read.

# R has this only from 4.4 on.
# jarl-ignore unused_object: jarl does not see that other files use it
`%||%` <- rlang::`%||%`

# `object` and `expected`, data frames (or lists of them), must hold the same
# data, whether they're tibbles or not. Numbers must be equal exactly: the
# tolerance of expect_equal() lets a datetime be off by 20 seconds. Give a
# `tolerance` only where haven, or making `expected`, rounds.
expect_equal_data <- function(object, expected, tolerance = 0, ...) {
  testthat::expect_equal(
    as_plain_df(object),
    as_plain_df(expected),
    tolerance = tolerance,
    ...
  )
}

# The opposite of expect_equal_data().
expect_not_equal_data <- function(object, expected) {
  act <- quasi_label(rlang::enquo(object), arg = "object")
  exp <- quasi_label(rlang::enquo(expected), arg = "expected")
  equal <- isTRUE(all.equal(
    as_plain_df(act$val),
    as_plain_df(exp$val),
    tolerance = 0
  ))
  expect(!equal, sprintf("%s has the data of %s.", act$lab, exp$lab))
  invisible(act$val)
}

as_plain_df <- function(x) {
  if (is.data.frame(x)) {
    x <- as.data.frame(x)
    rownames(x) <- NULL
  }
  x
}

# Read `path` with ferry, but with the codes of labelled values, as haven does.
read_codes <- function(path, ...) {
  as_plain_df(read_data(path, value_labels = FALSE, ...))
}

# The vector `x`, as the column of a variable with this `label`.
with_label <- function(x, label) {
  attr(x, "label") <- label
  x
}

# Rows `i` of `df`, with its variable labels, renumbered from 1 like a freshly
# read data.frame.
slice_rows <- function(df, i) {
  out <- df[i, , drop = FALSE]
  for (name in names(df)) {
    label <- attr(df[[name]], "label", exact = TRUE)
    out[[name]] <- with_label(out[[name]], label)
  }
  rownames(out) <- NULL
  out
}

# A list with no elements but names, as read_metadata() returns for
# a file without value labels or missing values.
named_list <- function() {
  stats::setNames(list(), character())
}

# `expr`, muffling its warnings about invalid or cut-off text and dates with a
# fraction (tested in test-warnings.R and test-dates.R), for tests of other
# things that read such files.
without_data_warnings <- function(expr) {
  withCallingHandlers(
    expr,
    ferry_warning_invalid_text = function(w) {
      invokeRestart("muffleWarning")
    },
    ferry_warning_cut_off_text = function(w) {
      invokeRestart("muffleWarning")
    },
    ferry_warning_date_fraction = function(w) {
      invokeRestart("muffleWarning")
    }
  )
}

# Expect that reading a file with `code` fails as it is damaged, with what the
# parser found, which users aren't shown, matching `detail`.
expect_damaged <- function(code, detail) {
  error <- expect_error({{ code }}, class = "ferry_error_damaged")
  expect_match(error$detail, detail)
}

# Expect that reading a file with `code` fails as it ends too early.
expect_truncated <- function(code) {
  expect_error({{ code }}, class = "ferry_error_truncated")
}
