# Compare what ferry reads with what it read at an earlier revision, from every
# test file, with many combinations of options: after a change that shouldn't
# change any result, such as one that makes a decoder faster.
#
# Usage, from the package root (the fixtures have to be there, see
# tools/download-fixtures.R):
#   Rscript tools/checks/compare-reads.R [revision]
#
# `revision` is git's name for it, by default origin/main, what is pushed. It
# is compared with the working copy: data (with its attributes), metadata,
# warnings and errors.

source("tools/checks/install.R")
source("tests/testthat/helper-files.R")
source("tests/testthat/helper-fixtures.R")
source("tests/testthat/helper-readstat.R")

args <- commandArgs(trailingOnly = TRUE)
revision <- if (length(args) >= 1L) args[[1L]] else "origin/main"
n_sessions <- 4L

# Read each of `files` in many ways. Returns a list with an element per file: a
# list with an element per way, which describes what was read, its warnings
# included, as a named character vector.
read_all <- function(files) {
  describe <- function(expr) {
    raised <- new.env()
    message_of <- function(condition) {
      cli::ansi_strip(rlang::cnd_message(condition, inherit = TRUE))
    }
    value <- tryCatch(
      withCallingHandlers(expr, warning = function(w) {
        raised$warnings <- c(raised$warnings, message_of(w))
        invokeRestart("muffleWarning")
      }),
      error = identity
    )
    value <- if (inherits(value, "error")) {
      c(error = message_of(value))
    } else if (is.data.frame(value)) {
      columns <- vapply(as.list(value), rlang::hash, character(1))
      names(columns) <- sprintf("column %s", names(value))
      c(rows = nrow(value), columns, names = rlang::hash(names(value)))
    } else {
      # Not its class, which had another name in earlier revisions.
      c(metadata = rlang::hash(unclass(value)))
    }
    c(value, warnings = paste(raised$warnings, collapse = "\n"))
  }

  read_one <- function(path) {
    # The function for the format, as `read_data()` had another name in earlier
    # revisions.
    format <- switch(
      tolower(tools::file_ext(path)),
      dta = "dta",
      sas7bdat = "sas",
      sav = ,
      zsav = "sav",
      por = "por",
      "xpt"
    )
    reader <- getExportedValue("ferry", paste0("read_", format))
    metadata_reader <- getExportedValue(
      "ferry",
      paste0("read_", format, "_metadata")
    )
    read <- function(...) describe(reader(path, ...))
    metadata <- function(...) describe(metadata_reader(path, ...))
    reads <- list(
      default = read(),
      codes = read(value_labels = FALSE),
      `1 thread, empty strings` = read(threads = 1, empty_as_na = FALSE),
      slice = read(skip = 3, n_max = 1500),
      metadata = metadata()
    )
    if (format %in% c("dta", "sas", "sav")) {
      reads$`missing codes` <- read(missing_codes = TRUE)
      reads$`codes, missing codes` <-
        read(missing_codes = TRUE, value_labels = FALSE)
    }
    if (format %in% c("sav", "por")) {
      reads$`user-defined missing values` <- read(user_na = TRUE)
    }
    columns <- grep("^column ", names(reads$default), value = TRUE)
    columns <- rev(sub("^column ", "", columns))
    if (length(columns) > 1L) {
      reads$`last columns` <- read(
        col_select = utils::head(columns, 3L),
        skip = 1
      )
    }
    catalogs <- list.files(dirname(path), "[.]sas7bcat$", full.names = TRUE)
    if (format == "sas" && length(catalogs) > 0L) {
      reads$catalog <- read(catalog_file = catalogs[[1L]])
      reads$`catalog's metadata` <- metadata(catalog_file = catalogs[[1L]])
    }
    reads
  }

  stats::setNames(lapply(files, read_one), files)
}

files <- list.files(
  c(fixture(), test_file("haven"), readstat_dir()),
  pattern = "[.](dta|sas7bdat|sav|zsav|por|xpt[58]?)$",
  recursive = TRUE,
  full.names = TRUE,
  ignore.case = TRUE
)
files <- normalizePath(files)
# Each session gets some of the large ones.
files <- files[order(file.size(files), decreasing = TRUE)]
shards <- split(files, seq_along(files) %% n_sessions)

libraries <- install_ferry(revision)
message("Reading ", length(files), " files")
read_with <- function(library) {
  lapply(unname(shards), \(files) in_background(library, read_all, files))
}
sessions <- lapply(libraries, read_with)
reads <- lapply(sessions, function(sessions) {
  unlist(
    lapply(sessions, \(session) {
      session$wait()
      session$get_result()
    }),
    recursive = FALSE
  )
})
old <- reads[[1L]]
new <- reads[[2L]]

# What differs, a line per file and way to read it.
show <- function(x) if (is.na(x)) "nothing" else encodeString(x, quote = "\"")
root <- paste0(normalizePath("."), "/")
n_reads <- 0L
n_different <- 0L
for (file in files) {
  for (way in union(names(old[[file]]), names(new[[file]]))) {
    n_reads <- n_reads + 1L
    before <- old[[file]][[way]]
    after <- new[[file]][[way]]
    if (identical(before, after)) {
      next
    }
    n_different <- n_different + 1L
    parts <- union(names(before), names(after))
    parts <- Filter(\(x) !identical(before[x], after[x]), parts)
    cat(sub(root, "", file, fixed = TRUE), " (", way, "): ", sep = "")
    cat(toString(utils::head(parts, 5L)))
    cat(if (length(parts) > 5L) sprintf(" and %d more", length(parts) - 5L))
    cat("\n")
    for (part in intersect(c("error", "warnings", "rows"), parts)) {
      cat("  ", part, ": ", show(before[part]), "\n", sep = "")
      cat("  -> ", show(after[part]), "\n", sep = "")
    }
  }
}
cat(sprintf(
  "%d of %d reads of %d files differ from %s.\n",
  n_different,
  n_reads,
  length(files),
  revision
))
