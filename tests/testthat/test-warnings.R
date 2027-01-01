test_that("compressed SAS rows with a corrupt length are read up to the end of the row, with a warning", {
  expected <- read_haven(fixture("sas", "data_pandas", "test2.sas7bdat"))
  path <- local_corrupt_sas(c(2, 4))

  expect_warning(
    df <- read_codes(path),
    class = "ferry_warning_corrupt_row_length"
  )
  expect_equal_data(df, expected)
})

test_that("read warnings share the class ferry_warning", {
  path <- local_corrupt_sas(2)

  expect_warning(
    read_sas(path),
    class = "ferry_warning"
  )
})

test_that("the corrupt row length warning names the row", {
  path <- local_corrupt_sas(2)

  expect_snapshot(df <- read_sas(path), cnd_class = TRUE)
})

test_that("the corrupt row length warning lists only the first five rows", {
  path <- local_corrupt_sas(1:10)

  expect_snapshot(df <- read_sas(path), cnd_class = TRUE)
})

test_that("rows worked around before a read fails are warned about before the error", {
  path <- local_corrupt_sas(c(2, 6), cut = c(FALSE, TRUE))

  expect_snapshot(read_sas(path), error = TRUE, cnd_class = TRUE)
})

# Work in a temporary directory for the rest of the calling test, holding the
# SAS file "pages.sas7bdat" of 9000 rows on several pages, which are read by
# several jobs if there are threads for them. The compressed rows `rows` have a
# corrupt length, as `corrupt_sas_row_lengths()` makes it.
local_corrupt_sas_pages <- function(rows, cut = FALSE, env = parent.frame()) {
  withr::local_dir(withr::local_tempdir(.local_envir = env), .local_envir = env)
  path <- "pages.sas7bdat"
  df <- data.frame(row = 1:9000, text = strrep("a", 2000))
  haven::write_sas(df, path, compress = "char")
  corrupt_sas_row_lengths(path, rows, cut = cut)
}

test_that("the corrupt row length warning names rows of the file with any threads", {
  path <- local_corrupt_sas_pages(c(3, 5000, 8800))

  expect_snapshot(df <- read_sas(path, threads = 1), cnd_class = TRUE)
  expect_snapshot(df <- read_sas(path, threads = 4), cnd_class = TRUE)
})

test_that("rows that aren't read aren't warned about with any threads", {
  path <- local_corrupt_sas_pages(c(3, 4900, 5000, 8800))

  expect_snapshot(
    df <- read_sas(path, skip = 2000, n_max = 3000, threads = 1),
    cnd_class = TRUE
  )
  expect_snapshot(
    df <- read_sas(path, skip = 2000, n_max = 3000, threads = 4),
    cnd_class = TRUE
  )
})

test_that("rows after one a read fails at aren't warned about with any threads", {
  path <- local_corrupt_sas_pages(c(3, 5000, 5001, 8800), c(FALSE, TRUE, FALSE))

  expect_snapshot(read_sas(path, threads = 1), error = TRUE, cnd_class = TRUE)
  expect_snapshot(read_sas(path, threads = 4), error = TRUE, cnd_class = TRUE)
})

test_that("a row that can't be read is no error if it isn't asked for", {
  path <- local_corrupt_sas_pages(5000, cut = TRUE)

  df <- data.frame(row = 1:4999, text = strrep("a", 2000))
  expect_equal_data(read_codes(path, n_max = 4999, threads = 4), df)
})

test_that("only text that is read is counted as invalid with any threads", {
  withr::local_dir(withr::local_tempdir())
  text <- rep(strrep("a", 2000), 9000)
  text[c(1, 1999, 2001, 5000, 5001, 9000)] <- "Dxsseldorf"
  haven::write_sas(data.frame(text = text), "text.sas7bdat")
  patch_file("text.sas7bdat", "Dxss", charToRaw("D\xfcss"))

  for (threads in c(1, 4)) {
    expect_snapshot(
      df <- read_sas(
        "text.sas7bdat",
        skip = 2000,
        n_max = 3000,
        threads = threads
      ),
      cnd_class = TRUE
    )
  }
})

test_that("an intact compressed SAS file reads without a warning", {
  path <- fixture("sas", "data_pandas", "test2.sas7bdat")

  expect_no_warning(read_sas(path))
})

test_that("SAS column names past the column text are read from its last block, with a warning", {
  # haven errors.
  path <- withr::local_tempfile(fileext = ".sas7bdat")
  haven::write_sas(data.frame(a = 1:2, b = c("x", "y"), c = 3:4), path)
  expected <- read_haven(path)
  corrupt_sas_column_names(path, c(1, 3))

  expect_warning(
    df <- read_codes(path),
    class = "ferry_warning_column_text_out_of_range"
  )
  expect_equal_data(df, expected)
})

test_that("the column text warning names the columns", {
  withr::local_dir(withr::local_tempdir())
  haven::write_sas(
    data.frame(a = 1:2, b = c("x", "y"), c = 3:4),
    "names.sas7bdat"
  )
  corrupt_sas_column_names("names.sas7bdat", c(1, 3))

  expect_snapshot(df <- read_sas("names.sas7bdat"), cnd_class = TRUE)
})

test_that("the column text warning names only the first of many columns", {
  withr::local_dir(withr::local_tempdir())
  haven::write_sas(
    as.data.frame(matrix(1:14, nrow = 2)),
    "names.sas7bdat"
  )
  corrupt_sas_column_names("names.sas7bdat", 1:7)

  expect_snapshot(df <- read_sas("names.sas7bdat"), cnd_class = TRUE)
})

test_that("a SAS catalog block that can't be read in full keeps the labels read, with a warning", {
  # haven errors.
  path <- fixture("sas", "haven", "hadley.sas7bdat")
  catalog <- fixture("sas", "haven", "formats.sas7bcat")
  corrupt <- withr::local_tempfile(fileext = ".sas7bcat")
  file.copy(catalog, corrupt)
  corrupt_catalog_label_count(corrupt, "$GENDER")

  expect_warning(
    df <- read_data(path, catalog_file = corrupt),
    class = "ferry_warning_unreadable_catalog_blocks"
  )
  expect_equal_data(
    df,
    read_haven(path, value_labels = TRUE, catalog_file = catalog)
  )
})

test_that("the catalog warning names the catalog", {
  path <- normalizePath(fixture("sas", "haven", "hadley.sas7bdat"))
  catalog <- normalizePath(fixture("sas", "haven", "formats.sas7bcat"))
  withr::local_dir(withr::local_tempdir())
  file.copy(catalog, "formats.sas7bcat")
  corrupt_catalog_label_count("formats.sas7bcat", "$GENDER")

  expect_snapshot(
    df <- read_sas(path, catalog_file = "formats.sas7bcat"),
    cnd_class = TRUE
  )
})

test_that("the metadata of a SAS file has the warnings of its catalog and column text", {
  path <- normalizePath(fixture("sas", "haven", "hadley.sas7bdat"))
  catalog <- normalizePath(fixture("sas", "haven", "formats.sas7bcat"))
  withr::local_dir(withr::local_tempdir())
  file.copy(path, "names.sas7bdat")
  corrupt_sas_column_names("names.sas7bdat", 1)
  file.copy(catalog, "formats.sas7bcat")
  corrupt_catalog_label_count("formats.sas7bcat", "$GENDER")

  expect_snapshot(
    meta <- read_sas_metadata(
      "names.sas7bdat",
      catalog_file = "formats.sas7bcat"
    ),
    cnd_class = TRUE
  )
})

test_that("the warnings of a SAS file whose metadata can't be read come before the error", {
  withr::local_dir(withr::local_tempdir())
  haven::write_sas(data.frame(x = "abc"), "arabic.sas7bdat")
  set_sas_encoding("arabic.sas7bdat", 70)
  writeBin(raw(1000), "formats.sas7bcat")

  expect_snapshot(
    read_sas_metadata("arabic.sas7bdat", catalog_file = "formats.sas7bcat"),
    error = TRUE,
    cnd_class = TRUE
  )
})

test_that("a SAS encoding decoded as another is warned about", {
  withr::local_dir(withr::local_tempdir())
  haven::write_sas(data.frame(x = "abc"), "arabic.sas7bdat")
  set_sas_encoding("arabic.sas7bdat", 70)

  expect_snapshot(df <- read_sas("arabic.sas7bdat"), cnd_class = TRUE)
})

test_that("the encoding of a SAS catalog that is decoded as another is warned about", {
  path <- normalizePath(test_file("haven/sas/utf8-catalog.sas7bdat"))
  catalog <- normalizePath(test_file("haven/sas/utf8-catalog.sas7bcat"))
  withr::local_dir(withr::local_tempdir())
  file.copy(path, "data.sas7bdat")
  file.copy(catalog, "arabic.sas7bcat")
  set_sas_encoding("arabic.sas7bcat", 70)

  expect_snapshot(
    df <- read_sas("data.sas7bdat", catalog_file = "arabic.sas7bcat"),
    cnd_class = TRUE
  )

  # The data file, too.
  set_sas_encoding("data.sas7bdat", 99)
  expect_snapshot(
    df <- read_sas("data.sas7bdat", catalog_file = "arabic.sas7bcat"),
    cnd_class = TRUE
  )
})

test_that("an unknown SAS encoding is warned about", {
  withr::local_dir(withr::local_tempdir())
  haven::write_sas(data.frame(x = "abc"), "unknown.sas7bdat")
  set_sas_encoding("unknown.sas7bdat", 99)

  expect_snapshot(df <- read_sas("unknown.sas7bdat"), cnd_class = TRUE)
})

test_that("an SPSS encoding that can't be decoded is warned about", {
  withr::local_dir(withr::local_tempdir())
  haven::write_sav(data.frame(x = "abc"), "thai.sav")
  set_sav_encoding("thai.sav", "MACTHAI")
  haven::write_sav(data.frame(x = "abc"), "johab.sav")
  set_sav_code_page("johab.sav", 1361)

  expect_snapshot(df <- read_sav("thai.sav"), cnd_class = TRUE)
  expect_snapshot(df <- read_sav("johab.sav"), cnd_class = TRUE)
  expect_snapshot(meta <- read_sav_metadata("johab.sav"), cnd_class = TRUE)
})

test_that("a SAS file with no recorded encoding reads without a warning", {
  path <- withr::local_tempfile(fileext = ".sas7bdat")
  haven::write_sas(data.frame(x = "abc"), path)
  set_sas_encoding(path, 0)

  expect_no_warning(read_sas(path))
})

test_that("the invalid text warning counts the values and suggests encoding", {
  # A Stata 118 file holding Latin-1 text.
  local_fixtures_dir()

  expect_snapshot(
    df <- read_dta("stata/stata1_encoding_118.dta"),
    cnd_class = TRUE
  )
})

test_that("text read in the encoding it's in has no invalid text warning", {
  path <- fixture("stata", "stata1_encoding_118.dta")

  expect_no_warning(df <- read_codes(path, encoding = "latin1"))
  expect_equal_data(df, read_haven(path, encoding = "latin1"))
})

test_that("the invalid text warning lists only the first five columns", {
  withr::local_dir(withr::local_tempdir())
  text <- c("Dxsseldorf", "ok", "Dxsseldorf")
  haven::write_sav(
    as.data.frame(setNames(rep(list(text), 7), paste0("v", 1:7))),
    "latin1.sav",
    compress = "none"
  )
  patch_file("latin1.sav", "Dxss", charToRaw("D\xfcss"))

  expect_snapshot(df <- read_sav("latin1.sav"), cnd_class = TRUE)
})

test_that("the cut-off text warning counts the values of each column", {
  withr::local_dir(withr::local_tempdir())
  # In Windows-1252, where "\u00e9" is a byte that starts a character in UTF-8.
  haven::write_xpt(
    data.frame(a = c("cafx", "ok"), b = c("cafx", "cafx"), c = "ok"),
    "cafe.xpt",
    name = "data"
  )
  patch_file("cafe.xpt", "cafx", charToRaw("caf\xe9"))

  expect_snapshot(df <- read_xpt("cafe.xpt"), cnd_class = TRUE)
  expect_equal_data(df, data.frame(a = c("caf", "ok"), b = "caf", c = "ok"))
})

test_that("cut-off text is counted once per value however the rows are split", {
  path <- withr::local_tempfile(fileext = ".sas7bdat")
  text <- rep(strrep("a", 2000), 9000)
  text[c(1, 1999, 2001, 5000, 5001, 9000)] <- "cafx"
  haven::write_sas(data.frame(text = text), path)
  patch_file(path, "cafx", charToRaw("caf\xe9"))

  for (threads in c(1, 4)) {
    expect_warning(
      read_sas(path, skip = 2000, n_max = 3000, threads = threads),
      "^2 text values",
      class = "ferry_warning_cut_off_text"
    )
  }
})

test_that("a strL that ends inside a character is warned about", {
  path <- withr::local_tempfile(fileext = ".dta")
  long <- strrep("a", 3000)
  haven::write_dta(data.frame(x = c(paste0(long, "QQ"), "ok")), path)
  patch_file(
    path,
    paste0(long, "QQ"),
    c(charToRaw(long), as.raw(c(0xe4, 0xb8)))
  )

  expect_warning(
    df <- read_codes(path),
    class = "ferry_warning_cut_off_text"
  )
  expect_equal_data(df, data.frame(x = c(long, "ok")))
})

test_that("a strL is warned about once per row that has it", {
  path <- withr::local_tempfile(fileext = ".dta")
  long <- strrep("a", 3000)
  # haven stores the two texts once.
  haven::write_dta(data.frame(x = rep(c(paste0(long, "Q"), "ok"), 50)), path)
  patch_file(path, paste0(long, "Q"), c(charToRaw(long), as.raw(0xc3)))

  for (threads in c(1, 4)) {
    expect_warning(
      read_dta(path, skip = 10, n_max = 20, threads = threads),
      "^10 text values",
      class = "ferry_warning_cut_off_text"
    )
  }
})

test_that("text that is invalid and cut off is warned about as both", {
  path <- local_written(data.frame(x = c("QRST", "ok")), "xpt", name = "data")
  patch_file(path, "QRST", as.raw(c(0x61, 0xff, 0x62, 0xc3)))

  expect_warning(
    expect_warning(
      df <- read_xpt(path),
      "^1 text value ",
      class = "ferry_warning_invalid_text"
    ),
    "^1 text value ",
    class = "ferry_warning_cut_off_text"
  )
  expect_equal_data(df, data.frame(x = c("a\ufffdb", "ok")))
})

test_that("invalid text in a SAS file is read as U+FFFD, with a warning", {
  path <- withr::local_tempfile(fileext = ".sas7bdat")
  haven::write_sas(data.frame(x = c("Dxsseldorf", "ok")), path)
  patch_file(path, "Dxss", charToRaw("D\xfcss"))

  expect_warning(
    df <- read_codes(path),
    class = "ferry_warning_invalid_text"
  )
  expect_equal_data(df, data.frame(x = c("D\ufffdsseldorf", "ok")))
})

test_that("invalid text in an xpt file is read as U+FFFD, with a warning", {
  path <- withr::local_tempfile(fileext = ".xpt")
  haven::write_xpt(data.frame(x = c("Dxsseldorf", "ok")), path)
  patch_file(path, "Dxss", charToRaw("D\xfcss"))

  expect_warning(
    df <- read_codes(path),
    class = "ferry_warning_invalid_text"
  )
  expect_equal_data(df, data.frame(x = c("D\ufffdsseldorf", "ok")))
})

# Write `df` with haven to an SPSS file, and make its encoding GBK (code page
# 936), which its text is in if it is ASCII.
write_gbk_sav <- function(df, path) {
  haven::write_sav(df, path, compress = "none")
  patch_file(path, "UTF-8", charToRaw("CP936"))
  patch_file(path, writeBin(65001L, raw()), writeBin(936L, raw()))
}

test_that("text of an xpt file is read up to a NUL, like haven, with a warning", {
  path <- withr::local_tempfile(fileext = ".xpt")
  haven::write_xpt(data.frame(x = c("abQcd", "ok", "Qab", "abQce")), path)
  patch_file(path, "Q", as.raw(0))

  expect_warning(
    df <- read_codes(path),
    class = "ferry_warning_text_after_nul"
  )
  expect_equal_data(df, read_haven(path))
})

test_that("text of an SPSS file is read up to a NUL, like haven, with a warning", {
  path <- withr::local_tempfile(fileext = ".sav")
  long <- strrep("k", 300)
  df <- data.frame(
    x = c("abQcd", "ok", "Qab"),
    y = paste0(long, c("Qa", "", "b"))
  )
  write_gbk_sav(df, path)
  patch_file(path, "Q", as.raw(0))

  expect_warning(
    df <- read_codes(path),
    class = "ferry_warning_text_after_nul"
  )
  expect_equal_data(df, read_haven(path))
})

test_that("NULs are left out of the text of UTF-8 SPSS files, like haven", {
  path <- withr::local_tempfile(fileext = ".sav")
  haven::write_sav(data.frame(x = c("abQcd", "ok")), path, compress = "none")
  patch_file(path, "Q", as.raw(0))

  expect_no_warning(df <- read_codes(path))
  expect_equal_data(df, read_haven(path))
})

test_that("value labels are read up to a NUL, like haven", {
  path <- withr::local_tempfile(fileext = ".sav")
  df <- data.frame(x = haven::labelled(c(1, 2), c(lowQer = 1, high = 2)))
  write_gbk_sav(df, path)
  patch_file(path, "Q", as.raw(0))

  df <- read_data(path)
  expect_equal_data(df, data.frame(x = c("low", "high")))
  expect_equal_data(df, read_haven(path, value_labels = TRUE))
})

test_that("the warning about NULs names the columns", {
  withr::local_dir(withr::local_tempdir())
  df <- data.frame(a = c("abQcd", "abQce"), b = "ok", c = c("Qx", "y"))
  haven::write_xpt(df, "nuls.xpt")
  patch_file("nuls.xpt", "Q", as.raw(0))

  expect_snapshot(df <- read_xpt("nuls.xpt"), cnd_class = TRUE)
})

# A Stata file at `path` whose third value of `x`, a strL, isn't in it.
write_missing_strl <- function(path) {
  text <- strrep(c("a", "b", "c"), 3000)
  haven::write_dta(data.frame(x = c(text, "")), path)
  bytes <- readBin(path, "raw", file.size(path))
  # Before a strL's text are its row (8 bytes), type (1) and length (4).
  at <- grepRaw(charToRaw(text[[3]]), bytes, fixed = TRUE)
  stopifnot(bytes[at - 13L] == as.raw(3))
  bytes[at - 13L] <- as.raw(99)
  writeBin(bytes, path)
}

test_that("strLs that aren't in a Stata file are NA, with a warning", {
  path <- withr::local_tempfile(fileext = ".dta")
  write_missing_strl(path)

  expect_warning(
    df <- read_codes(path, empty_as_na = FALSE),
    class = "ferry_warning_missing_long_text"
  )
  expect_equal_data(
    df,
    data.frame(x = c(strrep(c("a", "b"), 3000), NA, ""))
  )
})

test_that("strLs that aren't in a Stata file are NA in haven too", {
  path <- withr::local_tempfile(fileext = ".dta")
  write_missing_strl(path)

  df <- suppressWarnings(
    read_codes(path),
    classes = "ferry_warning_missing_long_text"
  )
  expect_equal_data(df, read_haven(path))
})

test_that("strLs that aren't in a Stata file are warned about if their rows are read", {
  path <- withr::local_tempfile(fileext = ".dta")
  write_missing_strl(path)

  expect_no_warning(df <- read_codes(path, n_max = 2))
  expect_equal_data(df, data.frame(x = strrep(c("a", "b"), 3000)))

  expect_warning(
    df <- read_codes(path, skip = 2, empty_as_na = FALSE),
    class = "ferry_warning_missing_long_text"
  )
  expect_equal_data(df, data.frame(x = c(NA, "")))
})

test_that("the warning about missing strLs names the columns", {
  withr::local_dir(withr::local_tempdir())
  write_missing_strl("long.dta")

  expect_snapshot(df <- read_dta("long.dta"), cnd_class = TRUE)
})

test_that("the warning about dates with a fraction says how to keep it", {
  withr::local_dir(withr::local_tempdir())
  df <- data.frame(
    start = structure(c(21000.5, 21001), format.sas = "DATE9"),
    end = structure(c(21002.25, 21003.75), format.sas = "DATE9")
  )
  suppressWarnings(haven::write_sas(df, "visits.sas7bdat"))

  expect_snapshot(df <- read_sas("visits.sas7bdat"), cnd_class = TRUE)
  expect_snapshot(
    df <- read_sas("visits.sas7bdat", col_select = "start"),
    cnd_class = TRUE
  )
})
