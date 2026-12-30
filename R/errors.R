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

# What a file read as each format should be.
file_kinds <- c(
  sas = "SAS data file",
  sas_catalog = "SAS format catalog",
  xpt = "SAS transport file",
  stata = "Stata data file",
  spss = "SPSS data file",
  por = "SPSS portable file"
)

incomplete_hint <- "It may be damaged, or not have been copied or downloaded completely."

# The messages of the errors by their kind, with the values of `abort_read()`.
read_errors <- list(
  truncated = c(
    "{.file {path}} ends too early.",
    "i" = incomplete_hint
  ),
  # `truncated` too, if the file records how many rows it should have.
  missing_rows = c(
    "{.file {path}} has fewer rows than the {recorded_rows} it should have.",
    "i" = incomplete_hint
  ),
  wrong_format = c(
    "{.file {path}} isn't {a_file_kind}.",
    "i" = "It may have the wrong extension, or be damaged."
  ),
  # Only Stata files have versions that aren't known.
  unsupported_version = c(
    "{.file {path}} is in version {version} of Stata's file format, which
     {.pkg ferry} can't read.",
    "i" = "In Stata, {.code saveold} saves data in an older version."
  ),
  # Or it has something that isn't supported.
  damaged = c(
    "{.file {path}} is damaged, or isn't a valid {file_kind}.",
    "i" = "If other software can read it, please report this at
           {.url {issues_url}}, with {.code rlang::last_error()$detail}."
  ),
  # With a hint of `unknown_column_values()`.
  unknown_column = c(
    "{.arg {arg}} names {cli::qty(unknown)}{?a column/columns} that
     {?isn't/aren't} in {.file {path}}: {.val {unknown}}."
  ),
  repeated_column = c(
    "{.file {path}} has more than one column named {.val {column}}.",
    "i" = "Use {.arg col_select} to read other columns."
  ),
  no_missing_codes = c(
    "{.arg missing_codes} names a column that can't have codes of missing
     values: {.val {column}}.",
    "i" = "Only {columns_with_codes} can."
  ),
  missing_codes_name = c(
    "{.arg missing_codes} can't add a column {.val {codes_name}} for
     {.val {column}}: {.file {path}} already has one of that name.",
    "i" = "Name the columns to add codes for, without {.val {column}}."
  ),
  too_many_rows = c(
    "{.file {path}} has {rows} rows, more than a data frame can have.",
    "i" = "Use {.arg skip} and {.arg n_max} to read some of them."
  ),
  text_too_long = c(
    "{.file {path}} has a text of 2 GB or more, which R can't hold.",
    "i" = "Use {.arg col_select} to read other columns."
  ),
  # The operating system couldn't read it.
  system = c(
    "The operating system can't read {.file {path}}.",
    "x" = "{reason}"
  ),
  bug = c(
    "Can't read {.file {path}} because of a bug in {.pkg ferry}.",
    "i" = "Please report it at {.url {issues_url}}, with
           {.code rlang::last_error()$detail}."
  )
)

issues_url <- "https://github.com/Yousa-Mirage/ferry/issues"

# Raise the `failure` of a read: a list of its `id`, `details` (a named
# character vector), `in_catalog` (whether it is about the SAS catalog) and
# `text`.
abort_read <- function(failure, read) {
  id <- failure$id
  details <- as.list(failure$details)
  format <- if (failure$in_catalog) "sas_catalog" else read$format
  file_kind <- file_kinds[[format]]

  message <- if (!is.null(details$recorded_rows)) {
    read_errors$missing_rows
  } else if (id %in% names(read_errors)) {
    read_errors[[id]]
  } else {
    read_errors$bug
  }
  for (count in intersect(c("recorded_rows", "rows"), names(details))) {
    details[[count]] <- count_text(as.numeric(details[[count]]))
  }
  if (id == "unknown_column") {
    details <- unknown_column_values(read)
    message <- c(message, "i" = details$hint)
  }
  if (id == "system") {
    details$reason <- sub(" \\(os error [0-9]+\\)$", "", details$reason)
  }

  values <- list(
    path = if (failure$in_catalog) read$catalog_file else read$path,
    file_kind = file_kind,
    a_file_kind = paste(
      if (startsWith(file_kind, "SPSS")) "an" else "a",
      file_kind
    ),
    columns_with_codes = if (format == "spss") {
      "columns with user-defined missing values"
    } else {
      "numeric columns"
    },
    issues_url = issues_url
  )
  cli::cli_abort(
    message,
    class = c(paste0("ferry_error_", id), "ferry_error"),
    detail = failure$text,
    call = read$call,
    .envir = rlang::new_environment(c(values, details), rlang::current_env())
  )
}

# The values of the message about columns that the user asks for but the file
# doesn't have, and the `hint` to add to it.
unknown_column_values <- function(read) {
  names <- column_names(read)
  for (arg in c("col_select", "missing_codes")) {
    asked <- read[[arg]]
    unknown <- if (is.character(asked)) setdiff(asked, names)
    if (length(unknown) > 0L) {
      break
    }
  }
  similar <- similar_names(unknown, names)
  meant_arg <- meant_argument(asked, read$format)
  list(
    arg = arg,
    unknown = unknown,
    asked = asked,
    similar = similar,
    meant_arg = meant_arg,
    n_columns = length(names),
    columns = cli::cli_vec(names, list("vec-trunc" = 5)),
    hint = if (!is.null(meant_arg)) {
      "Did you mean {.code {meant_arg} = {.str {asked}}}?"
    } else if (length(similar) > 0L) {
      "Did you mean {.val {similar}}?"
    } else if (length(names) > 0L) {
      "The file has {n_columns} column{?s}: {.val {columns}}."
    } else {
      "The file has no columns."
    }
  )
}

# The argument that `x`, given as columns, may have been meant for, or NULL:
# haven's readers have others second.
meant_argument <- function(x, format) {
  if (length(x) != 1L) {
    return(NULL)
  }
  if (format == "sas" && grepl("[.]sas7bcat$", x, ignore.case = TRUE)) {
    "catalog_file"
  } else if (format == "stata" && !is.na(readstat_encoding_name(x))) {
    "encoding"
  }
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
