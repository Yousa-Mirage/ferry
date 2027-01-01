# The warnings of a read. The Rust side records the problems it works around
# while it decodes (on worker threads, where R can't be called), and
# `read_impl()` and `metadata_impl()` raise them here once the file is read: one
# warning per kind of problem, of class `ferry_warning_<kind>` and
# `ferry_warning`.

# Raise the warnings in `reports` (from `ReadWarnings$take()`: a list per
# report of a kind with `id`, `count`, `locations` and `details`, in the order
# to raise them) for the file the user passed as `path`, read as `format`,
# with the SAS catalog the user passed as `catalog_file`.
warn_read <- function(
  reports,
  path,
  format,
  catalog_file = NULL,
  call = rlang::caller_env()
) {
  ids <- vapply(reports, \(report) report$id, character(1))
  read <- list(
    path = path,
    format = format,
    catalog_file = catalog_file,
    call = call
  )
  for (id in unique(ids)) {
    warn <- switch(
      id,
      unsupported_encoding = warn_unsupported_encoding,
      column_text_out_of_range = warn_column_text_out_of_range,
      unreadable_catalog_blocks = warn_unreadable_catalog_blocks,
      corrupt_row_length = warn_corrupt_row_length,
      invalid_text = warn_invalid_text,
      cut_off_text = warn_cut_off_text,
      text_after_nul = warn_text_after_nul,
      missing_long_text = warn_missing_long_text,
      date_fraction = warn_date_fraction,
      cli::cli_abort("Unknown read warning {.val {id}}.", .internal = TRUE)
    )
    warn(reports[ids == id], read)
  }
}

# Each `warn_*()` function below takes the reports of its kind and the `read`
# of `warn_read()`.

# A file whose encoding can't be decoded, so its text was decoded as another. A
# SAS file has a code, and a name if it is one of SAS's, an SPSS file either a
# name or the code of a code page. There is a report for the file, one for its SAS
# catalog, or both.
warn_unsupported_encoding <- function(reports, read) {
  for (report in reports) {
    warn_unsupported_encoding_of(report$details, read)
  }
}

warn_unsupported_encoding_of <- function(details, read) {
  path <- if (is.na(details["in_catalog"])) read$path else read$catalog_file
  code <- details["code"]
  name <- details["name"]
  decoded_as <- details[["decoded_as"]]

  cli::cli_warn(
    c(
      if (read$format != "sas") {
        encoding <- if (is.na(name)) "code page {code}" else "encoding {name}"
        paste0(
          "{.file {path}} is in the ",
          encoding,
          ", which {.pkg ferry} can't decode."
        )
      } else if (is.na(name)) {
        "{.file {path}} records an unknown SAS encoding (code {code})."
      } else {
        "{.file {path}} is in the SAS encoding {name} (code {code}),
         which can't be decoded exactly."
      },
      "i" = "Its text was decoded as {decoded_as} instead, so text other than
             ASCII may be wrong."
    ),
    class = read_warning_class("unsupported_encoding"),
    call = read$call
  )
}

# Column names, formats or labels of a SAS file that point past its column
# text, first at columns `locations`.
warn_column_text_out_of_range <- function(reports, read) {
  report <- reports[[1]]
  count <- report$count
  columns <- report$locations

  where <- if (length(columns) == max_shown) {
    "First in {locations_text('column', max_shown, columns)}."
  } else if (length(columns) > 0) {
    "In {locations_text('column', length(columns), columns)}."
  }

  cli::cli_warn(
    c(
      "{count_text(count)}{cli::qty(count)} column name{?s}, format{?s} or
       label{?s} of {.file {read$path}} {cli::qty(count)}point{?s/} past the
       file's column text.",
      "i" = "{cli::qty(count)}{?It was/They were} read from the last block of
             column text, so {?it/they} may be wrong.",
      "i" = where
    ),
    class = read_warning_class("column_text_out_of_range"),
    call = read$call
  )
}

# Blocks of a SAS catalog that couldn't be read in full.
warn_unreadable_catalog_blocks <- function(reports, read) {
  count <- reports[[1]]$count
  cli::cli_warn(
    c(
      "{count_text(count)}{cli::qty(count)} block{?s} of the SAS catalog
       {.file {read$catalog_file}} {cli::qty(count)}couldn't be read in full.",
      "i" = "{cli::qty(count)}Value labels in {?it/them} may be missing, so
             some values may have no label."
    ),
    class = read_warning_class("unreadable_catalog_blocks"),
    call = read$call
  )
}

# Compressed SAS rows recording a length longer than a row, first at rows
# `locations` of the file.
warn_corrupt_row_length <- function(reports, read) {
  report <- reports[[1]]
  count <- report$count

  cli::cli_warn(
    c(
      "{count_text(count)}{cli::qty(count)} compressed row{?s} of
       {.file {read$path}} {cli::qty(count)}record{?s/} a length longer than
       a row.",
      "i" = "{cli::qty(count)}{?It was/They were} read up to the end of the row,
             but {?its/their} values may be wrong.",
      "i" = "In {locations_text('row', count, report$locations)} of the file."
    ),
    class = read_warning_class("corrupt_row_length"),
    call = read$call
  )
}

# Text values with bytes that aren't valid in the file's encoding: a report
# per column, in file order.
warn_invalid_text <- function(reports, read) {
  columns <- report_columns(reports)
  encoding <- reports[[1]]$details[["encoding"]]
  count <- columns$count

  cli::cli_warn(
    c(
      "{count_text(count)}{cli::qty(count)} text value{?s} of
       {.file {read$path}} {cli::qty(count)}{?has/have} bytes that aren't
       valid {encoding}.",
      "i" = "Each invalid sequence was read as the replacement character
             U+FFFD.",
      "i" = "{columns$where}",
      "i" = "{other_encoding_hint(encoding)}"
    ),
    class = read_warning_class("invalid_text"),
    call = read$call
  )
}

# Text values that end inside a character of more than one byte: a report per
# column, in file order.
warn_cut_off_text <- function(reports, read) {
  columns <- report_columns(reports)
  encoding <- reports[[1]]$details[["encoding"]]
  count <- columns$count

  cli::cli_warn(
    c(
      "{count_text(count)}{cli::qty(count)} text value{?s} of
       {.file {read$path}} {cli::qty(count)}end{?s/} in an incomplete character,
       which was dropped.",
      "i" = "{columns$where}",
      "i" = "{other_encoding_hint(encoding)}"
    ),
    class = read_warning_class("cut_off_text"),
    call = read$call
  )
}

# What to do if text is flawed as it isn't in `encoding`.
other_encoding_hint <- function(encoding) {
  cli::format_inline(
    "If the file isn't in {encoding}, set {.arg encoding} to the encoding it's
     in."
  )
}

# Text values with a NUL that isn't at their end, which an R string can't hold:
# a report per column, in file order.
warn_text_after_nul <- function(reports, read) {
  columns <- report_columns(reports)
  count <- columns$count

  cli::cli_warn(
    c(
      "{count_text(count)}{cli::qty(count)} text value{?s} of
       {.file {read$path}} {cli::qty(count)}{?has/have} a NUL byte, which text
       in R can't hold.",
      "i" = "{cli::qty(count)}{?It was/They were} read up to that byte, as
             {.pkg haven} does.",
      "i" = "{columns$where}"
    ),
    class = read_warning_class("text_after_nul"),
    call = read$call
  )
}

# Stata strLs that aren't in the file: a report per column, in file order.
warn_missing_long_text <- function(reports, read) {
  columns <- report_columns(reports)
  count <- columns$count

  cli::cli_warn(
    c(
      "{count_text(count)}{cli::qty(count)} long string{?s} (strL) of
       {.file {read$path}} {cli::qty(count)}{?isn't/aren't} in the file, which
       may be damaged.",
      "i" = "{cli::qty(count)}{?It is/They are} {.code NA}.",
      "i" = "{columns$where}"
    ),
    class = read_warning_class("missing_long_text"),
    call = read$call
  )
}

# Dates with a fraction of a day, or of a month etc. in Stata, which is left out:
# a report per column, in file order.
warn_date_fraction <- function(reports, read) {
  columns <- report_columns(reports)
  count <- columns$count

  cli::cli_warn(
    c(
      "{count_text(count)}{cli::qty(count)} date{?s} of {.file {read$path}}
       {cli::qty(count)}{?has/have} a fraction, such as half a day, which was
       dropped.",
      "i" = "Use {.code convert_dates = FALSE} to read dates and times as the
             numbers in the file.",
      "i" = "{columns$where}"
    ),
    class = read_warning_class("date_fraction"),
    call = read$call
  )
}

# Times that Arrow has no value for, as `reports` of the number in each column
# they are in. Not raised by `warn_read()`, as the parser can read them.
warn_times_out_of_range <- function(reports, read) {
  columns <- report_columns(reports)
  count <- columns$count

  cli::cli_warn(
    c(
      "{count_text(count)}{cli::qty(count)} date{?s} or time{?s} of
       {.file {read$path}} {cli::qty(count)}{?is/are} outside the range of
       {?its/their} Arrow type.",
      "i" = "{cli::qty(count)}{?It is/They are} null. A time of day can only be
             from 0 to 24 hours.",
      "i" = "{columns$where}",
      "i" = "{.fn ferry::read_data} reads {cli::qty(count)}{?it/them} as
             {?it is/they are}."
    ),
    class = read_warning_class("times_out_of_range"),
    call = read$call
  )
}

# The `count` of values in all of `reports`, one per column, and `where` they
# are: a sentence with the first columns.
report_columns <- function(reports) {
  counts <- vapply(reports, \(report) report$count, numeric(1))
  names <- vapply(reports, \(report) report$details[["name"]], character(1))

  shown <- utils::head(seq_along(names), max_shown)
  columns <- vapply(
    shown,
    \(i) {
      n <- counts[[i]]
      cli::format_inline(
        "{.var {names[[i]]}} ({count_text(n)}{cli::qty(n)} value{?s})"
      )
    },
    character(1)
  )
  more <- length(names) - length(shown)
  if (more > 0) {
    columns <- c(columns, paste(count_text(more), "more"))
  }
  where <- cli::format_inline(
    "In {cli::qty(length(names))}column{?s} {cli::ansi_collapse(columns)}."
  )
  list(count = sum(counts), where = where)
}

read_warning_class <- function(id) {
  c(paste0("ferry_warning_", id), "ferry_warning")
}

# The places a warning lists; the rest are counted.
max_shown <- 5

# A count as text, without scientific notation: the counts come from Rust as
# doubles. cli pluralizes by the last value in a message, so follow this text
# with `cli::qty(count)`.
count_text <- function(count) {
  format(count, scientific = FALSE, big.mark = ",")
}

# Where a problem happened `count` times, the first at `locations`, e.g.
# "rows 3, 7, and 12" or "rows 1, 2, 3, 4, 5, and 20 more".
locations_text <- function(what, count, locations) {
  places <- format(locations, scientific = FALSE, trim = TRUE)
  more <- count - length(locations)
  if (more > 0) {
    places <- c(places, paste(count_text(more), "more"))
  }
  paste(
    if (count == 1) what else paste0(what, "s"),
    cli::ansi_collapse(places)
  )
}
