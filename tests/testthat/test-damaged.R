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

# What reading `bytes` as a file of type `ext` gives: "read", "error" or
# "panic".
outcome <- function(bytes, ext, ...) {
  path <- withr::local_tempfile(fileext = paste0(".", ext))
  writeBin(bytes, path)
  tryCatch(
    {
      suppressWarnings(read_readstat(path, ...))
      "read"
    },
    error = function(e) {
      message <- conditionMessage(e$parent %||% e)
      if (grepl("panic", message, fixed = TRUE)) message else "error"
    }
  )
}

test_that("damaged data files are read or are an error", {
  skip_on_cran()
  paths <- vapply(readstat_files(), `[[`, character(1), "path")
  outcomes <- withr::with_seed(1, {
    lapply(paths, function(path) {
      ext <- tools::file_ext(path)
      vapply(damaged(path, 8L), outcome, character(1), ext = ext)
    })
  })

  expect_setequal(unlist(outcomes), c("read", "error"))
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

  expect_setequal(unlist(outcomes), c("read", "error"))
})
