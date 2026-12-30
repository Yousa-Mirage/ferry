# `col_select`: a tidyselect expression, evaluated with the types of the file's
# columns, which are read without the data.

# The names of the columns that the quosure `col_select` selects, with the names
# they get as its names. NULL, for all columns, if it is `NULL`.
# `read_types(columns)` reads the columns with those names, or all if NULL, with
# no rows; `read` is as in `run_read()`.
eval_col_select <- function(col_select, read_types, read) {
  if (rlang::quo_is_null(col_select)) {
    return(NULL)
  }
  types <- column_types(read_types, read)
  selected <- rlang::try_fetch(
    tidyselect::eval_select(col_select, types, error_call = read$call),
    error = function(cnd) {
      unknown <- unknown_names(cnd)
      if (is.null(unknown)) {
        if (inherits(cnd, "vctrs_error_subscript_oob")) {
          # tidyselect gives this one, about a position, its own function.
          cnd$call <- read$call
          rlang::cnd_signal(cnd)
        }
        # Not handled here.
        return(rlang::zap())
      }
      # tidyselect only names the first one.
      read$col_select <- union(string_literals(col_select), unknown)
      failure <- list(
        id = "unknown_column",
        in_catalog = FALSE,
        text = conditionMessage(cnd)
      )
      abort_read(failure, read)
    }
  )
  if (length(selected) == 0L) {
    cli::cli_abort(
      c(
        "{.arg col_select} selects no columns of {.file {read$path}}.",
        "i" = "Use {.code NULL} to read all columns."
      ),
      call = read$call
    )
  }
  rlang::set_names(names(types)[selected], names(selected))
}

# The columns of the file as a tibble without rows. Columns that share a name,
# which can't be read, are one of type list, so that others can be selected.
column_types <- function(read_types, read) {
  # Only used if this fails, as the read of the data gives the same warnings.
  read_warnings <- ReadWarnings$new()
  try_read <- function(columns) {
    rlang::try_fetch(read_types(columns, read_warnings), error = identity)
  }
  result <- try_read(NULL)
  names <- NULL
  if (identical(result$failure$id, "repeated_column")) {
    names <- column_names(read)
    result <- try_read(setdiff(names, names[duplicated(names)]))
  }
  if (inherits(result, "error") || !is.null(result$failure)) {
    run_read(result, read_warnings, read)
  }
  types <- result$columns
  if (!is.null(names)) {
    types[unique(names[duplicated(names)])] <- list(list())
    types <- types[unique(names)]
  }
  tibble::new_tibble(types, nrow = 0L)
}

# The names that aren't columns, among others, if this is what the error `cnd`
# of tidyselect is about. Otherwise NULL.
unknown_names <- function(cnd) {
  # An error in `all_of()` is the parent of tidyselect's.
  while (!inherits(cnd, "vctrs_error_subscript_oob")) {
    cnd <- cnd$parent
    if (is.null(cnd)) {
      return(NULL)
    }
  }
  if (is.character(cnd$i)) cnd$i
}

# The strings in a selection such as `"a"` or `c("a", "b")`.
string_literals <- function(quo) {
  expr <- rlang::quo_get_expr(quo)
  args <- if (rlang::is_call(expr, "c")) as.list(expr[-1L]) else list(expr)
  as.character(Filter(rlang::is_string, args))
}

# `names`, of the columns that were read, with those that `selected` renames
# (see `eval_col_select()`) renamed. `missing_codes` has added columns, which
# are named after the column before them.
rename_columns <- function(names, selected, call) {
  at <- match(names, selected)
  codes <- which(is.na(at))
  out <- names(selected)[at]
  out[codes] <- paste0(out[codes - 1L], "_missing")
  repeated <- unique(out[duplicated(out)])
  if (length(repeated) > 0L) {
    cli::cli_abort(
      "{.arg col_select} can't rename a column to {.val {repeated}}:
       {.arg missing_codes} adds one of that name.",
      call = call
    )
  }
  out
}
