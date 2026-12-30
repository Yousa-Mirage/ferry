# Look for kinds of data that ferry reads slowly, or with much memory.
#
# Usage, from the package root:
#   Rscript tools/checks/scan-shapes.R [data_dir] [pattern]
#
# Writes files with haven to `data_dir`, a temporary directory by default, or
# uses those that are there from an earlier run: the same number of cells in
# each, but of another type, in another format, or in rows and columns of other
# proportions. Then reads those whose names match the regular expression
# `pattern`, all by default, with the working copy. It takes 2 GB of disk space
# and a bit more than a minute.
#
# The columns of the result:
#
# * `ns`, `ns_1`: nanoseconds per cell, by default and with one thread. Cells of
#   one type should cost about the same whatever the shape and the format, and
#   less with more threads.
# * `first`, `three`: milliseconds for the first 10 rows, and for 3 columns.
#   Neither should take as long as reading everything (`all`).
# * `memory`: the most memory the read needs, as a multiple of what the data
#   takes up in R.
#
# What stands out is worth a look with a profiler, and compare-speed.R can
# compare a fix with what was before, on the files in `data_dir`.

source("tools/checks/install.R")

args <- commandArgs(trailingOnly = TRUE)
data_dir <- if (length(args) >= 1L) args[[1L]] else tempfile("shapes-")
pattern <- if (length(args) >= 2L) args[[2L]] else ""

n_cells <- 2500000

# Columns of `n` rows.
types <- list(
  double = function(n) rnorm(n),
  small = function(n) sample(0:9, n, TRUE) + 0,
  missing = function(n) rep(NA_real_, n),
  date = function(n) as.Date("2000-01-01") + sample.int(9000L, n, TRUE),
  datetime = function(n) {
    as.POSIXct("2020-01-01", tz = "UTC") + sample.int(1e6L, n, TRUE)
  },
  # Text: few values, all different, long, and in columns much wider than it.
  few = function(n) sample(c("alpha", "beta", "gamma", NA), n, TRUE),
  distinct = function(n) sprintf("ID%08d", sample.int(1e8L, n)),
  long = function(n) {
    paste0(strrep("lorem ipsum ", 15), sample.int(500L, n, TRUE))
  },
  padded = function(n) structure(sample(c("a", "bc"), n, TRUE), width = 200L),
  # Numbers that all have a label, and that have none though others do.
  labelled = function(n) {
    labels <- c(one = 1, two = 2, three = 3, four = 4, five = 5)
    haven::labelled(sample.int(5L, n, TRUE) + 0, labels)
  },
  unlabelled = function(n) haven::labelled(round(rnorm(n), 3), c(none = 1000))
)

# Each type in 10 columns, and some in other shapes.
shapes <- rbind(
  data.frame(type = names(types), cols = 10),
  expand.grid(type = c("double", "few", "labelled"), cols = c(1, 1000, 10000))
)
# Texts of 200 bytes, of which fewer make a file as large.
wide <- shapes$type %in% c("long", "padded")
shapes$rows <- ifelse(wide, n_cells / 5, n_cells) / shapes$cols

write_shape <- function(type, rows, cols, new_column, data_dir) {
  set.seed(1)
  # Enough to be different, but not to take long to make.
  columns <- replicate(min(cols, 20), new_column(rows), simplify = FALSE)
  columns <- rep_len(columns, cols)
  names(columns) <- paste0("v", seq_along(columns))
  df <- tibble::new_tibble(columns, nrow = rows)
  path <- function(ext) {
    file.path(data_dir, sprintf("%s_%dx%d.%s", type, rows, cols, ext))
  }
  haven::write_dta(df, path("dta"))
  haven::write_sav(df, path("sav"))
  haven::write_sav(df, path("zsav"), compress = "zsav")
  # These can't hold value labels.
  df <- haven::zap_labels(df)
  haven::write_xpt(df, path("xpt"), version = 8)
  suppressWarnings(haven::write_sas(df, path("sas7bdat")))
}

list_files <- function(pattern = "") {
  files <- list.files(data_dir, "[.](dta|sav|zsav|xpt|sas7bdat)$")
  normalizePath(file.path(data_dir, grep(pattern, files, value = TRUE)))
}

# What `f` returns for each of `x`, from `n` R sessions at the same time.
in_parallel <- function(x, f, ..., library = NULL, n = 4L) {
  parts <- split(x, rep_len(seq_len(n), length(x)))
  sessions <- lapply(parts, function(part) {
    in_background(library, \(x, f, ...) lapply(x, f, ...), part, f, ...)
  })
  results <- lapply(sessions, function(session) {
    session$wait()
    session$get_result()
  })
  unsplit(lapply(results, unlist), rep_len(seq_len(n), length(x)))
}

if (length(list_files()) == 0L) {
  message("Writing files to ", data_dir)
  dir.create(data_dir, showWarnings = FALSE, recursive = TRUE)
  shapes$new_column <- types[shapes$type]
  invisible(in_parallel(
    split(shapes, seq_len(nrow(shapes))),
    function(shape, write_shape, data_dir) {
      with(
        shape,
        write_shape(type, rows, cols, new_column[[1L]], data_dir)
      )
      TRUE
    },
    write_shape,
    data_dir
  ))
}
files <- list_files(pattern)
stopifnot("There are no such files" = length(files) > 0L)

library <- install_ferry()[["working copy"]]

time_reads <- function(files) {
  time_file <- function(file) {
    read <- if (endsWith(file, "sav")) ferry::read_sav else ferry::read_data
    data <- read(file)
    cells <- prod(dim(data))
    some <- names(data)[unique(round(seq(1, ncol(data), length.out = 3)))]
    # In milliseconds: the least of three, each of 5 ms at least, as the
    # clock doesn't tell shorter times.
    time <- function(...) {
      one <- system.time(read(file, ...))[["elapsed"]]
      times <- if (one < 0.005) 10L else 1L
      seconds <- vapply(
        1:3,
        function(i) {
          run <- function() {
            for (i in seq_len(times)) {
              read(file, ...)
            }
          }
          system.time(run(), gcFirst = FALSE)[["elapsed"]]
        },
        numeric(1)
      )
      min(seconds) / times * 1000
    }
    all <- time()
    data.frame(
      file = basename(file),
      ns = all / cells * 1e6,
      ns_1 = time(threads = 1) / cells * 1e6,
      all = all,
      first = time(n_max = 10),
      three = time(col_select = tidyselect::all_of(some)),
      size = as.numeric(utils::object.size(data))
    )
  }
  do.call(rbind, lapply(files, time_file))
}
timing <- in_background(library, time_reads, files)
timing$wait()
result <- timing$get_result()

# The most memory, in bytes, of an R session that reads `file`, or only loads
# ferry if it is "".
peak_memory <- function(file, library) {
  code <- if (nzchar(file)) {
    "f <- commandArgs(TRUE); x <- if (endsWith(f, 'sav')) ferry::read_sav(f) else ferry::read_data(f)"
  } else {
    "invisible(loadNamespace('ferry')); invisible(tibble::tibble(x = 1))"
  }
  mac <- Sys.info()[["sysname"]] == "Darwin"
  out <- system2(
    "/usr/bin/time",
    c(if (mac) "-l" else "-v", "Rscript", "-e", shQuote(code), shQuote(file)),
    stdout = TRUE,
    stderr = TRUE,
    env = paste0("R_LIBS=", library)
  )
  stopifnot("The read failed" = is.null(attr(out, "status")))
  line <- grep("peak memory footprint|Maximum resident", out, value = TRUE)
  as.numeric(gsub("[^0-9]", "", line)) * if (mac) 1 else 1024
}
peaks <- in_parallel(c("", files), peak_memory, library)
result$memory <- (peaks[-1L] - peaks[[1L]]) / result$size

result$size <- NULL
result[-1L] <- lapply(result[-1L], round, digits = 1)
print(result, row.names = FALSE)
