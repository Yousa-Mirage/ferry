# `col_select` as a tidyselect expression. haven's `col_select` is one too, and
# so gives the expected values, but it doesn't support predicates.

# A file with variables of several types, written by haven.
local_types <- function(env = parent.frame()) {
  path <- withr::local_tempfile(fileext = ".sav", .local_envir = env)
  df <- tibble::tibble(
    id = c(1, 2, 3),
    sex = haven::labelled(c(1, 2, 1), c(male = 1, female = 2)),
    name = c("a", "b", "c"),
    born = as.Date(c("2001-02-03", "1999-12-31", NA)),
    inc_2001 = structure(c(10, 20, 30), label = "Income in 2001"),
    inc_2002 = structure(c(11, 21, 31), label = "Income in 2002")
  )
  haven::write_sav(df, path)
  path
}

# Expect that ferry and haven read the same with the same `col_select`.
expect_selected_like_haven <- function(path, col_select) {
  expect_equal_data(
    read_codes(path, col_select = {{ col_select }}),
    haven::read_sav(path, col_select = {{ col_select }}) |>
      haven::zap_labels() |>
      haven::zap_meta()
  )
}

test_that("col_select takes names and ranges of columns, like in haven", {
  path <- local_types()

  expect_selected_like_haven(path, name)
  expect_selected_like_haven(path, c(name, id))
  expect_selected_like_haven(path, c("name", "id"))
  expect_selected_like_haven(path, sex:born)
  expect_selected_like_haven(path, c(3, 1))
})

test_that("col_select takes selection helpers and operators, like in haven", {
  path <- local_types()

  expect_selected_like_haven(path, starts_with("inc"))
  expect_selected_like_haven(path, matches("_2001$") | contains("am"))
  expect_selected_like_haven(path, !c(id, name))
  expect_selected_like_haven(path, -id)
  expect_selected_like_haven(path, c(born, everything()))
  expect_selected_like_haven(path, any_of(c("nope", "name")))
})

test_that("col_select can rename columns, like in haven", {
  path <- local_types()

  expect_selected_like_haven(path, c(key = id, name))
  # Names of other columns.
  expect_selected_like_haven(path, c(id = name, name = id))
})

test_that("several columns renamed at once are numbered, as in dplyr::select()", {
  path <- local_types()

  # haven gives both the name `income`.
  expect_named(
    read_sav(path, col_select = c(income = starts_with("inc"))),
    c("income1", "income2")
  )
})

test_that("col_select takes names in variables", {
  path <- local_types()
  columns <- c("name", "id")
  read <- function(...) read_sav(path, ...)
  read_embraced <- function(columns = NULL) {
    read_sav(path, col_select = {{ columns }})
  }

  expect_named(read(col_select = all_of(columns)), columns)
  expect_named(read_embraced(c(name, id)), columns)
  expect_identical(read_embraced(), read_sav(path))
})

test_that("predicates in col_select get the types that the columns are read as", {
  path <- local_types()

  expect_named(
    read_sav(path, col_select = where(is.numeric)),
    c("id", "inc_2001", "inc_2002")
  )
  # Without its labels, `sex` is a number.
  expect_named(
    read_sav(path, col_select = where(is.numeric), value_labels = FALSE),
    c("id", "sex", "inc_2001", "inc_2002")
  )
  expect_named(
    read_sav(path, col_select = where(\(x) inherits(x, "Date"))),
    "born"
  )
})

test_that("predicates in col_select get the labels of the variables", {
  path <- local_types()

  expect_named(
    read_sav(
      path,
      col_select = where(\(x) {
        isTRUE(grepl("2002", attr(x, "label"), fixed = TRUE))
      })
    ),
    "inc_2002"
  )
})

test_that("the types that predicates get are those of the columns, in every format", {
  files <- list.files(
    test_file(),
    pattern = "[.](dta|sas7bdat|xpt|sav|zsav|por)$",
    recursive = TRUE,
    full.names = TRUE
  )
  expect_gt(length(files), 0L)

  for (path in files) {
    all <- suppressWarnings(read_readstat(path))
    numbers <- vapply(all, is.numeric, logical(1))
    if (any(numbers)) {
      read <- suppressWarnings(
        read_readstat(path, col_select = where(is.numeric))
      )
      expect_equal_data(read, all[numbers])
    }
  }
})

test_that("codes columns are named after columns that col_select renames", {
  path <- fixture("stata", "missing_test.dta")
  all_codes <- add_missing_codes(read_haven(path), haven_missing_codes(path))
  expected <- all_codes[c("var2", "var2_missing", "var1", "var1_missing")]
  names(expected) <- c("x", "x_missing", "var1", "var1_missing")

  expect_equal_data(
    read_codes(path, col_select = c(x = var2, var1), missing_codes = TRUE),
    expected
  )
})

test_that("a read with col_select gives the warnings of the file once", {
  path <- withr::local_tempfile(fileext = ".sas7bdat")
  suppressWarnings(haven::write_sas(data.frame(x = 1:3, y = 4:6), path))
  # No encoding has this code.
  set_sas_encoding(path, 250)

  warnings <- capture_warnings(read_sas(path, col_select = x))
  expect_length(warnings, 1L)
  expect_identical(warnings, capture_warnings(read_sas(path)))
})
