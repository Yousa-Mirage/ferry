# Files damaged at random must be read or be an error, which these tests can
# only tell from a crash of R by surviving. Rust panics are errors too, but
# bugs.

# Copies of the file at `path`, each damaged in another way: cut off, or with
# a few bytes replaced (more often near the start, where most of what isn't
# data is).
damaged <- function(path, n) {
  bytes <- readBin(path, "raw", file.size(path))
  lapply(seq_len(n), function(i) {
    if (i %% 4L == 0L) {
      return(bytes[seq_len(sample.int(length(bytes), 1L) - 1L)])
    }
    end <- if (i %% 2L == 0L) length(bytes) else min(length(bytes), 2000L)
    at <- sample.int(end, 1L) + 0:3
    at <- at[at <= length(bytes)]
    bytes[at] <- sample(as.raw(c(0, 1, 0x7f, 0x80, 0xff)), 1L)
    bytes
  })
}

# What reading `bytes` as a file of type `ext` gives: "read", or the kind of its
# error.
outcome <- function(bytes, ext, ...) {
  path <- withr::local_tempfile(fileext = paste0(".", ext))
  writeBin(bytes, path)
  tryCatch(
    {
      suppressWarnings(read_data(path, ...))
      "read"
    },
    error = function(e) class(e)[[1]]
  )
}

# The errors that a damaged file may be. A bug, as all panics are, is another.
damaged_file_errors <- paste0(
  "ferry_error_",
  c(
    "damaged",
    "truncated",
    "wrong_format",
    "unsupported_version",
    "repeated_column"
  )
)

test_that("damaged data files are read or are an error", {
  skip_on_cran()
  paths <- vapply(readstat_files(), `[[`, character(1), "path")
  outcomes <- withr::with_seed(1, {
    lapply(paths, function(path) {
      ext <- tools::file_ext(path)
      vapply(damaged(path, 8L), outcome, character(1), ext = ext)
    })
  })

  expect_in(unlist(outcomes), c("read", damaged_file_errors))
})

test_that("damaged SAS catalogs are read or are an error", {
  skip_on_cran()
  data <- test_file("haven", "sas", "tagged-na.sas7bdat")
  catalogs <- list.files(
    c(readstat_dir(), dirname(data)),
    "[.]sas7bcat$",
    full.names = TRUE
  )
  read <- function(bytes) {
    catalog <- withr::local_tempfile(fileext = ".sas7bcat")
    writeBin(bytes, catalog)
    outcome(readBin(data, "raw", 1e6), "sas7bdat", catalog_file = catalog)
  }
  outcomes <- withr::with_seed(1, {
    lapply(catalogs, \(path) vapply(damaged(path, 40L), read, character(1)))
  })

  expect_in(unlist(outcomes), c("read", damaged_file_errors))
})

# How reading the file at `path` goes when it's cut off after each number of
# bytes in `sizes`: "error", "whole" (the data is all there, as only padding
# was cut off) or "wrong". The data is the codes, as old Stata files end with
# their value labels: without any of these they are files without labels.
cut_outcomes <- function(path, sizes) {
  ext <- tools::file_ext(path)
  bytes <- readBin(path, "raw", file.size(path))
  whole <- read_codes(path)
  vapply(
    sizes,
    function(size) {
      cut <- withr::local_tempfile(fileext = paste0(".", ext))
      writeBin(bytes[seq_len(size)], cut)
      read <- tryCatch(
        suppressWarnings(read_codes(cut)),
        error = function(e) NULL
      )
      if (is.null(read)) {
        "error"
      } else if (identical(read, whole)) {
        "whole"
      } else {
        "wrong"
      }
    },
    character(1)
  )
}

# Whether a file of readstat_files() can be told to be cut off after a row: SAS
# transport v5 files don't record how many rows they have, and a few SPSS files
# record -1.
records_rows <- function(file) {
  if (file$ext %in% c("sav", "zsav")) {
    header <- readBin(file$path, "raw", 84)
    return(readBin(header[81:84], "integer") >= 0L)
  }
  file$format != "xpt5"
}

test_that("ReadStat's files that are cut off are an error, or read whole", {
  skip_on_cran()
  files <- Filter(records_rows, readstat_files())
  paths <- vapply(files, `[[`, character(1), "path")
  outcomes <- withr::with_seed(1, {
    lapply(paths, function(path) {
      size <- file.size(path)
      cut_outcomes(path, c(size - 1, sample(size - 1, 4)))
    })
  })

  expect_setequal(unlist(outcomes), c("error", "whole"))
})

test_that("no rows of a Stata file that says its data is far past its end are read", {
  df <- data.frame(x = c(1.5, 2), y = c("a", "b"))
  path <- local_written(df, "dta")
  bytes <- readBin(path, "raw", file.size(path))
  # The tenth of the map's 8-byte places is that of the data.
  map <- grepRaw("<map>", bytes, fixed = TRUE)
  bytes[map + 5L + 9L * 8L + 0:7] <- as.raw(0xff)
  writeBin(bytes, path)

  expect_equal_data(read_codes(path, n_max = 0), df[0, ])
  expect_error(read_dta(path), class = "ferry_error")
})

test_that("files of many rows that are cut off are an error", {
  skip_on_cran()
  n <- 3000
  df <- data.frame(
    x = seq_len(n) / 7,
    text = paste("text", seq_len(n)),
    few = rep_len(c("a", "b", "c"), n)
  )
  for (format in written_formats) {
    if (format$ext == "xpt" && format$version == 5) {
      next
    }
    path <- do.call(local_written, c(list(df), format))
    size <- file.size(path)
    sizes <- withr::with_seed(1, sample(size * 0.9, 20))

    expect_equal(
      unique(cut_outcomes(path, sizes)),
      "error",
      label = paste("cutting off", paste(format, collapse = " "))
    )
  }
})
