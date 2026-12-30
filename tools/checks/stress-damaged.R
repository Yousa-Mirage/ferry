# Read files damaged at random for a while: each must be read or be an error. Any
# crash of R, panic or other error that means a bug is reported with the file
# that causes it. tests/testthat/test-damaged.R does this for fewer files, always
# damaged in the same way; run this after a change to a parser.
#
# Usage, from the package root:
#   Rscript tools/checks/stress-damaged.R [seconds] [extensions] [seed]
#
# `seconds` is how long to read, by default 30, `extensions` which files, all by
# default (e.g. "sav,zsav"), and `seed` the seed of an earlier run to repeat it:
# it damages the same files in the same way.

source("tools/checks/install.R")
source("tests/testthat/helper-files.R")
source("tests/testthat/helper-readstat.R")

args <- commandArgs(trailingOnly = TRUE)
seconds <- if (length(args) >= 1L) as.numeric(args[[1L]]) else 30
extensions <- c("dta", "sas7bdat", "sav", "zsav", "xpt", "por")
if (length(args) >= 2L) {
  extensions <- strsplit(args[[2L]], ",", fixed = TRUE)[[1L]]
}
seed <- if (length(args) >= 3L) args[[3L]] else sample.int(1e6L, 1L)
n_sessions <- 3L

# Damage and read copies of `files` for `seconds`. Before it is read, each is
# written to `current`, where it is still if R crashes; those that show a bug
# are kept, with that as the start of their names.
read_damaged <- function(files, seconds, seed, current) {
  set.seed(seed)
  # A few bytes replaced, by zeros or others, or the file cut off.
  damage <- function(bytes) {
    if (length(bytes) == 0L) {
      return(bytes)
    }
    at <- sample.int(length(bytes), min(sample.int(4L, 1L), length(bytes)))
    zeros <- stats::runif(1) < 0.5
    bytes[at] <- as.raw(if (zeros) 0L else sample(0:255, length(at), TRUE))
    if (stats::runif(1) < 0.1) {
      bytes <- bytes[seq_len(sample.int(length(bytes), 1L))]
    }
    bytes
  }
  # The kinds of errors that a damaged file may be; any other is a bug.
  known <- paste0(
    "ferry_error_",
    c(
      "damaged",
      "truncated",
      "wrong_format",
      "unsupported_version",
      "repeated_column"
    )
  )
  # NA if it works, "" if it is an error it may be, else what it says.
  error_of <- function(expr) {
    tryCatch(
      {
        suppressWarnings(expr)
        NA_character_
      },
      error = function(e) {
        if (inherits(e, known)) {
          return("")
        }
        paste(c(class(e)[[1L]], conditionMessage(e), e$detail), collapse = ": ")
      }
    )
  }

  end <- Sys.time() + seconds
  n <- c(files = 0L, read = 0L)
  bugs <- character()
  while (Sys.time() < end) {
    file <- sample(files, 1L)
    path <- paste0(current, ".", tools::file_ext(file))
    writeBin(damage(readBin(file, "raw", file.size(file))), path)
    labels <- stats::runif(1) < 0.5
    threads <- sample.int(4L, 1L)
    errors <- c(
      error_of(ferry::read_readstat(
        path,
        value_labels = labels,
        threads = threads
      )),
      error_of(ferry::read_readstat_metadata(path))
    )
    n <- n + c(1L, sum(is.na(errors)))
    found <- setdiff(errors, c(NA, ""))
    if (length(found) > 0L) {
      kept <- sprintf("%s-%d.%s", current, n[["files"]], tools::file_ext(file))
      file.copy(path, kept)
      bugs[[kept]] <- found[[1L]]
    }
    unlink(path)
  }
  list(n = n, bugs = bugs)
}

files <- list.files(
  c(test_file("haven"), readstat_dir()),
  pattern = sprintf("[.](%s)$", paste(extensions, collapse = "|")),
  recursive = TRUE,
  full.names = TRUE
)
stopifnot("There are no files of these extensions" = length(files) > 0L)
files <- normalizePath(files)

library <- install_ferry()
# Not in the session's own directory, which R deletes.
kept_dir <- tempfile("ferry-damaged-", dirname(tempdir()))
dir.create(kept_dir)
message("Damaging ", length(files), " files, with the seed ", seed)
sessions <- lapply(seq_len(n_sessions), function(i) {
  current <- file.path(kept_dir, paste0("session-", i))
  in_background(
    library,
    read_damaged,
    files,
    seconds,
    as.integer(seed) + i,
    current
  )
})
results <- lapply(sessions, function(session) {
  session$wait()
  tryCatch(session$get_result(), error = \(e) list(crash = TRUE))
})

n <- Reduce(`+`, lapply(results, \(result) result$n %||% c(0L, 0L)))
cat(sprintf("%d damaged files; %d reads gave data\n", n[[1L]], n[[2L]]))
crashed <- which(vapply(results, \(result) isTRUE(result$crash), logical(1)))
for (i in crashed) {
  file <- list.files(
    kept_dir,
    sprintf("^session-%d[.]", i),
    full.names = TRUE
  )
  cat("R crashed reading ", toString(file), "\n", sep = "")
}
bugs <- unlist(lapply(results, `[[`, "bugs"))
cat(sprintf("%s: %s\n", names(bugs), bugs), sep = "")
if (length(crashed) + length(bugs) == 0L) {
  unlink(kept_dir, recursive = TRUE)
  cat("No bugs found.\n")
} else {
  quit(status = 1L)
}
