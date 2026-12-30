#' Read the metadata of a SAS, Stata or SPSS file
#'
#' @description
#' Read what a file says about its data, without reading the data: variable
#' labels, display formats, value labels and user-defined missing values.
#'
#' `read_readstat_metadata()` detects the format from the file extension. The
#' other functions read one format, like the functions of the same names without
#' `_metadata`: see [read_readstat()].
#'
#' @inheritParams read_readstat
#' @returns A `readstat_metadata` object: a list with
#'
#'   * `format`: the file format, as for the `format` argument.
#'   * `n_rows`: the number of rows, or `NA` if the file doesn't record it (SPSS
#'     portable and some SAS transport files).
#'   * `label`: the label of the dataset, or `NA`.
#'   * `encoding`: the encoding of the file's text, or `NA` if unknown.
#'   * `variables`: a data frame with a row for each variable, and the columns
#'     `name`, `label`, `format` (its display format), `type` (`"numeric"` or
#'     `"character"`), and for SPSS `measure`, `display_width` and `alignment`.
#'   * `value_labels`: the labelled values of each variable that has them, named
#'     by their labels.
#'   * `missing_labels`: for Stata and SAS, the labelled missing values of each
#'     variable that has them, such as `".a"`, named by their labels.
#'   * `na_values`, `na_range`: for SPSS, the user-defined missing values of each
#'     variable that has them: single values, and a range as `c(low, high)`.
#'
#'   The last four are lists named by variable.
#' @examples
#' path <- system.file("examples", "iris.sav", package = "haven")
#' if (nzchar(path)) {
#'   meta <- read_readstat_metadata(path)
#'   meta
#'   meta$variables["Species", "label"]
#'   meta$value_labels$Species
#' }
#' @export
read_readstat_metadata <- function(
  path,
  format = NULL,
  catalog_file = NULL,
  encoding = NULL
) {
  metadata_impl(
    path,
    format = format,
    catalog_file = catalog_file,
    encoding = encoding
  )
}

#' @rdname read_readstat_metadata
#' @param ... Passed on to `read_readstat_metadata()`.
#' @export
read_dta_metadata <- function(path, ...) {
  metadata_impl(path, ..., format = "stata")
}

#' @rdname read_readstat_metadata
#' @param ... Passed on to `read_readstat_metadata()`.
#' @export
read_sas_metadata <- function(path, ...) {
  metadata_impl(path, ..., format = "sas")
}

#' @rdname read_readstat_metadata
#' @param ... Passed on to `read_readstat_metadata()`.
#' @export
read_xpt_metadata <- function(path, ...) {
  metadata_impl(path, ..., format = "xpt")
}

#' @rdname read_readstat_metadata
#' @param ... Passed on to `read_readstat_metadata()`.
#' @export
read_sav_metadata <- function(path, ...) {
  metadata_impl(path, ..., format = "spss")
}

#' @rdname read_readstat_metadata
#' @param ... Passed on to `read_readstat_metadata()`.
#' @export
read_por_metadata <- function(path, ...) {
  metadata_impl(path, ..., format = "por")
}

#' @rdname read_readstat_metadata
#' @param ... Passed on to `read_readstat_metadata()`.
#' @export
read_stata_metadata <- function(path, ...) {
  metadata_impl(path, ..., format = "stata")
}

#' @rdname read_readstat_metadata
#' @param ... Passed on to `read_readstat_metadata()`.
#' @export
read_spss_metadata <- function(path, ...) {
  check_path(path)
  metadata_impl(path, ..., format = spss_format(path, suffix = "_metadata"))
}

# Shared body of the exported metadata readers. `call` is the exported
# function the user called, so errors name it.
metadata_impl <- function(
  path,
  format = NULL,
  catalog_file = NULL,
  encoding = NULL,
  call = rlang::caller_env()
) {
  file <- check_path(path, call = call)
  format <- resolve_format(format, path, suffix = "_metadata", call = call)
  catalog_path <- catalog_file
  catalog_file <- check_catalog_file(catalog_file, format, call = call)
  encoding <- check_encoding(encoding, format, call = call)

  read_warnings <- ReadWarnings$new()
  meta <- rlang::try_fetch(
    readstat_metadata(file, format, read_warnings, catalog_file, encoding),
    error = function(cnd) {
      warn_read(read_warnings$take(), path, format, catalog_path, call = call)
      cli::cli_abort("Can't read {.file {path}}.", parent = cnd, call = call)
    }
  )
  warn_read(read_warnings$take(), path, format, catalog_path, call = call)

  variables <- list2DF(meta$variables)
  if (!anyDuplicated(variables$name)) {
    rownames(variables) <- variables$name
  }
  structure(
    list(
      format = format,
      n_rows = meta$n_rows,
      label = meta$label,
      encoding = meta$encoding,
      variables = variables,
      value_labels = meta$value_labels,
      missing_labels = meta$missing_labels,
      na_values = meta$na_values,
      na_range = meta$na_range
    ),
    class = "readstat_metadata"
  )
}

format_names <- c(
  sas = "SAS",
  xpt = "SAS transport",
  stata = "Stata",
  spss = "SPSS",
  por = "SPSS portable"
)

#' @export
print.readstat_metadata <- function(x, ..., n = 10) {
  vars <- x$variables
  rows <- if (is.na(x$n_rows)) {
    "unknown"
  } else {
    format(x$n_rows, big.mark = ",", scientific = FALSE)
  }
  n_labelled <- length(union(names(x$value_labels), names(x$missing_labels)))
  n_missing <- length(union(names(x$na_values), names(x$na_range)))

  cat("<readstat_metadata> ", format_names[[x$format]], " file\n", sep = "")
  if (!is.na(x$label)) {
    cat("Label: ", x$label, "\n", sep = "")
  }
  cat("Rows: ", rows, "\n", sep = "")
  encoding <- if (is.na(x$encoding)) "unknown" else x$encoding
  cat("Encoding: ", encoding, "\n", sep = "")
  cat(
    "Variables: ",
    nrow(vars),
    ", ",
    n_labelled,
    " with value labels, ",
    n_missing,
    " with user-defined missing values\n",
    sep = ""
  )
  if (nrow(vars) > 0L) {
    cat("\n")
    shown <- vars[seq_len(min(n, nrow(vars))), , drop = FALSE]
    print(
      shown[c("name", "type", "format", "label")],
      row.names = FALSE,
      right = FALSE
    )
    if (nrow(vars) > n) {
      cat("# ", nrow(vars) - n, " more variables\n", sep = "")
    }
  }
  invisible(x)
}
