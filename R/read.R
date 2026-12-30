#' Read SAS, Stata and SPSS files into a tibble
#'
#' @description
#' Read a SAS, Stata or SPSS data file, or some of its columns and rows, into a
#' tibble.
#'
#' `read_readstat()` detects the format from the file extension. The other
#' functions read one format:
#'
#' * `read_dta()` and `read_stata()`: Stata (`.dta`).
#' * `read_sas()`: SAS (`.sas7bdat`), and `read_xpt()`: SAS transport files
#'   (`.xpt`).
#' * `read_sav()`: SPSS (`.sav`, `.zsav`), and `read_por()`: SPSS portable files
#'   (`.por`). `read_spss()` reads all three.
#'
#' @details
#' ## Column types
#'
#' | In the file | In R |
#' |---|---|
#' | Stata `byte`, `int`, `long` | integer |
#' | Other numbers | double |
#' | Strings | character |
#' | Dates | `Date` |
#' | Stata weeks, months, quarters, half-years and years | `Date` of the first day |
#' | Datetimes | `POSIXct` in UTC |
#' | Times of day | [hms::hms()] |
#' | SPSS durations (`DTIME`) | `difftime` |
#'
#' Columns have the label of their variable as the `"label"` attribute. For
#' display formats and other metadata, use [read_readstat_metadata()].
#'
#' ## Value labels
#'
#' By default, labelled values are replaced by their labels, which makes the
#' column a character column. Values without a label become text: `2` becomes
#' `"2"`. Use `value_labels = FALSE` to get the stored values instead.
#'
#' SAS stores value labels in a separate file, a format catalog. To use them,
#' pass its path as `catalog_file`.
#'
#' ## Missing values
#'
#' All missing values are read as `NA`, including the special ones of Stata
#' (`.a` to `.z`) and SAS (`.A` to `.Z`, `._`) and the user-defined ones of SPSS.
#' There are two ways to tell them apart:
#'
#' * `missing_codes = TRUE` adds a column `<name>_missing` after each column that
#'   can have such values. It has their codes, such as `".a"`, or `"-99"` in
#'   SPSS.
#' * `user_na = TRUE` keeps the user-defined missing values of SPSS as values.
#'
#' Empty strings are also read as `NA`, as the files have no other missing value
#' for strings. Use `empty_as_na = FALSE` to keep them.
#'
#' ## Problems with a file
#'
#' If a file is damaged or has invalid text, you get what can be read, with a
#' warning of class `ferry_warning`, or an error. The article
#' [Details and edge cases](https://yousa-mirage.com/ferry/articles/details.html)
#' lists the warnings, and explains how rarer kinds of data are read.
#'
#' @param path Path to the file.
#' @param col_select Character vector of the names of the columns to read, in
#'   the order you want them. `NULL` (default) reads all columns.
#' @param skip Number of rows to skip before reading.
#' @param n_max Maximum number of rows to read. `NULL` (default) or `Inf` reads
#'   all rows.
#' @param value_labels If `TRUE` (default), replace labelled values by their
#'   labels; if `FALSE`, keep the stored values.
#' @param empty_as_na If `TRUE` (default), read empty strings as `NA`; if
#'   `FALSE`, keep them as `""`.
#' @param user_na ***Only for SPSS files.*** If `TRUE`, keep user-defined missing
#'   values as values; if `FALSE` (default), read them as `NA`.
#' @param missing_codes ***Not for SAS transport and SPSS portable files.***
#'   If `TRUE`, add a column with the codes of the missing values after each
#'   column that can have special or user-defined ones; or a character vector of
#'   the names of the columns to do this for. The default is `FALSE`. Can't be
#'   combined with `user_na = TRUE`.
#' @param catalog_file ***Only for SAS files.*** Path to the SAS format catalog
#'   (`.sas7bcat`) that has the value labels of the file. The default, `NULL`,
#'   is to read no value labels.
#' @param encoding ***Only for Stata files.*** The encoding of the file's text,
#'   such as `"GBK"`, `"Shift_JIS"` or `"UTF-8"`. Files from before Stata 14
#'   don't record it, so set this if their text comes out wrong. `NULL`
#'   (default) means Windows-1252 for these files, and UTF-8 for newer ones.
#' @param threads Number of threads to use. `NULL` (default) uses one for each
#'   physical core.
#' @param format The format of the file: `"sas"`, `"xpt"`, `"stata"`, `"spss"`
#'   (`.sav`, `.zsav`) or `"por"`. `NULL` (default) detects it from the file
#'   extension.
#' @returns A [tibble][tibble::tibble()].
#' @examples
#' path <- system.file("examples", "iris.sav", package = "haven")
#' if (nzchar(path)) {
#'   read_readstat(path)
#'
#'   read_sav(
#'     path,
#'     col_select = c("Species", "Petal.Width"),
#'     value_labels = FALSE,
#'     n_max = 3
#'   )
#' }
#' @export
read_readstat <- function(
  path,
  col_select = NULL,
  skip = 0,
  n_max = NULL,
  value_labels = TRUE,
  empty_as_na = TRUE,
  user_na = FALSE,
  missing_codes = FALSE,
  catalog_file = NULL,
  encoding = NULL,
  threads = NULL,
  format = NULL
) {
  read_impl(
    path,
    col_select = col_select,
    skip = skip,
    n_max = n_max,
    value_labels = value_labels,
    empty_as_na = empty_as_na,
    user_na = user_na,
    missing_codes = missing_codes,
    catalog_file = catalog_file,
    encoding = encoding,
    threads = threads,
    format = format
  )
}

#' @rdname read_readstat
#' @param ... Passed on to `read_readstat()`.
#' @export
read_dta <- function(path, ...) read_impl(path, ..., format = "stata")

#' @rdname read_readstat
#' @param ... Passed on to `read_readstat()`.
#' @export
read_sas <- function(path, ...) read_impl(path, ..., format = "sas")

#' @rdname read_readstat
#' @param ... Passed on to `read_readstat()`.
#' @export
read_xpt <- function(path, ...) read_impl(path, ..., format = "xpt")

#' @rdname read_readstat
#' @param ... Passed on to `read_readstat()`.
#' @export
read_sav <- function(path, ...) read_impl(path, ..., format = "spss")

#' @rdname read_readstat
#' @param ... Passed on to `read_readstat()`.
#' @export
read_por <- function(path, ...) read_impl(path, ..., format = "por")

#' @rdname read_readstat
#' @param ... Passed on to `read_readstat()`.
#' @export
read_stata <- function(path, ...) read_impl(path, ..., format = "stata")

#' @rdname read_readstat
#' @param ... Passed on to `read_readstat()`.
#' @export
read_spss <- function(path, ...) {
  check_path(path)
  read_impl(path, ..., format = spss_format(path))
}

# Shared body of the exported readers. `call` is the exported function the
# user called, so errors name it.
read_impl <- function(
  path,
  col_select = NULL,
  skip = 0,
  n_max = NULL,
  value_labels = TRUE,
  empty_as_na = TRUE,
  user_na = FALSE,
  missing_codes = FALSE,
  catalog_file = NULL,
  encoding = NULL,
  threads = NULL,
  format = NULL,
  call = rlang::caller_env()
) {
  file <- check_path(path, call = call)

  check_col_select(col_select, call = call)
  check_whole_number(skip, call = call)
  if (identical(n_max, Inf)) {
    n_max <- NULL
  }
  if (!is.null(n_max)) {
    check_whole_number(n_max, call = call)
  }
  check_bool(value_labels, call = call)
  check_bool(empty_as_na, call = call)
  if (!is.null(threads)) {
    check_whole_number(threads, min = 1, call = call)
  }
  format <- resolve_format(format, path, call = call)
  catalog_path <- catalog_file
  catalog_file <- check_catalog_file(catalog_file, format, call = call)
  encoding <- check_encoding(encoding, format, call = call)
  check_user_na(user_na, format, call = call)
  missing_codes <- check_missing_codes(
    missing_codes,
    format,
    user_na,
    col_select,
    call = call
  )

  # The read's warnings, raised once its data is read (or failed to be).
  read_warnings <- ReadWarnings$new()
  df <- rlang::try_fetch(
    {
      data <- readstat_columns(
        file,
        format,
        list(
          columns = col_select,
          skip = skip,
          n_max = n_max,
          threads = threads,
          value_labels = value_labels,
          empty_as_na = empty_as_na,
          user_na = user_na,
          catalog_file = catalog_file,
          encoding = encoding,
          missing_codes = missing_codes
        ),
        read_warnings
      )
      tibble::new_tibble(data$columns, nrow = data$n_rows)
    },
    error = function(cnd) {
      warn_read(read_warnings$take(), path, format, catalog_path, call = call)
      if (is.character(col_select) || is.character(missing_codes)) {
        names <- column_names(file, format, encoding)
        check_columns_exist(col_select, names, path, format, call = call)
        check_columns_exist(missing_codes, names, path, format, call = call)
      }
      cli::cli_abort("Can't read {.file {path}}.", parent = cnd, call = call)
    }
  )
  warn_read(read_warnings$take(), path, format, catalog_path, call = call)
  df
}

# Times of day are hms, which needs hms to be printed.
#' @importFrom hms hms
NULL
