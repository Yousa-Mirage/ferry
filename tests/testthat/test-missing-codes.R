test_that("missing_codes = TRUE adds the codes of the missing values haven keeps", {
  files <- setdiff(
    haven_fixtures(c("dta", "sas7bdat", "sav", "zsav")),
    differs_from_haven
  )

  for (file in files) {
    path <- fixture(file)

    expect_equal_data(
      without_data_warnings(read_codes(path, missing_codes = TRUE)),
      add_missing_codes(read_haven(path), haven_missing_codes(path))
    )
  }
})

test_that("missing_codes = TRUE adds the codes next to value labels, too", {
  files <- setdiff(
    haven_fixtures(c("dta", "sas7bdat", "sav", "zsav")),
    differs_from_haven
  )

  for (file in files) {
    path <- fixture(file)

    expect_equal_data(
      without_data_warnings(read_data(path, missing_codes = TRUE)),
      add_missing_codes(
        read_haven(path, value_labels = TRUE),
        haven_missing_codes(path)
      )
    )
  }
})

test_that("missing_codes = TRUE leaves the columns it adds codes for as they are", {
  for (file in intersect(differs_from_haven, haven_fixtures())) {
    path <- fixture(file)
    # stata1_encoding_118.dta holds invalid text: see test-warnings.R.
    without_codes <- without_data_warnings(read_codes(path))

    expect_equal_data(
      without_data_warnings(
        read_codes(path, missing_codes = TRUE)
      )[names(without_codes)],
      without_codes
    )
  }
})

test_that("Stata codes are the special missing values, null for plain missing values", {
  path <- fixture("stata", "missing_test.dta")

  expect_equal_data(
    read_codes(path, missing_codes = TRUE),
    data.frame(
      var1 = NA_real_,
      var1_missing = ".a",
      var2 = NA_real_,
      var2_missing = ".b",
      var3 = NA_real_,
      var3_missing = ".c",
      var4 = NA_real_,
      var4_missing = ".x",
      var5 = NA_real_,
      var5_missing = ".y",
      var6 = NA_real_,
      var6_missing = ".z",
      var7 = NA_real_,
      var7_missing = NA_character_,
      var8 = NA_real_,
      var8_missing = NA_character_,
      var9 = 1,
      var9_missing = NA_character_
    )
  )
})

test_that("SAS codes are the special missing values in upper case", {
  path <- fixture("sas", "haven", "tagged-na.sas7bdat")

  expect_equal_data(
    read_codes(path, missing_codes = TRUE),
    data.frame(
      x = c(1:5, NA, NA, NA),
      x_missing = c(rep(NA, 5), ".A", ".H", ".Z")
    )
  )
})

test_that("SPSS codes are the user-defined missing values as text", {
  path <- fixture("spss", "sample_missing.sav")

  expect_equal_data(
    read_codes(path, col_select = c("mynum", "myord"), missing_codes = TRUE),
    data.frame(
      mynum = with_label(
        c(1.1, 1.2, -1000.3, -1.4, 1000.3, NA, NA),
        "numeric"
      ),
      mynum_missing = c(rep(NA, 5), "-1", "2500"),
      myord = with_label(c(1, 2, 3, 1, 1, NA, NA), "ordinal"),
      myord_missing = c(rep(NA, 5), "-1", "-3")
    )
  )
})

test_that("missing_codes = TRUE adds no codes for SPSS columns without user-defined missing values", {
  path <- fixture("spss", "sample_missing.sav")

  expect_equal_data(
    read_codes(path, col_select = c("mychar", "mydate"), missing_codes = TRUE),
    read_haven(path)[c("mychar", "mydate")]
  )
})

test_that("missing_codes names the columns to add codes for", {
  path <- fixture("stata", "missing_test.dta")
  all_codes <- add_missing_codes(read_haven(path), haven_missing_codes(path))

  expect_equal_data(
    read_codes(path, missing_codes = c("var3", "var1")),
    all_codes[c(
      "var1",
      "var1_missing",
      "var2",
      "var3",
      "var3_missing",
      paste0("var", 4:9)
    )]
  )
})

test_that("codes columns follow their columns in col_select's order", {
  path <- fixture("stata", "missing_test.dta")
  all_codes <- add_missing_codes(read_haven(path), haven_missing_codes(path))

  expect_equal_data(
    read_codes(path, col_select = c("var2", "var1"), missing_codes = TRUE),
    all_codes[c("var2", "var2_missing", "var1", "var1_missing")]
  )
})

test_that("codes columns hold the rows skip and n_max select", {
  path <- fixture("sas", "haven", "tagged-na.sas7bdat")
  all_rows <- add_missing_codes(read_haven(path), haven_missing_codes(path))

  expect_equal_data(
    read_codes(path, skip = 4, n_max = 3, missing_codes = TRUE),
    slice_rows(all_rows, 5:7)
  )
})

test_that("SPSS codes are the missing values and not their labels", {
  path <- withr::local_tempfile(fileext = ".sav")
  df <- data.frame(id = 1:4)
  df$x <- haven::labelled_spss(
    c(1, -98, -99, 2),
    c(yes = 1, refused = -98, refused = -99),
    na_values = c(-98, -99)
  )
  df$s <- haven::labelled_spss(
    c("a", "X", "Y", "b"),
    c(first = "a", refused = "X", refused = "Y"),
    na_values = c("X", "Y")
  )
  haven::write_sav(df, path)

  expect_equal_data(
    read_data(path, missing_codes = TRUE),
    data.frame(
      id = 1:4,
      x = c("yes", NA, NA, "2"),
      x_missing = c(NA, "-98", "-99", NA),
      s = c("first", NA, NA, "b"),
      s_missing = c(NA, "X", "Y", NA)
    )
  )
})
