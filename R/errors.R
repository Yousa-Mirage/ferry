# The errors of a read. When a read fails, the Rust side returns why as a
# `failure` (see `or_failure()` in `error.rs`), and `run_read()` raises it here,
# as an error of class `ferry_error_<id>` and `ferry_error`. What the Rust side
# says about it is only for debugging: it is the condition's field `detail`.

# The value of `expr`, which reads a file with the Rust side, once the warnings
# of the read, recorded in `read_warnings`, are raised, or the error if it
# failed. `read` is a list of
# - `path`, `catalog_file`: the file and its SAS catalog as the user passed them,
# - `file`, `format`, `encoding`: what the Rust side is given,
# - `col_select`, `missing_codes`: the columns asked for, not for metadata,
# - `call`: the function the user called.
run_read <- function(expr, read_warnings, read) {
  result <- rlang::try_fetch(expr, error = identity)
  warn_read(
    read_warnings$take(),
    read$path,
    read$format,
    read$catalog_file,
    call = read$call
  )
  if (inherits(result, "error")) {
    # Not of ferry, but of R: it is out of memory.
    cli::cli_abort(
      "Can't read {.file {read$path}}.",
      class = "ferry_error",
      parent = result,
      call = read$call
    )
  }
  if (!is.null(result$failure)) {
    abort_read(result$failure, read)
  }
  result
}

# Raise the `failure` of a read: a list of its `id`, `details` (a named
# character vector), `in_catalog` (whether it is about the SAS catalog) and
# `text`.
abort_read <- function(failure, read) {
  if (failure$in_catalog) {
    read$path <- read$catalog_file
    read$format <- "sas_catalog"
  }
  abort <- switch(
    failure$id,
    truncated = abort_truncated,
    wrong_format = abort_wrong_format,
    unsupported_version = abort_unsupported_version,
    damaged = abort_damaged,
    unknown_column = abort_unknown_column,
    repeated_column = abort_repeated_column,
    no_missing_codes = abort_no_missing_codes,
    missing_codes_name = abort_missing_codes_name,
    too_many_rows = abort_too_many_rows,
    text_too_long = abort_text_too_long,
    system = abort_system,
    abort_bug
  )
  abort(failure, read)
}

read_error_class <- function(id) {
  c(paste0("ferry_error_", id), "ferry_error")
}

# What a file read as each format should be.
format_files <- c(
  sas = "a SAS data file",
  sas_catalog = "a SAS format catalog",
  xpt = "a SAS transport file",
  stata = "a Stata data file",
  spss = "an SPSS data file",
  por = "an SPSS portable file"
)

# Each `abort_*()` function below takes the failure of its kind and the `read`
# of `run_read()`.

# The file ends too early.
abort_truncated <- function(failure, read) {
  rows <- failure$details["recorded_rows"]
  cli::cli_abort(
    c(
      if (is.na(rows)) {
        "{.file {read$path}} ends too early."
      } else {
        "{.file {read$path}} has fewer rows than the
         {count_text(as.numeric(rows))} it should have."
      },
      "i" = "It may be damaged, or not have been copied or downloaded completely."
    ),
    class = read_error_class("truncated"),
    detail = failure$text,
    call = read$call
  )
}

# The file isn't of the format it was read as.
abort_wrong_format <- function(failure, read) {
  cli::cli_abort(
    c(
      "{.file {read$path}} isn't {format_files[[read$format]]}.",
      "i" = "It may have the wrong extension, or be damaged."
    ),
    class = read_error_class("wrong_format"),
    detail = failure$text,
    call = read$call
  )
}

# The file is of a version of its format that can't be read, which only
# Stata files have.
abort_unsupported_version <- function(failure, read) {
  version <- failure$details[["version"]]
  cli::cli_abort(
    c(
      "{.file {read$path}} is in version {version} of Stata's file format, which
       {.pkg ferry} can't read.",
      "i" = "In Stata, {.code saveold} saves data in an older version."
    ),
    class = read_error_class("unsupported_version"),
    detail = failure$text,
    call = read$call
  )
}

# The file has something that it shouldn't have, or that isn't supported.
abort_damaged <- function(failure, read) {
  cli::cli_abort(
    c(
      "{.file {read$path}} is damaged, or isn't a valid
       {sub('^an? ', '', format_files[[read$format]])}.",
      "i" = "If other software can read it, please report this at
             {.url {issues_url}}, with {.code rlang::last_error()$detail}."
    ),
    class = read_error_class("damaged"),
    detail = failure$text,
    call = read$call
  )
}

# The user asks for columns that the file doesn't have.
abort_unknown_column <- function(failure, read) {
  names <- column_names(read)
  for (arg in c("col_select", "missing_codes")) {
    asked <- read[[arg]]
    unknown <- if (is.character(asked)) setdiff(asked, names)
    if (length(unknown) > 0L) {
      break
    }
  }
  # haven's readers have other arguments second.
  meant_arg <- if (length(asked) == 1L) {
    if (
      read$format == "sas" && grepl("[.]sas7bcat$", asked, ignore.case = TRUE)
    ) {
      "catalog_file"
    } else if (
      read$format == "stata" && !is.na(readstat_encoding_name(asked))
    ) {
      "encoding"
    }
  }
  similar <- similar_names(unknown, names)
  cli::cli_abort(
    c(
      "{.arg {arg}} names {cli::qty(unknown)}{?a column/columns} that
       {?isn't/aren't} in {.file {read$path}}: {.val {unknown}}.",
      "i" = if (!is.null(meant_arg)) {
        "Did you mean {.code {meant_arg} = {.str {asked}}}?"
      } else if (length(similar) > 0L) {
        "Did you mean {.val {similar}}?"
      } else if (length(names) > 0L) {
        "The file has {length(names)} column{?s}:
         {.val {cli::cli_vec(names, list('vec-trunc' = 5))}}."
      } else {
        "The file has no columns."
      }
    ),
    class = read_error_class("unknown_column"),
    detail = failure$text,
    call = read$call
  )
}

# The names of the columns of the file.
column_names <- function(read) {
  meta <- readstat_metadata(
    read$file,
    read$format,
    ReadWarnings$new(),
    NULL,
    read$encoding
  )
  meta$variables$name
}

# The one of `names` most like each of `x`, for those that have one: a typo or
# two away, whatever the case of their letters.
similar_names <- function(x, names) {
  if (length(names) == 0L) {
    return(NULL)
  }
  similar <- lapply(x, function(name) {
    distances <- utils::adist(name, names, ignore.case = TRUE)[1, ]
    closest <- which.min(distances)
    names[closest[distances[closest] <= min(2, nchar(name) / 3)]]
  })
  unique(unlist(similar))
}

# The user asks for a column whose name the file has more than once.
abort_repeated_column <- function(failure, read) {
  column <- failure$details[["column"]]
  cli::cli_abort(
    c(
      "{.file {read$path}} has more than one column named {.val {column}}.",
      "i" = "Use {.arg col_select} to read other columns."
    ),
    class = read_error_class("repeated_column"),
    detail = failure$text,
    call = read$call
  )
}

# The user asks for the missing codes of a column that can't have any.
abort_no_missing_codes <- function(failure, read) {
  column <- failure$details[["column"]]
  cli::cli_abort(
    c(
      "{.arg missing_codes} names a column that can't have codes of missing
       values: {.val {column}}.",
      "i" = if (read$format == "spss") {
        "Only columns with user-defined missing values can."
      } else {
        "Only numeric columns can."
      }
    ),
    class = read_error_class("no_missing_codes"),
    detail = failure$text,
    call = read$call
  )
}

# The file has a column named like the one that would be added.
abort_missing_codes_name <- function(failure, read) {
  column <- failure$details[["column"]]
  codes_name <- failure$details[["codes_name"]]
  cli::cli_abort(
    c(
      "{.arg missing_codes} can't add a column {.val {codes_name}} for
       {.val {column}}: {.file {read$path}} already has one of that name.",
      "i" = "Name the columns to add codes for, without {.val {column}}."
    ),
    class = read_error_class("missing_codes_name"),
    detail = failure$text,
    call = read$call
  )
}

# The file has more rows than an R data frame can have.
abort_too_many_rows <- function(failure, read) {
  rows <- count_text(as.numeric(failure$details[["rows"]]))
  cli::cli_abort(
    c(
      "{.file {read$path}} has {rows} rows, more than a data frame can have.",
      "i" = "Use {.arg skip} and {.arg n_max} to read some of them."
    ),
    class = read_error_class("too_many_rows"),
    detail = failure$text,
    call = read$call
  )
}

# The file has a text that is too long for R.
abort_text_too_long <- function(failure, read) {
  cli::cli_abort(
    c(
      "{.file {read$path}} has a text of 2 GB or more, which R can't hold.",
      "i" = "Use {.arg col_select} to read other columns."
    ),
    class = read_error_class("text_too_long"),
    detail = failure$text,
    call = read$call
  )
}

# The operating system couldn't read the file.
abort_system <- function(failure, read) {
  reason <- sub(" \\(os error [0-9]+\\)$", "", failure$details[["reason"]])
  cli::cli_abort(
    c(
      "The operating system can't read {.file {read$path}}.",
      "x" = "{reason}"
    ),
    class = read_error_class("system"),
    detail = failure$text,
    call = read$call
  )
}

# Something went wrong that no file should cause.
abort_bug <- function(failure, read) {
  cli::cli_abort(
    c(
      "Can't read {.file {read$path}} because of a bug in {.pkg ferry}.",
      "i" = "Please report it at {.url {issues_url}}, with
             {.code rlang::last_error()$detail}."
    ),
    class = read_error_class("bug"),
    detail = failure$text,
    call = read$call
  )
}

issues_url <- "https://github.com/Yousa-Mirage/ferry/issues"
