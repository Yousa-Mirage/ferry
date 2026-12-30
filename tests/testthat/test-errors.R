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
      read_readstat("data.dta", col_select = 1:2)
      read_readstat("data.dta", col_select = character())
      read_readstat("data.dta", col_select = c("a", NA))
      read_readstat("data.dta", col_select = c("a", "b", "a"))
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

test_that("reader failures name the file and keep the cause", {
  withr::local_dir(withr::local_tempdir())
  file.create("empty.dta")

  expect_snapshot(
    read_sav("empty.dta"),
    error = TRUE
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
    },
    error = TRUE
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
    error = TRUE
  )
})

test_that("arguments given in the order of haven's are an error suggesting their names", {
  withr::local_dir(withr::local_tempdir())
  suppressWarnings(haven::write_sas(data.frame(x = 1), "data.sas7bdat"))
  haven::write_dta(data.frame(x = 1), "data.dta")

  expect_snapshot(
    {
      read_sas("data.sas7bdat", "formats.sas7bcat")
      read_dta("data.dta", "latin1")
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
    error = TRUE
  )
})

test_that("the other columns of a file that has a column name twice can be read", {
  withr::local_dir(withr::local_tempdir())
  write_repeated_name("repeated.dta")

  expect_equal_data(
    read_codes("repeated.dta", col_select = "other"),
    data.frame(other = 3)
  )
})

test_that("a corrupt file is an R error, not a crash", {
  local_fixtures_dir()

  expect_snapshot(
    read_readstat("sas/data/invalid_magic_number.err", format = "sas"),
    error = TRUE
  )
})

test_that("an SPSS file cut off inside a row is an error, like haven", {
  withr::local_dir(withr::local_tempdir())
  haven::write_sav(data.frame(x = c(1, 2, 3)), "whole.sav", compress = "none")
  bytes <- readBin("whole.sav", "raw", file.size("whole.sav"))
  writeBin(head(bytes, -4), "cut.sav")

  expect_error(haven::read_sav("cut.sav"))
  expect_snapshot(read_sav("cut.sav"), error = TRUE)
})

test_that("metadata reader failures name the file and keep the cause", {
  withr::local_dir(withr::local_tempdir())
  file.create("empty.dta")

  expect_snapshot(
    {
      read_readstat_metadata("missing.dta")
      read_readstat_metadata("empty.dta", format = "stat")
      read_readstat_metadata("empty.dta")
    },
    error = TRUE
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
    error = TRUE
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
    error = TRUE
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
      read_readstat("data.dta", col_select = "a", missing_codes = c("b", "c"))
    },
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
    error = TRUE
  )
})

test_that("missing_codes naming a column that can't have missing values is an R error", {
  local_fixtures_dir()

  expect_snapshot(
    read_readstat("stata/sample.dta", missing_codes = "col_21"),
    error = TRUE
  )
})

test_that("a column of the file isn't taken for the codes that missing_codes asks for", {
  withr::local_dir(withr::local_tempdir())
  haven::write_dta(data.frame(x = "a", x_missing = "b"), "data.dta")

  expect_snapshot(
    read_readstat("data.dta", missing_codes = "x"),
    error = TRUE
  )
})

test_that("missing_codes is an R error when the file has a column named like a codes column", {
  withr::local_dir(withr::local_tempdir())
  haven::write_dta(data.frame(x = 1, x_missing = 2), "data.dta")

  expect_snapshot(
    read_readstat("data.dta", missing_codes = TRUE),
    error = TRUE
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

      expect_error(read_readstat(cut), "may be truncated or damaged")
      expect_error(read_readstat_metadata(cut), "may be truncated or damaged")
    }
  }
})
