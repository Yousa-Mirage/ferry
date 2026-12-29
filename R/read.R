#' Read SAS, Stata and SPSS files into a tibble
#'
#' @description
#' Read data files from SAS (`.sas7bdat`, `.xpt`), Stata (`.dta`) and SPSS
#' (`.sav`, `.zsav`, `.por`) into a tibble, much faster than \pkg{haven}. You
#' can read only some columns or a range of rows, and choose whether labelled
#' values come back as their labels or as the stored codes.
#'
#' `read_readstat()` will detect the format from the file extension, while
#' `read_dta()`, `read_sas()`, `read_xpt()`, `read_sav()` and `read_por()` read
#' the specified format.
#'
#' @details
#' ## Column types
#'
#' | Stored in the file | R type |
#' |---|---|
#' | Stata `byte`, `int`, `long` | integer |
#' | Stata `long` in files older than format 113 | double |
#' | Stata `float`, `double` | double |
#' | SAS and SPSS numbers | double |
#' | Strings, including Stata strLs | character |
#' | Dates: SAS date formats, Stata `%td`, SPSS date formats | `Date` |
#' | Stata `%tw`, `%tm`, `%tq`, `%th`, `%ty` | `Date`, the first day of the period |
#' | Datetimes: SAS datetime formats, Stata `%tc`/`%tC`, SPSS `DATETIME` | `POSIXct` in UTC |
#' | Times of day: SAS time formats, SPSS `TIME` | [hms::hms()] |
#' | SPSS `DTIME` | `difftime` |
#'
#' Datetimes are stored as clock times without a time zone. They are returned
#' in UTC, like \pkg{haven}, so the clock time stays the same whatever R's time
#' zone is. Fractional seconds are kept as exactly as the file has them; Stata
#' stores whole milliseconds. Stata `%tC` values also count leap seconds, which
#' R doesn't, so they are left out, as Stata's `cofC()` does. A Stata `%tc` column is a datetime even when its display
#' format shows only the time of day.
#'
#' In Stata files older than format 113, `long` -2147483648 is a valid value,
#' not a missing one. R uses that number for `NA_integer_`, so these columns
#' are doubles.
#'
#' ## Variable labels
#'
#' The label of a variable is the `"label"` attribute of its column, as in
#' \pkg{haven}. RStudio's data viewer shows it under the column's name.
#' [read_readstat_metadata()] returns the labels, display formats and other
#' metadata of all variables without reading the data.
#'
#' ## Missing values
#'
#' Numeric missing values become `NA`: system missing values, and the
#' special missing values `.a` to `.z` in Stata and `.A` to `.Z` and `._` in
#' SAS.
#'
#' SPSS user-defined missing values (discrete values and ranges, for numbers
#' and strings) also become `NA` by default. Set `user_na = TRUE` to keep them
#' as values, like `haven::read_sav(user_na = TRUE)`; with `value_labels =
#' TRUE`, a kept missing value that has a label becomes its label.
#'
#' Set `missing_codes` to also learn which missing value each `NA` was. Each
#' column it names gets a character column `<name>_missing` right after it,
#' holding the code of each special or user-defined missing value: `".a"` in
#' Stata, `".A"` in SAS, and the value itself in SPSS (e.g. `"-99"`). It is
#' `NA` where the value isn't missing or is a system missing value. This is
#' what \pkg{haven} keeps in tagged `NA`s (Stata, SAS) and with `user_na =
#' TRUE` (SPSS). [read_readstat_metadata()] lists each variable's missing
#' values and the labels of their codes (`missing_labels` for Stata and SAS,
#' `value_labels` for SPSS).
#'
#' These formats have no missing value for strings and store an empty string
#' instead, so empty strings are read as `NA` by default. Set
#' `empty_as_na = FALSE` to keep them as `""`, like \pkg{haven} does.
#'
#' SAS and SPSS files fill strings up with spaces to the width of their column,
#' so spaces at the end of a string can't be told from these and are dropped: a
#' string of spaces only is an empty string. Stata files keep them.
#'
#' ## Value labels
#'
#' With `value_labels = TRUE`, a column that has value labels becomes a
#' character column. Labelled values are replaced by their labels, and values
#' without a label are written out as text (`2` becomes `"2"`), like
#' [haven::as_factor()].
#'
#' SAS keeps value labels in a separate format catalog (`.sas7bcat`). Pass it
#' as `catalog_file` to label SAS columns: a column is labelled when the
#' catalog has a format of the same name as the column's display format, as in
#' [haven::read_sas()]. Without a catalog, SAS columns keep their codes.
#'
#' ## Text encoding
#'
#' Text is returned as UTF-8. SAS and SPSS files, and Stata files from Stata 14
#' on (format 118 and later), record their encoding. Older Stata files don't:
#' they hold text in the code page of the system that wrote them, read as
#' Windows-1252 (Latin-1, the code page of Western Windows systems) as in
#' \pkg{haven}, ReadStat and pandas. For a file written elsewhere, e.g. on a
#' Chinese or Japanese system, set `encoding` to its code page (`"GBK"`,
#' `"Big5"`, `"Shift_JIS"`, ...). Some programs write UTF-8 into old formats
#' (e.g. `haven::write_dta(version = 13)`): if accented letters come out as
#' pairs of odd characters, use `encoding = "UTF-8"`. Bytes that aren't valid
#' in the encoding become the replacement character (U+FFFD), with a warning.
#' Only the start of a character at the very end of a string, which programs
#' leave when they cut text off at the width of its column, is dropped without
#' one, as in \pkg{haven}.
#'
#' Text in R can't hold NUL bytes. Text of SAS and Stata files ends at its first
#' NUL, and so does that of SPSS files, unless they are in UTF-8: from these,
#' the NULs are left out.
#'
#' ## Deleted SAS rows
#'
#' Rows that SAS marked as deleted are dropped, as SAS itself (and
#' \pkg{haven}) does.
#'
#' ## Warnings
#'
#' Where \pkg{haven} errors on a damaged file, or a file can't be read
#' exactly, the read works around it and warns once per kind of problem.
#' Each warning has the class `ferry_warning` and one naming the
#' problem, `ferry_warning_<problem>`:
#'
#' * `invalid_text`: text with bytes that aren't valid in the file's
#'   encoding, read as U+FFFD.
#' * `text_after_nul`: text of an SPSS or SAS transport file with a NUL byte in
#'   it, which text in R can't hold, read up to that byte.
#' * `missing_long_text`: strLs that a damaged Stata file doesn't have, read as
#'   `NA`.
#' * `sas_encoding`: a SAS file in an encoding that can't be decoded exactly
#'   (e.g. MacArabic), or an unknown one, decoded as a similar encoding.
#' * `column_text_out_of_range`: SAS column names, formats or labels that
#'   point past the file's column text, read from its last block. They may be
#'   wrong, and with a format, whether the column is of dates or times.
#' * `unreadable_catalog_blocks`: blocks of a SAS catalog that couldn't be
#'   read in full, so some value labels may be missing.
#' * `corrupt_row_length`: compressed SAS rows that record a length longer
#'   than a row, read up to the end of the row. Their values may be wrong.
#'
#' @param path Path to the file.
#' @param col_select Character vector of column names to read, in the order
#'   they should appear. `NULL` (default) reads all columns.
#' @param skip Number of rows to skip before reading.
#' @param n_max Maximum number of rows to read. `NULL` (default) reads all
#'   rows.
#' @param value_labels If `TRUE` (default), labelled values are returned as
#'   their labels; if `FALSE`, the stored codes are kept. See Details.
#' @param empty_as_na If `TRUE` (default), empty strings are read as
#'   `NA`; if `FALSE`, they are kept as `""`. See Details.
#' @param user_na ***Only for SPSS files.*** If `TRUE`, SPSS user-defined
#'   missing values are kept as values; if `FALSE` (default), they are read as
#'   `NA`. See Details.
#' @param missing_codes ***Not for SAS transport and SPSS portable files.***
#'   `TRUE` to add a column of missing value codes after each column that can
#'   have special or user-defined missing values (numeric Stata and SAS
#'   columns, SPSS columns with user-defined missing values), a character
#'   vector of column names to add one after those columns only, or `FALSE`
#'   (default) for none. Can't be used with `user_na = TRUE`. See Details.
#' @param catalog_file ***Only for SAS files.*** Path to a SAS format catalog
#'   (`.sas7bcat`) holding the value labels of a SAS data file, or `NULL`
#'   (default). See Details.
#' @param encoding ***Only for Stata files.*** The text encoding of a Stata
#'   file, as a label such as `"latin1"`, `"GBK"` or `"UTF-8"`, or `NULL`
#'   (default) to use the format's: UTF-8 from Stata 14 on, Windows-1252
#'   before. See Details.
#' @param threads How many batches of rows to decode in parallel: at most one
#'   per CPU core. `NULL` (default) is one per physical core. As others are made
#'   into R vectors meanwhile, more than `threads` cores can be busy. With
#'   `threads = 1`, only R's own thread works.
#' @param format One of `"sas"`, `"xpt"`, `"stata"`, `"spss"` (`.sav`, `.zsav`)
#'   or `"por"` (SPSS portable). `NULL` (default) detects it from the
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
  if (!is.null(n_max)) {
    check_whole_number(n_max, call = call)
  }
  check_bool(value_labels, call = call)
  check_bool(empty_as_na, call = call)
  check_bool(user_na, call = call)
  if (!is.null(threads)) {
    check_whole_number(threads, min = 1, call = call)
  }
  format <- resolve_format(format, path, call = call)
  catalog_path <- catalog_file
  catalog_file <- check_catalog_file(catalog_file, format, call = call)
  encoding <- check_encoding(encoding, format, call = call)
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
      cli::cli_abort("Can't read {.file {path}}.", parent = cnd, call = call)
    }
  )
  warn_read(read_warnings$take(), path, format, catalog_path, call = call)
  df
}

# Times of day are hms, which needs hms to be printed.
#' @importFrom hms hms
NULL
