#' Read SAS, Stata and SPSS files into a tibble
#'
#' @description
#' Read a SAS, Stata or SPSS data file, or some of its columns and rows, into a
#' tibble.
#'
#' `read_data()` detects the format from the file extension. The other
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
#' display formats and other metadata, use [read_metadata()].
#'
#' Dates are whole days: if a file stores a part of a day with a date, it is
#' dropped, with a warning. If you need the exact values, use
#' `convert_dates = FALSE` to get dates, datetimes and times as the numbers in
#' the file, in its own unit and from its own epoch, such as days since
#' 1960-01-01 in SAS. Their display formats tell what they are.
#'
#' ## Value labels
#'
#' By default, labelled values are replaced by their labels, which makes the
#' column a character column. Values without a label become text: `2` becomes
#' `"2"`. Use `value_labels = FALSE` to get the stored values instead.
#'
#' Numbers and dates of which only missing values have labels, such as `-99` for
#' "refused", keep their type, as these values are read as `NA`. With
#' `user_na = TRUE`, the user-defined ones of SPSS are kept, so such a column
#' becomes a character column, too.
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
#' for strings, unless they have a value label. Use `empty_as_na = FALSE` to keep
#' them.
#'
#' ## Problems with a file
#'
#' If a file is damaged or has invalid text, you get what can be read, with a
#' warning of class `ferry_warning`, or an error. The article
#' [Details and edge cases](https://ferry.yousa-mirage.com/articles/details.html)
#' lists the warnings, and explains how rarer kinds of data are read.
#'
#' @param path Path to the file.
#' @param ... The arguments after `path` must be named, such as `n_max = 10`.
#'   In `read_data()`, `...` must be empty; the functions for one format take
#'   the other arguments of `read_data()` here.
#' @param col_select <[`tidy-select`][tidyselect::language]> The columns to
#'   read, in the order you want them, selected as in `dplyr::select()`: such as
#'   `c(id, age)`, `starts_with("inc")`, `where(is.numeric)` or `c(new = old)`,
#'   which also renames the column. For names in a character vector, use
#'   `all_of(names)`. Functions in `where()` get the columns without their
#'   values. `NULL` (default) reads all columns.
#' @param skip Number of rows to skip before reading.
#' @param n_max Maximum number of rows to read. `NULL` (default) or `Inf` reads
#'   all rows.
#' @param value_labels If `TRUE` (default), replace labelled values by their
#'   labels; if `FALSE`, keep the stored values.
#' @param convert_dates If `TRUE` (default), read dates, datetimes, times and
#'   SPSS durations as `Date`, `POSIXct`, [hms::hms()] and `difftime`; if
#'   `FALSE`, keep the numbers the file stores.
#' @param empty_as_na If `TRUE` (default), read empty strings as `NA`, unless
#'   they are replaced by a value label; if `FALSE`, keep them as `""`.
#' @param user_na ***Only for SPSS files.*** If `TRUE`, keep user-defined missing
#'   values as values; if `FALSE` (default), read them as `NA`.
#' @param missing_codes ***Not for SAS transport and SPSS portable files.***
#'   If `TRUE`, add a column with the codes of the missing values after each
#'   column that can have special or user-defined ones; or a character vector of
#'   the names that the columns to do this for have in the file. The default is `FALSE`. Can't be
#'   combined with `user_na = TRUE`.
#' @param catalog_file ***Only for SAS files.*** Path to the SAS format catalog
#'   (`.sas7bcat`) that has the value labels of the file. The default, `NULL`,
#'   is to read no value labels.
#' @param encoding ***Not for SPSS portable files.*** The encoding of the file's
#'   text, such as `"GBK"`, `"latin1"` or `"UTF-8"`. Set this if text comes out
#'   wrong. `NULL` (default) means the one that the file records. For files that
#'   don't, it is UTF-8 for SAS transport files, and Windows-1252 for others, such
#'   as those from before Stata 14. See
#'   [all encodings](https://ferry.yousa-mirage.com/articles/details.html#encodings)
#'   you can use.
#' @param threads Number of threads to use. `NULL` (default) uses one for each
#'   physical core.
#' @param format The format of the file: `"sas"`, `"xpt"`, `"stata"`, `"spss"`
#'   (`.sav`, `.zsav`) or `"por"`. `NULL` (default) detects it from the file
#'   extension.
#' @returns A [tibble][tibble::tibble()].
#' @examples
#' path <- system.file("examples", "iris.sav", package = "haven")
#' if (nzchar(path)) {
#'   read_data(path)
#'
#'   read_sav(
#'     path,
#'     col_select = c(Species, starts_with("Petal")),
#'     value_labels = FALSE,
#'     n_max = 3
#'   )
#' }
#' @export
read_data <- function(
  path,
  ...,
  col_select = NULL,
  skip = 0,
  n_max = NULL,
  value_labels = TRUE,
  convert_dates = TRUE,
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
    ...,
    col_select = {{ col_select }},
    skip = skip,
    n_max = n_max,
    value_labels = value_labels,
    convert_dates = convert_dates,
    empty_as_na = empty_as_na,
    user_na = user_na,
    missing_codes = missing_codes,
    catalog_file = catalog_file,
    encoding = encoding,
    threads = threads,
    format = format
  )
}

#' @rdname read_data
#' @export
read_dta <- function(path, ...) read_impl(path, ..., format = "stata")

#' @rdname read_data
#' @export
read_sas <- function(path, ...) read_impl(path, ..., format = "sas")

#' @rdname read_data
#' @export
read_xpt <- function(path, ...) read_impl(path, ..., format = "xpt")

#' @rdname read_data
#' @export
read_sav <- function(path, ...) read_impl(path, ..., format = "spss")

#' @rdname read_data
#' @export
read_por <- function(path, ...) read_impl(path, ..., format = "por")

#' @rdname read_data
#' @export
read_stata <- function(path, ...) read_impl(path, ..., format = "stata")

#' @rdname read_data
#' @export
read_spss <- function(path, ...) {
  check_path(path)
  read_impl(path, ..., format = spss_format(path))
}

#' Read SAS, Stata and SPSS files into Arrow data
#'
#' @description
#' Read a file as [read_data()] does, but into an Arrow stream instead of a
#' tibble. Packages that use Arrow data, such as
#' [polars](https://pola-rs.github.io/r-polars/), can take the data from it
#' without converting it from R vectors, which is faster.
#'
#' This needs the [nanoarrow](https://arrow.apache.org/nanoarrow/) package.
#'
#' @details
#' ## Column types
#'
#' | In the file | In Arrow |
#' |---|---|
#' | Stata `byte`, `int`, `long` | `int8`, `int16`, `int32` |
#' | Stata `float` | `float` |
#' | Other numbers | `double` |
#' | Strings and value labels | `string_view` |
#' | Dates | `date32` |
#' | Datetimes | `timestamp` in UTC |
#' | Times of day | `time64` |
#' | SPSS durations (`DTIME`) | `duration` |
#'
#' Times are in microseconds. Those that Arrow has no value for, such as a time
#' of day of more than 24 hours, are null, with a warning of class
#' `ferry_warning_times_out_of_range`.
#'
#' The label of a variable is in the metadata of its field, as `label`.
#'
#' Not every package can use `string_view` yet: arrow can make a table of the
#' stream, but not convert its text to R.
#'
#' ## Use in other packages
#'
#' The file has been read when `read_data_arrow()` returns, so its errors and
#' warnings are the same as those of [read_data()], and the stream can be used
#' once. Pass `call` to have them name your function instead.
#'
#' @inheritParams read_data
#' @param ... Other arguments of [read_data()], such as `col_select`,
#'   `value_labels` or `format`. They must be named.
#' @param call The environment of the function that errors and warnings are said
#'   to come from, for use in other functions: see the `call` argument of
#'   [rlang::abort()].
#' @returns A `nanoarrow_array_stream`, with a struct of the columns for each
#'   batch of rows.
#' @examplesIf requireNamespace("nanoarrow", quietly = TRUE)
#' path <- system.file("examples", "iris.sav", package = "haven")
#' if (nzchar(path)) {
#'   stream <- read_data_arrow(path, n_max = 3)
#'   stream$get_schema()
#'   as.data.frame(stream)
#' }
#'
#' # Into a polars data frame:
#' # polars::as_polars_df(read_data_arrow(path))
#' @export
read_data_arrow <- function(path, ..., call = rlang::current_env()) {
  rlang::check_installed(
    "nanoarrow (>= 0.6.0)",
    "to read data into Arrow.",
    call = call
  )
  read_impl(path, ..., as_arrow = TRUE, call = call)
}

# Shared body of the exported readers. Returns a tibble, or an Arrow stream if
# `as_arrow`.
read_impl <- function(
  path,
  ...,
  col_select = NULL,
  skip = 0,
  n_max = NULL,
  value_labels = TRUE,
  convert_dates = TRUE,
  empty_as_na = TRUE,
  user_na = FALSE,
  missing_codes = FALSE,
  catalog_file = NULL,
  encoding = NULL,
  threads = NULL,
  format = NULL,
  as_arrow = FALSE,
  call = rlang::caller_env()
) {
  rlang::check_dots_empty(call = call)
  col_select <- rlang::enquo(col_select)

  file <- check_path(path, call = call)
  check_whole_number(skip, call = call)
  if (identical(n_max, Inf)) {
    n_max <- NULL
  }
  if (!is.null(n_max)) {
    check_whole_number(n_max, call = call)
  }
  check_bool(value_labels, call = call)
  check_bool(convert_dates, call = call)
  check_bool(empty_as_na, call = call)
  if (!is.null(threads)) {
    check_whole_number(threads, min = 1, call = call)
  }

  # The readers of one format return tibbles.
  suffix <- if (!as_arrow) ""
  format <- resolve_format(format, path, suffix = suffix, call = call)

  catalog_path <- catalog_file
  catalog_file <- check_catalog_file(catalog_file, format, call = call)

  encoding <- check_encoding(encoding, format, call = call)
  check_user_na(user_na, format, call = call)
  missing_codes <- check_missing_codes(
    missing_codes,
    format,
    user_na,
    call = call
  )

  read <- list(
    path = path,
    catalog_file = catalog_path,
    file = file,
    format = format,
    encoding = encoding,
    missing_codes = missing_codes,
    call = call
  )

  read_options <- function(columns, skip, n_max, missing_codes) {
    list(
      columns = columns,
      skip = skip,
      n_max = n_max,
      threads = threads,
      value_labels = value_labels,
      empty_as_na = empty_as_na,
      user_na = user_na,
      convert_dates = convert_dates,
      catalog_file = catalog_file,
      encoding = encoding,
      missing_codes = missing_codes
    )
  }
  # The columns without rows, for what they are.
  read_types <- function(columns, missing_codes, read_warnings) {
    no_rows <- read_options(columns, 0, 0, missing_codes)
    readstat_columns(file, format, no_rows, read_warnings)
  }

  selected <- eval_col_select(
    col_select,
    function(columns, read_warnings) {
      read_types(columns, NULL, read_warnings)
    },
    read
  )
  check_missing_codes_selected(missing_codes, selected, call = call)
  read$col_select <- unname(selected)

  renames <- !identical(names(selected), read$col_select)
  options <- read_options(read$col_select, skip, n_max, missing_codes)

  if (as_arrow) {
    names <- if (renames) {
      # If this fails, so does the read, which raises the error.
      types <- read_types(read$col_select, missing_codes, ReadWarnings$new())
      names(types$columns)
    }
    if (!is.null(names)) {
      names <- rename_columns(names, selected, call = call)
    }
    return(read_stream(options, names, read))
  }

  # Made first, so that there are warnings even of a read that fails.
  read_warnings <- ReadWarnings$new()

  data <- run_read(
    readstat_columns(file, format, options, read_warnings),
    read_warnings,
    read
  )

  columns <- data$columns
  if (renames) {
    names(columns) <- rename_columns(names(columns), selected, call = call)
  }

  new_tibble(columns, nrow = data$n_rows)
}

# The stream of a read with these `options` of the Rust side. Its columns are
# called `names`, unless that is NULL; `read` is as in `run_read()`.
read_stream <- function(options, names, read) {
  stream <- nanoarrow::nanoarrow_allocate_array_stream()
  read_warnings <- ReadWarnings$new()

  result <- run_read(
    readstat_stream(
      read$file,
      read$format,
      options,
      nanoarrow::nanoarrow_pointer_addr_chr(stream),
      read_warnings,
      names
    ),
    read_warnings,
    read
  )

  lost <- result$lost
  if (any(lost > 0)) {
    names <- names(stream$get_schema()$children)
    reports <- lapply(which(lost > 0), function(i) {
      list(count = lost[[i]], details = c(name = names[[i]]))
    })
    warn_times_out_of_range(reports, read)
  }
  stream
}

# Imported, so that they are loaded with ferry: tibble, as the first read would
# otherwise have to wait for it, and hms, which times of day need to be printed.
#' @importFrom hms hms
#' @importFrom tibble new_tibble
NULL
