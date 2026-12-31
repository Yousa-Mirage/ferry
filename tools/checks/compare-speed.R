# Compare how fast ferry reads with how fast it did at an earlier revision.
#
# Usage, from the package root, with a directory of files that
# bench/make-data.R wrote:
#   Rscript tools/checks/compare-speed.R <data_dir> [revision] [pattern]
#
# `revision` is git's name for it, by default origin/main, what is pushed. It is
# compared with the working copy on the files whose names match the regular
# expression `pattern`, all by default. The two take turns, and the fastest of
# several reads counts, as other programs, and the computer when it gets hot,
# only ever make reads slower. Even so, differences of a few percent mean
# nothing. For the comparison with haven, see bench/bench.R.

source("tools/checks/install.R")

args <- commandArgs(trailingOnly = TRUE)
if (length(args) == 0L) {
  stop("Give the directory of the files to read.", call. = FALSE)
}
revision <- if (length(args) >= 2L) args[[2L]] else "origin/main"
pattern <- if (length(args) >= 3L) args[[3L]] else ""
rounds <- 7L

files <- list.files(
  args[[1L]],
  pattern = "[.](dta|sav|zsav|por|xpt|sas7bdat)$",
  full.names = TRUE
)
files <- normalizePath(grep(pattern, files, value = TRUE))
stopifnot("There are no such files" = length(files) > 0L)

libraries <- install_ferry(revision)
sessions <- lapply(libraries, function(library) {
  options <- callr::r_session_options(libpath = c(library, .libPaths()))
  callr::r_session$new(options)
})
# `n_columns` of the columns, evenly spread, or all if it is NULL.
time_read <- function(session, file, threads, n_columns) {
  session$run(
    function(file, threads, n_columns) {
      # The function for the format, as `read_data()` had another name in
      # earlier revisions.
      format <- switch(
        tools::file_ext(file),
        sas7bdat = "sas",
        zsav = "sav",
        tools::file_ext(file)
      )
      read <- getExportedValue("ferry", paste0("read_", format))
      if (is.null(n_columns)) {
        gc()
        return(system.time(read(file, threads = threads))[["elapsed"]])
      }
      columns <- names(read(file, n_max = 0))
      i <- unique(round(seq(1, length(columns), length.out = n_columns)))
      columns <- columns[i]
      gc()
      seconds <- system.time(
        read(file, col_select = tidyselect::all_of(columns), threads = threads)
      )
      seconds[["elapsed"]]
    },
    list(file, threads, n_columns)
  )
}

cat(sprintf("%-26s%10s%10s%10s%9s\n", "", "", "before", "after", ""))
for (file in files) {
  for (kind in c("1 thread", "all", "3 columns")) {
    threads <- if (kind == "1 thread") 1L
    n_columns <- if (kind == "3 columns") 3L
    # A round that doesn't count, as it may read from the disk.
    seconds <- vapply(
      seq_len(rounds + 1L),
      \(i) vapply(sessions, time_read, numeric(1), file, threads, n_columns),
      numeric(2)
    )
    fastest <- apply(seconds[, -1L], 1L, min)
    cat(sprintf(
      "%-26s%10s%10.3f%10.3f%+8.0f%%\n",
      basename(file),
      kind,
      fastest[[1L]],
      fastest[[2L]],
      100 * (fastest[[2L]] / fastest[[1L]] - 1)
    ))
  }
}
