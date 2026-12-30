# Compare ferry with haven on the files bench/make-data.R writes.
#
# Usage, from the package root, against a release build (a `load_all()`
# build is unoptimised):
#   R CMD INSTALL -l /tmp/prs-lib .
#   R_LIBS=/tmp/prs-lib Rscript bench/bench.R [data_dir] [out_dir]
#
# For each file it times, as the median of 3 runs:
#
# * `first read`: reading the whole file, with haven and with ferry, as the
#   first read of a new R session (loading the package isn't timed);
#
# and, as the median of 3 to 10 runs in the same session, where ferry's reads
# after the first one are faster:
#
# * `full`: reading the whole file, with haven and with ferry;
# * `3 columns`: reading 3 of the columns (`col_select`);
# * `1 thread`: ferry's full read on one thread.
#
# Writes `results.csv` and `session.csv` (machine and package versions) to
# `out_dir` (default `bench/`), which README.qmd reads.

library(ferry)

args <- commandArgs(trailingOnly = TRUE)
data_dir <- if (length(args) >= 1L) {
  args[[1L]]
} else {
  file.path(tempdir(), "prs-bench")
}
out_dir <- if (length(args) >= 2L) args[[2L]] else "bench"

haven_readers <- list(
  dta = haven::read_dta,
  sav = haven::read_sav,
  zsav = haven::read_sav,
  xpt = haven::read_xpt,
  sas7bdat = haven::read_sas
)
files <- list.files(
  data_dir,
  pattern = "[.](dta|sav|zsav|xpt|sas7bdat)$",
  full.names = TRUE
)
if (length(files) == 0L) {
  stop(
    "No benchmark files in '",
    data_dir,
    "'; run bench/make-data.R first.",
    call. = FALSE
  )
}

time_median <- function(...) {
  b <- bench::mark(
    ...,
    check = FALSE,
    min_iterations = 3,
    max_iterations = 10,
    filter_gc = FALSE,
    time_unit = "s"
  )
  stats::setNames(as.numeric(b$median), names(list(...)))
}

# The seconds each of `readers`, code of functions, takes to read `path` in a new
# R session: the medians of 3 runs, in which the readers take turns.
time_first_reads <- function(readers, path) {
  code <- sprintf(
    "read <- %s; cat(system.time(read(%s))[['elapsed']])",
    readers,
    encodeString(path, quote = "'")
  )
  rscript <- file.path(R.home("bin"), "Rscript")
  time <- function(code) {
    as.numeric(system2(rscript, c("-e", shQuote(code)), stdout = TRUE))
  }
  seconds <- replicate(3, vapply(code, time, numeric(1)))
  stats::setNames(apply(seconds, 1L, stats::median), names(readers))
}

results <- list()
for (path in files) {
  ext <- tools::file_ext(path)
  haven_read <- haven_readers[[ext]]
  meta <- read_readstat_metadata(path)
  cols <- utils::head(meta$variables$name, 3)
  # A laptop gets slower as it gets hot: let it cool down before each file.
  Sys.sleep(20)
  message("Timing ", basename(path))

  first <- time_first_reads(
    c(
      haven = paste0(
        "haven::read_",
        switch(ext, sas7bdat = "sas", zsav = "sav", ext)
      ),
      ferry = "ferry::read_readstat"
    ),
    path
  )
  full <- time_median(
    haven = haven_read(path),
    ferry = read_readstat(path)
  )
  subset <- time_median(
    haven = haven_read(path, col_select = tidyselect::all_of(cols)),
    ferry = read_readstat(path, col_select = tidyselect::all_of(cols))
  )
  one_thread <- time_median(ferry = read_readstat(path, threads = 1))

  results[[path]] <- data.frame(
    dataset = sub("[.].*$", "", basename(path)),
    format = ext,
    # Counted from the data: transport files don't record it.
    rows = nrow(read_readstat(path, col_select = cols[[1L]])),
    columns = nrow(meta$variables),
    size_mb = round(file.size(path) / 2^20),
    task = rep(
      c("first read", "full", "3 columns", "1 thread"),
      c(length(first), length(full), length(subset), 1L)
    ),
    reader = c(names(first), names(full), names(subset), names(one_thread)),
    seconds = signif(c(first, full, subset, one_thread), 3)
  )
}
results <- do.call(rbind, unname(results))
rownames(results) <- NULL

cpu <- switch(
  Sys.info()[["sysname"]],
  Darwin = system2(
    "sysctl",
    c("-n", "machdep.cpu.brand_string"),
    stdout = TRUE
  ),
  Linux = {
    model <- grep(
      "model name",
      readLines("/proc/cpuinfo"),
      fixed = TRUE,
      value = TRUE
    )
    sub(".*: ", "", model[[1L]])
  },
  NA_character_
)
session <- data.frame(
  key = c(
    "date",
    "cpu",
    "logical_cores",
    "os",
    "r",
    "ferry",
    "haven"
  ),
  value = c(
    format(Sys.Date()),
    cpu,
    parallel::detectCores(),
    utils::sessionInfo()$running,
    R.version.string,
    format(utils::packageVersion("ferry")),
    format(utils::packageVersion("haven"))
  )
)

utils::write.csv(results, file.path(out_dir, "results.csv"), row.names = FALSE)
utils::write.csv(session, file.path(out_dir, "session.csv"), row.names = FALSE)
print(results, row.names = FALSE)
