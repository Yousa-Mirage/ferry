# Reads that would take long are of files that are nearly all holes: these take
# no room on disk, and are read as zeros.

# Make the file at `path` `size` bytes long, and the count at `offset` in it (of
# rows, or of pages) `n`.
make_long <- function(path, size, offset, n) {
  con <- file(path, "r+b")
  on.exit(close(con))
  seek(con, offset, rw = "write")
  writeBin(as.integer(n), con)
  seek(con, size - 1, rw = "write")
  writeBin(raw(1L), con)
}

# Interrupt R, as Ctrl+C does, after so many seconds.
interrupt_after <- function(seconds) {
  command <- sprintf("(sleep %s; kill -INT %d)", seconds, Sys.getpid())
  system(command, wait = FALSE)
}

# R can't be interrupted at all if what started it ignores interrupts, as shells
# do for jobs in the background. (`Sys.sleep()` can be, even then.)
skip_if_not_interruptible <- function() {
  skip_on_os("windows")
  interrupt_after(0.1)
  end <- Sys.time() + 2
  interrupted <- tryCatch(
    {
      while (Sys.time() < end) {}
      FALSE
    },
    interrupt = function(cnd) TRUE
  )
  skip_if_not(interrupted, "R was started so that it ignores interrupts")
}

# Interrupt `read` half a second after it starts. It must stop long before it
# would have ended.
expect_interruptible <- function(read) {
  interrupt_after(0.5)
  start <- proc.time()[["elapsed"]]
  result <- tryCatch(
    {
      read()
      "finished"
    },
    interrupt = function(cnd) "interrupted"
  )
  seconds <- proc.time()[["elapsed"]] - start

  expect_equal(result, "interrupted")
  expect_lt(seconds, 5)
}

test_that("a read of many batches can be interrupted", {
  skip_on_cran()
  skip_if_not_interruptible()
  # A row is an integer of 1 byte and 800 texts of 244.
  texts <- rep(list(strrep("a", 244)), 800)
  names(texts) <- paste0("text", seq_along(texts))
  df <- data.frame(x = 1L, texts)
  path <- local_written(df, "dta", version = 12)
  n_rows <- 1e6
  size <- file.size(path) + (n_rows - 1) * (1 + 800 * 244)
  make_long(path, size, offset = 6, n = n_rows)

  for (threads in c(1, 4)) {
    expect_interruptible(function() {
      read_dta(path, col_select = "x", threads = threads)
    })
  }
})

# An SPSS file whose first row takes long to get to: compressed data can have
# any number of zeros, which stand for nothing. Its header says it has `n_rows`.
local_late_rows <- function(n_rows = 1e6, env = parent.frame()) {
  path <- local_written(data.frame(x = 1), "sav", env = env)
  bytes <- readBin(path, "raw", file.size(path))
  # The code that ends the data.
  end <- max(which(bytes == as.raw(252)))
  bytes[end] <- as.raw(0)
  writeBin(bytes, path)
  make_long(path, 5e10, offset = 80, n = n_rows)
  path
}

test_that("a read that takes long to get to its first batch can be interrupted", {
  skip_on_cran()
  skip_if_not_interruptible()
  path <- local_late_rows()

  expect_interruptible(function() read_sav(path))
})

test_that("a read of Arrow data can be interrupted", {
  skip_on_cran()
  skip_if_not_interruptible()
  skip_if_not_installed("nanoarrow", "0.6.0")
  path <- local_late_rows()

  expect_interruptible(function() read_data_arrow(path))
})

test_that("a read of metadata can be interrupted", {
  skip_on_cran()
  skip_if_not_interruptible()
  # The rows have to be counted, as the header doesn't say how many there are.
  path <- local_late_rows(n_rows = -1)

  expect_interruptible(function() read_sav_metadata(path))
})

test_that("a read of a SAS catalog can be interrupted", {
  skip_on_cran()
  skip_if_not_interruptible()
  data <- test_file("haven", "sas", "hadley.sas7bdat")
  catalog <- withr::local_tempfile(fileext = ".sas7bcat")
  file.copy(test_file("haven", "sas", "formats.sas7bcat"), catalog)
  # It has pages of 4096 bytes, whose number is at byte 208 of its header.
  n_pages <- 2e7
  make_long(catalog, n_pages * 4096 + 1024, offset = 208, n = n_pages)

  expect_interruptible(function() read_sas(data, catalog_file = catalog))
  expect_interruptible(function() {
    read_sas_metadata(data, catalog_file = catalog)
  })
})

test_that("files can be read after an interrupt", {
  skip_on_cran()
  skip_if_not_interruptible()
  df <- data.frame(x = seq_len(250000) + 0, y = as.character(1:250000))
  path <- local_written(df, "sav")
  long <- local_late_rows()
  expect_interruptible(function() read_sav(long))

  expect_equal_data(read_codes(path), df)
})
