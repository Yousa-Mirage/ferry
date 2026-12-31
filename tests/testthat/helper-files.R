# The files the tests read (the fixtures are in helper-fixtures.R, those of
# ReadStat's tests in helper-readstat.R), and writing files with haven.

# The fixture `...`. Without it, the calling test is skipped, or fails where
# all of them have to be there (see helper-fixtures.R).
fixture <- function(...) {
  path <- file.path(fixtures_dir(), ...)
  if (!file.exists(path)) {
    if (fixtures_required()) {
      stop("There is no fixture '", path, "'.", call. = FALSE)
    }
    skip("fixtures not available")
  }
  path
}

# The test file `...` that is part of the package (see files/README.md).
test_file <- function(...) {
  testthat::test_path("files", ...)
}

# The data files (paths relative to `files/`) of haven's own tests.
haven_test_files <- function() {
  files <- list.files(test_file(), recursive = TRUE)
  grep("^haven/.*[.](dta|sas7bdat|sav|xpt|por)$", files, value = TRUE)
}

# Write `df` with haven to a temporary file with extension `ext`, which lasts
# until the calling test ends, and return its path. `...` goes to haven's
# writer.
local_written <- function(df, ext, ..., env = parent.frame()) {
  path <- withr::local_tempfile(fileext = paste0(".", ext), .local_envir = env)
  write <- switch(
    ext,
    sas7bdat = haven::write_sas,
    xpt = haven::write_xpt,
    sav = haven::write_sav,
    dta = haven::write_dta
  )
  write(df, path, ...)
  path
}

# Every kind of file haven writes: its extension and the writer's arguments.
written_formats <- list(
  list(ext = "sas7bdat"),
  list(ext = "sas7bdat", compress = "char"),
  list(ext = "sas7bdat", compress = "binary"),
  list(ext = "xpt", version = 5, name = "data"),
  list(ext = "xpt", version = 8, name = "data"),
  list(ext = "sav", compress = "byte"),
  list(ext = "sav", compress = "none"),
  list(ext = "sav", compress = "zsav"),
  list(ext = "dta", version = 8),
  list(ext = "dta", version = 10),
  list(ext = "dta", version = 12),
  list(ext = "dta", version = 13),
  list(ext = "dta", version = 14),
  list(ext = "dta", version = 15)
)

# Decompress the gzipped fixture `...` (neither haven nor ferry reads
# gzipped files) into a temporary file with extension `fileext` that lasts
# until the calling test ends, and return its path.
local_gunzipped_fixture <- function(..., fileext, env = parent.frame()) {
  from <- gzfile(fixture(...), "rb")
  on.exit(close(from), add = TRUE)
  path <- withr::local_tempfile(fileext = fileext, .local_envir = env)
  to <- file(path, "wb")
  on.exit(close(to), add = TRUE)
  repeat {
    bytes <- readBin(from, raw(), n = 1e6)
    if (length(bytes) == 0L) {
      break
    }
    writeBin(bytes, to)
  }
  path
}

# Work in the fixtures directory for the rest of the calling test, so that
# snapshots show fixture paths relative to it wherever it is.
local_fixtures_dir <- function(env = parent.frame()) {
  withr::local_dir(fixture(), .local_envir = env)
}

# The path of a copy of haven's catalog tagged-na.sas7bcat, which has labels of
# the missing values .A, "Apple", and .Z, "Zebra", in which "Zebra" is the label
# of 5 instead. It lasts until the calling test ends.
local_catalog_with_a_labelled_5 <- function(env = parent.frame()) {
  path <- withr::local_tempfile(fileext = ".sas7bcat", .local_envir = env)
  file.copy(test_file("haven", "sas", "tagged-na.sas7bcat"), path)
  # Catalogs have numbers with the other sign.
  z <- as.raw(c(0x00, 0x00, 0x5a, 0xff, 0xff, 0xff, 0xff, 0xff))
  patch_file(path, z, writeBin(-5, raw(), endian = "big"))
  path
}
