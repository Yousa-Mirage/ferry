test_that("arguments are checked before reading, naming the function called", {
  withr::local_dir(withr::local_tempdir())
  file.create("data.dta", "data.bin")
  dir.create("folder.dta")

  expect_snapshot(
    {
      read_readstat("missing.dta")
      read_readstat(1)
      read_readstat("folder.dta")
      read_readstat("data.bin")
      read_readstat("data.dta", format = "stat")
      read_readstat("data.dta", skip = -1)
      read_readstat("data.dta", n_max = 1.5)
      read_readstat("data.dta", n_max = -Inf)
      read_readstat("data.dta", value_labels = NA)
      read_readstat("data.dta", empty_as_na = "yes")
      read_readstat("data.dta", user_na = NA)
      read_readstat("data.dta", threads = 0)
    },
    error = TRUE
  )
})

test_that("URLs are an error saying to download the file", {
  expect_snapshot(
    {
      read_sav("https://example.com/data.sav")
      read_readstat_metadata("ftp://example.com/data.dta")
    },
    error = TRUE
  )
})

test_that("compressed files are an error saying to decompress them", {
  withr::local_dir(withr::local_tempdir())
  haven::write_dta(data.frame(x = 1), "data.dta")
  bytes <- readBin("data.dta", "raw", file.size("data.dta"))
  writeBin(memCompress(bytes, "bzip2"), "data.dta.bz2")
  writeBin(memCompress(bytes, "xz"), "data.dta.xz")
  # Compressed whatever its extension.
  gzip <- gzfile("gzip.dta", "wb")
  writeBin(bytes, gzip)
  close(gzip)
  # The start of a zip file, which not every system can make.
  writeBin(as.raw(c(0x50, 0x4b, 3, 4, 20, 0)), "data.zip")

  expect_snapshot(
    {
      read_readstat("data.dta.bz2")
      read_dta("data.dta.xz")
      read_dta_metadata("gzip.dta")
      read_sav("data.zip")
    },
    error = TRUE
  )
})

test_that("reader failures name the file", {
  withr::local_dir(withr::local_tempdir())
  file.create("empty.dta")

  expect_snapshot(
    read_sav("empty.dta"),
    error = TRUE,
    cnd_class = TRUE
  )
})

test_that("unknown columns in col_select are an error naming them", {
  withr::local_dir(withr::local_tempdir())
  haven::write_sav(iris, "iris.sav")
  haven::write_sav(data.frame(x = 1), "one.sav")

  expect_snapshot(
    {
      read_sav("iris.sav", col_select = c("Species", "no_such_column"))
      read_sav("iris.sav", col_select = c("nope", "{neither}"))
      read_sav("one.sav", col_select = "nope")
      read_sav("iris.sav", col_select = c(Species, nope))
      read_sav("iris.sav", col_select = all_of(c("Species", "nope", "no")))
    },
    error = TRUE,
    cnd_class = TRUE
  )
})

test_that("unknown columns with a name like that of another one suggest it", {
  withr::local_dir(withr::local_tempdir())
  haven::write_sav(iris, "iris.sav")

  expect_snapshot(
    {
      read_sav("iris.sav", col_select = "species")
      read_sav("iris.sav", col_select = c("Sepal.Lenght", "Petal.width"))
    },
    error = TRUE,
    cnd_class = TRUE
  )
})

test_that("selections that aren't possible are an error", {
  withr::local_dir(withr::local_tempdir())
  haven::write_sav(iris, "iris.sav")

  expect_snapshot(
    {
      read_sav("iris.sav", col_select = starts_with("x"))
      read_sav("iris.sav", col_select = character())
      read_sav("iris.sav", col_select = 9)
      read_sav("iris.sav", col_select = TRUE)
      read_sav("iris.sav", col_select = c("Species", NA))
      read_sav("iris.sav", col_select = c(x = Species, x = Petal.Width))
      read_sav("iris.sav", col_select = no_such_helper())
    },
    error = TRUE
  )
})

test_that("a column can't be renamed to the name of another one's codes", {
  withr::local_dir(withr::local_tempdir())
  haven::write_dta(data.frame(a = 1, b = 2), "data.dta")

  expect_snapshot(
    read_dta(
      "data.dta",
      col_select = c(a, a_missing = b),
      missing_codes = "a"
    ),
    error = TRUE
  )
})

test_that("a damaged file is the same error with col_select as without", {
  withr::local_dir(withr::local_tempdir())
  writeLines("not a data file", "data.dta")

  expect_error(
    read_dta("data.dta", col_select = where(is.numeric)),
    class = "ferry_error_wrong_format"
  )
})

test_that("arguments after the path must be named", {
  withr::local_dir(withr::local_tempdir())
  suppressWarnings(haven::write_sas(data.frame(x = 1), "data.sas7bdat"))
  haven::write_dta(data.frame(x = 1), "data.dta")
  haven::write_sav(data.frame(x = 1), "data.sav")

  expect_snapshot(
    {
      read_readstat("data.dta", x)
      read_sas("data.sas7bdat", "formats.sas7bcat")
      read_dta("data.dta", "latin1")
      read_spss("data.sav", 1)
      read_readstat_metadata("data.dta", "stata")
      read_sas_metadata("data.sas7bdat", "formats.sas7bcat")
    },
    error = TRUE
  )
})

test_that("unknown and abbreviated names of arguments are an error", {
  withr::local_dir(withr::local_tempdir())
  haven::write_dta(data.frame(x = 1), "data.dta")

  expect_snapshot(
    {
      read_readstat("data.dta", n_rows = 1)
      read_dta("data.dta", n = 1)
    },
    error = TRUE
  )
})

# Write a file with two columns named `var1`, 1 and 2, and one named `other`, 3,
# in the current directory.
write_repeated_name <- function(file) {
  haven::write_dta(data.frame(var1 = 1, var2 = 2, other = 3), file)
  bytes <- readBin(file, "raw", file.size(file))
  name <- grepRaw("var2", bytes, fixed = TRUE)
  bytes[name + 3L] <- charToRaw("1")
  writeBin(bytes, file)
}

test_that("a column name the file has twice is an R error", {
  withr::local_dir(withr::local_tempdir())
  write_repeated_name("repeated.dta")

  expect_snapshot(
    {
      read_dta("repeated.dta")
      read_dta("repeated.dta", col_select = c("other", "var1"))
    },
    error = TRUE,
    cnd_class = TRUE
  )
})

test_that("the other columns of a file that has a column name twice can be read", {
  withr::local_dir(withr::local_tempdir())
  write_repeated_name("repeated.dta")

  expect_equal_data(
    read_codes("repeated.dta", col_select = "other"),
    data.frame(other = 3)
  )
  expect_equal_data(
    read_codes("repeated.dta", col_select = !var1),
    data.frame(other = 3)
  )
})

test_that("a corrupt file is an R error, not a crash", {
  local_fixtures_dir()

  expect_snapshot(
    read_readstat("sas/data/invalid_magic_number.err", format = "sas"),
    error = TRUE,
    cnd_class = TRUE
  )
})

test_that("an SPSS file cut off inside a row is an error, like haven", {
  withr::local_dir(withr::local_tempdir())
  haven::write_sav(data.frame(x = c(1, 2, 3)), "whole.sav", compress = "none")
  bytes <- readBin("whole.sav", "raw", file.size("whole.sav"))
  writeBin(head(bytes, -4), "cut.sav")

  expect_error(haven::read_sav("cut.sav"))
  expect_snapshot(read_sav("cut.sav"), error = TRUE, cnd_class = TRUE)
})

test_that("metadata reader failures name the file", {
  withr::local_dir(withr::local_tempdir())
  file.create("empty.dta")

  expect_snapshot(
    {
      read_readstat_metadata("missing.dta")
      read_readstat_metadata("empty.dta", format = "stat")
      read_readstat_metadata("empty.dta")
    },
    error = TRUE,
    cnd_class = TRUE
  )
})

test_that("metadata errors name the metadata reader called and suggest the others", {
  withr::local_dir(withr::local_tempdir())
  file.create("empty.dta", "data.bin")

  expect_snapshot(
    {
      read_readstat_metadata("data.bin")
      read_sav_metadata("empty.dta")
      read_stata_metadata("missing.dta")
    },
    error = TRUE,
    cnd_class = TRUE
  )
})

test_that("read_spss() and read_spss_metadata() need an SPSS extension", {
  withr::local_dir(withr::local_tempdir())
  file.create("data.dta")

  expect_snapshot(
    {
      read_spss("data.dta")
      read_spss_metadata("data.dta")
      read_spss("missing.sav")
      read_spss(1)
    },
    error = TRUE
  )
})

test_that("catalog_file must exist, be a catalog and go with a SAS file", {
  local_fixtures_dir()
  data <- "sas/haven/hadley.sas7bdat"
  not_catalog <- "stata/sample.dta"

  expect_snapshot(
    {
      read_readstat(data, catalog_file = "missing.sas7bcat")
      read_readstat(not_catalog, catalog_file = data)
      read_readstat(data, catalog_file = not_catalog)
      read_readstat_metadata(data, catalog_file = not_catalog)
    },
    error = TRUE,
    cnd_class = TRUE
  )
})

test_that("user_na goes with an SPSS file", {
  withr::local_dir(withr::local_tempdir())
  file.create("data.dta", "data.sas7bdat", "data.xpt")

  expect_snapshot(
    {
      read_dta("data.dta", user_na = TRUE)
      read_sas("data.sas7bdat", user_na = TRUE)
      read_xpt("data.xpt", user_na = TRUE)
    },
    error = TRUE
  )
})

test_that("encoding must be a known encoding and go with a Stata file", {
  local_fixtures_dir()

  expect_snapshot(
    {
      read_readstat("stata/sample.dta", encoding = 1)
      read_readstat("stata/sample.dta", encoding = "klingon")
      read_readstat("stata/sample.dta", encoding = "UTF-16LE")
      read_readstat("spss/sample.sav", encoding = "latin1")
      read_readstat_metadata("spss/sample.sav", encoding = "latin1")
    },
    error = TRUE
  )
})

test_that("missing_codes must be TRUE, FALSE or selected column names", {
  withr::local_dir(withr::local_tempdir())
  file.create("data.dta")

  expect_snapshot(
    {
      read_readstat("data.dta", missing_codes = NA)
      read_readstat("data.dta", missing_codes = 1)
      read_readstat("data.dta", missing_codes = character())
      read_readstat("data.dta", missing_codes = c("a", NA))
      read_readstat("data.dta", missing_codes = c("a", "a"))
    },
    error = TRUE
  )
})

test_that("missing_codes must name columns in col_select", {
  withr::local_dir(withr::local_tempdir())
  haven::write_dta(data.frame(a = 1, b = 2, c = 3), "data.dta")

  expect_snapshot(
    read_dta("data.dta", col_select = "a", missing_codes = c("b", "c")),
    error = TRUE
  )
})

test_that("missing_codes doesn't go with transport and portable files or user_na", {
  withr::local_dir(withr::local_tempdir())
  file.create("data.xpt", "data.por", "data.sav")

  expect_snapshot(
    {
      read_xpt("data.xpt", missing_codes = TRUE)
      read_por("data.por", missing_codes = TRUE)
      read_sav("data.sav", missing_codes = TRUE, user_na = TRUE)
    },
    error = TRUE
  )
})

test_that("unknown columns in missing_codes are an error naming them", {
  local_fixtures_dir()

  expect_snapshot(
    read_readstat("stata/missing_test.dta", missing_codes = "no_such_column"),
    error = TRUE,
    cnd_class = TRUE
  )
})

test_that("missing_codes naming a column that can't have missing values is an R error", {
  local_fixtures_dir()

  expect_snapshot(
    read_readstat("stata/sample.dta", missing_codes = "col_21"),
    error = TRUE,
    cnd_class = TRUE
  )
})

test_that("missing_codes naming an SPSS column without user-defined missing values is an error", {
  withr::local_dir(withr::local_tempdir())
  haven::write_sav(data.frame(x = 1), "data.sav")

  expect_snapshot(
    read_sav("data.sav", missing_codes = "x"),
    error = TRUE,
    cnd_class = TRUE
  )
})

test_that("a column of the file isn't taken for the codes that missing_codes asks for", {
  withr::local_dir(withr::local_tempdir())
  haven::write_dta(data.frame(x = "a", x_missing = "b"), "data.dta")

  expect_snapshot(
    read_readstat("data.dta", missing_codes = "x"),
    error = TRUE,
    cnd_class = TRUE
  )
})

test_that("missing_codes is an R error when the file has a column named like a codes column", {
  withr::local_dir(withr::local_tempdir())
  haven::write_dta(data.frame(x = 1, x_missing = 2), "data.dta")

  expect_snapshot(
    read_readstat("data.dta", missing_codes = TRUE),
    error = TRUE,
    cnd_class = TRUE
  )
})

test_that("a file that is cut off says that it may be truncated, in every format", {
  env <- environment()
  written <- vapply(
    written_formats,
    function(format) {
      do.call(local_written, c(list(data.frame(x = 1.5)), format, env = env))
    },
    character(1)
  )

  for (path in c(written, test_file("haven", "spss", "sample.por"))) {
    # All of these are in the header.
    for (size in c(0, 20, 200)) {
      cut <- withr::local_tempfile(fileext = paste0(".", tools::file_ext(path)))
      writeBin(readBin(path, "raw", size), cut)

      expect_truncated(read_readstat(cut))
      expect_truncated(read_readstat_metadata(cut))
    }
  }
})

# Raise the failure of a read of "data.dta" that is of kind `id`, as if Rust had
# returned it.
fail_with <- function(id, details = character()) {
  failure <- list(
    id = id,
    details = details,
    in_catalog = FALSE,
    text = "what the parser found"
  )
  read <- list(path = "data.dta", format = "stata", call = quote(read_dta()))
  run_read(list(failure = failure), ReadWarnings$new(), read)
}

test_that("a file of another format is an error saying so, in every format", {
  withr::local_dir(withr::local_tempdir())
  text <- strrep("This is not a data file. ", 100)
  files <- paste0("text.", c("dta", "sas7bdat", "xpt", "sav", "por"))
  for (file in files) {
    writeLines(text, file)

    expect_snapshot(read_readstat(file), error = TRUE, cnd_class = TRUE)
  }
})

test_that("a Stata file of a version newer than those known is an error naming it", {
  withr::local_dir(withr::local_tempdir())
  haven::write_dta(data.frame(x = 1), "new.dta", version = 15)
  patch_file("new.dta", "<release>119", charToRaw("<release>121"))

  expect_snapshot(read_dta("new.dta"), error = TRUE, cnd_class = TRUE)
})

test_that("a file the user may not read is an error with what the system says", {
  skip_on_os("windows")
  withr::local_dir(withr::local_tempdir())
  haven::write_dta(data.frame(x = 1), "secret.dta")
  Sys.chmod("secret.dta", "000")
  skip_if(file.access("secret.dta", 4) == 0, "may read every file")

  expect_snapshot(read_dta("secret.dta"), error = TRUE, cnd_class = TRUE)
})

test_that("data that R can't hold is an error saying so", {
  # Files of more than 2 GB.
  expect_snapshot(
    {
      fail_with("too_many_rows", c(rows = "3000000000"))
      fail_with("text_too_long")
    },
    error = TRUE,
    cnd_class = TRUE
  )
})

test_that("a bug is an error asking to report it", {
  expect_snapshot(fail_with("bug"), error = TRUE, cnd_class = TRUE)
})

test_that("an error of R while reading is kept", {
  read <- list(path = "data.dta", format = "stata", call = quote(read_dta()))

  expect_snapshot(
    run_read(
      stop("cannot allocate vector of size 8.0 Gb", call. = FALSE),
      ReadWarnings$new(),
      read
    ),
    error = TRUE,
    cnd_class = TRUE
  )
})

test_that("errors have a class by their kind, and what the parser found", {
  path <- withr::local_tempfile(fileext = ".sav")
  writeBin(raw(200), path)
  error <- expect_error(read_sav(path), class = "ferry_error_wrong_format")

  expect_s3_class(error, "ferry_error")
  expect_equal(error$detail, "not an SPSS file")
})
