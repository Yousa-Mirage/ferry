# ReadStat's own test cases: files its writer wrote, and what its tests expect
# in them (see files/README.md). A case is one test of its suite, written in
# several `formats`.

# The files of ReadStat's tests in the formats ferry reads as data: a list with
# an element per file, with its `path`, `ext`, ReadStat's name for its `format`
# (e.g. "dta118") and its `case`. The files of ReadStat's `resources`, which its
# tests expect nothing in particular of, aren't among them.
readstat_files <- function() {
  dir <- readstat_dir()
  files <- lapply(readstat_cases(), function(case) {
    lapply(case$files, function(file) {
      list(
        path = file.path(dir, file$file),
        ext = tools::file_ext(file$file),
        format = file$format,
        case = case
      )
    })
  })
  files <- unlist(files, recursive = FALSE)
  Filter(\(file) nzchar(file$ext) && file$ext != "sas7bcat", files)
}

# The files of ReadStat's `resources` directory, which other software wrote.
readstat_resources <- function() {
  resources <- vapply(readstat_cases(), `[[`, character(1), "resource")
  file.path(readstat_dir(), resources[nzchar(resources)])
}

readstat_cases <- function() {
  readRDS(test_file("readstat", "cases.rds"))
}

# The directory of ReadStat's test files, extracted once per test process.
readstat_dir <- function() {
  dir <- file.path(tempdir(), "readstat-files")
  if (!dir.exists(dir)) {
    archive <- normalizePath(test_file("readstat", "files.tar.xz"))
    utils::untar(archive, exdir = dir, tar = "internal")
  }
  dir
}

# The values ReadStat's tests expect in a column, as R vectors: missing values
# (special ones too) as NA.
readstat_values <- function(column) {
  kinds <- vapply(column$values, `[[`, character(1), 1L)
  text <- vapply(column$values, \(v) v[[2L]] %||% NA_character_, character(1))
  text[kinds %in% c("missing", "tagged")] <- NA
  if (column$type %in% c("string", "string_ref")) text else as.numeric(text)
}

# `f()` of each of `files`, named by the files' names, so that a test of many
# files says which of them it fails for.
by_file <- function(files, f) {
  names(files) <- vapply(files, \(file) basename(file$path), character(1))
  lapply(files, f)
}

# Field `field` of the columns a case has, "" as NA.
column_field <- function(case, field) {
  values <- vapply(case$columns, \(x) as.character(x[[field]]), character(1))
  values[!nzchar(values)] <- NA
  values
}

is_spss_file <- function(file) {
  file$ext %in% c("sav", "zsav", "por")
}

# A value of ReadStat's tests (of a label, or an end of a range) in R:
# special missing values as text, like ".a", and "." for the plain one.
readstat_value <- function(value) {
  switch(
    value[[1L]],
    string = value[[2L]],
    number = as.numeric(value[[2L]]),
    tagged = paste0(".", value[[2L]]),
    "."
  )
}

# The value labels a case gives its columns, a list with an element per labelled
# column: those of missing values if `missing`, or those of others.
readstat_labels <- function(case, missing = FALSE) {
  sets <- case$label_sets
  names(sets) <- vapply(sets, `[[`, character(1), "name")
  sets <- lapply(sets[column_field(case, "label_set")], function(set) {
    special <- \(x) x$value[[1L]] %in% c("tagged", "missing")
    labels <- Filter(\(x) special(x) == missing, set$labels)
    values <- lapply(labels, \(x) readstat_value(x$value))
    names(values) <- vapply(labels, `[[`, character(1), "label")
    unlist(values)
  })
  names(sets) <- column_field(case, "name")
  Filter(length, sets)
}

# The user-defined missing values a case gives its SPSS columns: the ranges if
# `ranges`, or the single values.
readstat_missing_values <- function(case, ranges = FALSE) {
  values <- lapply(case$columns, function(column) {
    ends <- lapply(column$missing_ranges, \(x) lapply(x, readstat_value))
    is_range <- vapply(ends, \(x) !identical(x[[1L]], x[[2L]]), logical(1))
    if (ranges) {
      unlist(ends[is_range])
    } else {
      unlist(lapply(ends[!is_range], `[[`, 1L))
    }
  })
  names(values) <- column_field(case, "name")
  Filter(length, values)
}

# The numbers (or text) a file holds for column `x` of a data frame ferry read
# from it: the opposite of what a reader does to dates and times.
stored_numbers <- function(x, ext) {
  spss <- ext %in% c("sav", "zsav", "por")
  epoch <- as.numeric(as.Date(if (spss) "1582-10-14" else "1960-01-01"))
  if (inherits(x, "Date")) {
    (as.numeric(x) - epoch) * (if (spss) 86400 else 1)
  } else if (inherits(x, "POSIXct")) {
    (as.numeric(x) - epoch * 86400) * (if (ext == "dta") 1000 else 1)
  } else if (inherits(x, "difftime")) {
    as.numeric(x, units = "secs")
  } else if (is.numeric(x)) {
    as.numeric(x)
  } else {
    as.vector(x)
  }
}
