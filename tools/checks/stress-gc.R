# Read files with R's garbage collector run at every few allocations, which finds
# objects that aren't protected from it: they change, or R crashes.
# tests/testthat/test-gc.R does this for less data; run this after a change to
# how the Rust code makes R objects.
#
# Usage, from the package root:
#   Rscript tools/checks/stress-gc.R

source("tools/checks/install.R")
source("tests/testthat/helper-files.R")

# Every kind of column, with labels.
n <- 1500L
df <- data.frame(
  time = hms::hms(seq_len(n) + 0.5),
  datetime = as.POSIXct("2020-01-01", tz = "UTC") + seq_len(n),
  date = as.Date("2020-01-01") + seq_len(n),
  few = rep_len(c("a", NA, "bcd", "a text of more than twelve bytes"), n),
  many = paste("text number", seq_len(n)),
  whole = seq_len(n)
)
for (name in names(df)) {
  attr(df[[name]], "label") <- paste("label of", name)
}
df$answer <- haven::labelled(rep_len(1:3, n), c(yes = 1L, no = 2L, maybe = 3L))
dir <- tempfile("files-")
dir.create(dir)
files <- file.path(dir, paste0("data.", c("sav", "dta", "xpt", "sas7bdat")))
haven::write_sav(df, files[[1L]])
# Stata has no times of day, and SAS no value labels.
haven::write_dta(df[names(df) != "time"], files[[2L]])
haven::write_xpt(haven::zap_labels(df), files[[3L]])
suppressWarnings(haven::write_sas(haven::zap_labels(df), files[[4L]]))
files <- c(files, normalizePath(test_file("haven", "spss", "sample.por")))

# How many times a file read with the garbage collector run at every 8th
# allocation, from the first, second, ... on, differs from one read without.
count_different <- function(file) {
  different <- 0L
  for (threads in c(1L, 4L)) {
    read <- function() {
      list(
        ferry::read_readstat(file, threads = threads),
        ferry::read_readstat_metadata(file)
      )
    }
    expected <- read()
    for (first in 1:8) {
      gctorture2(8L, wait = first)
      actual <- read()
      gctorture2(0L)
      different <- different + !identical(actual, expected)
    }
  }
  different
}

library <- install_ferry()
sessions <- lapply(files, \(file) in_background(library, count_different, file))
failed <- FALSE
for (i in seq_along(files)) {
  sessions[[i]]$wait()
  different <- tryCatch(sessions[[i]]$get_result(), error = \(e) NA)
  result <- if (is.na(different)) {
    "R crashed, or the read failed"
  } else {
    sprintf("%d of 16 reads differ", different)
  }
  cat(basename(files[[i]]), ": ", result, "\n", sep = "")
  failed <- failed || !identical(different, 0L)
}
quit(status = as.integer(failed))
