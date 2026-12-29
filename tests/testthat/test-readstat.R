# ReadStat's own tests: its writer wrote the files, and the tables of its tests
# say what is in them (see helper-readstat.R).

test_that("the data of ReadStat's test files is what its tests expect", {
  # `skip_values` marks columns whose values the format can't hold.
  read <- function(file) {
    columns <- read_codes(
      file$path,
      empty_as_na = FALSE,
      user_na = is_spss_file(file)
    )
    skip <- vapply(file$case$columns, `[[`, logical(1), "skip_values")
    lapply(columns[!skip], stored_numbers, ext = file$ext)
  }
  expected <- function(file) {
    columns <- Filter(\(x) !x$skip_values, file$case$columns)
    names(columns) <- vapply(columns, `[[`, character(1), "name")
    lapply(columns, function(column) {
      values <- readstat_values(column)
      if (is.character(values)) {
        values[is.na(values)] <- ""
      }
      values
    })
  }
  files <- readstat_files()

  expect_length(files, 696L)
  # Portable files have numbers in base 30, which ReadStat rounds.
  expect_equal_data(
    by_file(files, read),
    by_file(files, expected),
    tolerance = 1e-15
  )
})

test_that("columns of ReadStat's test files have their variables' labels", {
  files <- readstat_files()

  expect_equal_data(
    by_file(files, function(file) {
      label <- \(x) attr(x, "label", exact = TRUE) %||% NA_character_
      vapply(read_codes(file$path), label, character(1))
    }),
    by_file(files, function(file) {
      labels <- column_field(file$case, "label")
      names(labels) <- column_field(file$case, "name")
      labels
    })
  )
})

test_that("ReadStat's test files are read like haven", {
  # haven reads durations (DTIME) as hms, which is for times of day.
  as_haven <- function(df) {
    df[] <- lapply(df, \(x) if (is_duration(x)) hms::as_hms(x) else x)
    df
  }
  is_duration <- function(x) {
    inherits(x, "difftime") && !inherits(x, "hms")
  }
  files <- readstat_files()

  expect_equal_data(
    by_file(files, \(file) as_haven(read_codes(file$path))),
    by_file(files, \(file) read_haven(file$path))
  )
})

test_that("ReadStat's test files read a slice of rows", {
  slice <- function(df) slice_rows(df, intersect(2:3, seq_len(nrow(df))))
  files <- readstat_files()

  expect_equal_data(
    by_file(files, \(file) read_codes(file$path, skip = 1, n_max = 2)),
    by_file(files, \(file) slice(read_codes(file$path)))
  )
})

test_that("ReadStat's special missing values have their codes", {
  files <- Filter(\(file) file$ext %in% c("dta", "sas7bdat"), readstat_files())
  read <- function(file) {
    df <- read_codes(file$path, missing_codes = TRUE)
    codes <- as.list(df[grepl("_missing$", names(df))])
    Filter(\(x) !all(is.na(x)), codes)
  }
  expected <- function(file) {
    codes <- lapply(file$case$columns, function(column) {
      vapply(
        column$values,
        \(x) if (x[[1L]] == "tagged") readstat_value(x) else NA_character_,
        character(1)
      )
    })
    names(codes) <- paste0(column_field(file$case, "name"), "_missing")
    Filter(\(x) !all(is.na(x)), codes)
  }

  expect_equal(by_file(files, read), by_file(files, expected))
})

test_that("variables of ReadStat's test files have their names, labels and types", {
  files <- readstat_files()

  expect_equal(
    by_file(files, function(file) {
      as.list(read_readstat_metadata(file$path)$variables[c(
        "name",
        "label",
        "type"
      )])
    }),
    by_file(files, function(file) {
      is_text <- column_field(file$case, "type") %in% c("string", "string_ref")
      list(
        name = column_field(file$case, "name"),
        label = column_field(file$case, "label"),
        type = ifelse(is_text, "character", "numeric")
      )
    })
  )
})

test_that("variables of ReadStat's test files have their display formats", {
  # Only those the tests set: the writer gives the others the format's default.
  given <- function(file) !is.na(column_field(file$case, "format"))
  files <- Filter(\(file) any(given(file)), readstat_files())

  expect_gt(length(files), 0L)
  expect_equal(
    by_file(files, function(file) {
      read_readstat_metadata(file$path)$variables$format[given(file)]
    }),
    by_file(files, \(file) column_field(file$case, "format")[given(file)])
  )
})

test_that("ReadStat's SPSS files have their display widths", {
  widths <- function(file) as.integer(column_field(file$case, "display_width"))
  files <- Filter(
    \(file) is_spss_file(file) && any(widths(file) > 0L),
    readstat_files()
  )

  expect_gt(length(files), 0L)
  expect_equal(
    by_file(files, function(file) {
      meta <- read_readstat_metadata(file$path)
      meta$variables$display_width[widths(file) > 0L]
    }),
    by_file(files, \(file) widths(file)[widths(file) > 0L])
  )
})

test_that("ReadStat's SPSS files have their levels of measurement and alignments", {
  # The writer records them in its .sav and .zsav files only.
  codes <- function(file, field) as.integer(column_field(file$case, field))
  files <- Filter(
    \(file) file$ext %in% c("sav", "zsav") && any(codes(file, "measure") > 0L),
    readstat_files()
  )

  expect_gt(length(files), 0L)
  expect_equal(
    by_file(files, function(file) {
      variables <- read_readstat_metadata(file$path)$variables
      as.list(variables[c("measure", "alignment")])
    }),
    by_file(files, function(file) {
      list(
        measure = c("nominal", "ordinal", "scale")[codes(file, "measure")],
        alignment = c("left", "center", "right")[codes(file, "alignment")]
      )
    })
  )
})

test_that("ReadStat's test files have their labels, as long as the format allows", {
  # The writer cuts labels to what the format has room for.
  room <- c(por = 20L, dta104 = 31L, dta105 = 31L, xpt5 = 40L)
  files <- readstat_files()

  expect_equal(
    by_file(files, \(file) read_readstat_metadata(file$path)$label),
    by_file(files, function(file) {
      label <- file$case$label
      if (file$format %in% names(room)) {
        label <- trimws(substr(label, 1L, room[[file$format]]), "right")
      }
      if (nzchar(label)) label else NA_character_
    })
  )
})

test_that("ReadStat's test files have the numbers of rows they record", {
  files <- readstat_files()
  rows <- by_file(files, \(file) read_readstat_metadata(file$path)$n_rows)
  # .por and version 5 transport files don't record it, and 0 in those of
  # version 8 can also mean that the writer didn't know.
  recorded <- !vapply(files, FUN.VALUE = logical(1), function(file) {
    file$format %in%
      c("por", "xpt5") ||
      (file$format == "xpt8" && file$case$rows == 0L)
  })

  expect_equal(is.na(unlist(rows, use.names = FALSE)), !recorded)
  expect_equal(
    rows[recorded],
    by_file(files[recorded], \(file) file$case$rows)
  )
})

test_that("ReadStat's Stata and SPSS files have their value labels", {
  files <- Filter(
    \(file) file$ext == "dta" || is_spss_file(file),
    readstat_files()
  )
  sorted <- \(labels) lapply(labels, sort)
  read <- function(file) {
    meta <- read_readstat_metadata(file$path)
    lapply(meta[c("value_labels", "missing_labels")], sorted)
  }
  expected <- function(file) {
    list(
      value_labels = sorted(readstat_labels(file$case)),
      missing_labels = sorted(readstat_labels(file$case, missing = TRUE))
    )
  }

  expect_equal(by_file(files, read), by_file(files, expected))
})

test_that("ReadStat's SPSS files have their user-defined missing values", {
  files <- Filter(is_spss_file, readstat_files())

  expect_equal(
    by_file(files, function(file) {
      read_readstat_metadata(file$path)[c("na_values", "na_range")]
    }),
    by_file(files, function(file) {
      list(
        na_values = readstat_missing_values(file$case),
        na_range = readstat_missing_values(file$case, ranges = TRUE)
      )
    })
  )
})

test_that("ReadStat's SAS catalogs have the labels its tests expect", {
  is_catalog <- \(file) endsWith(file$file, ".sas7bcat")
  cases <- Filter(
    \(case) nzchar(case$id) && length(case$label_sets),
    readstat_cases()
  )
  n <- 0L
  for (case in cases) {
    for (catalog in Filter(is_catalog, case$files)) {
      for (set in case$label_sets) {
        values <- lapply(set$labels, \(x) readstat_value(x$value))
        names(values) <- vapply(set$labels, `[[`, character(1), "label")
        values <- unlist(values)
        # A data file with a column of the format the labels are for.
        path <- withr::local_tempfile(fileext = ".sas7bdat")
        x <- structure(unname(values), format.sas = set$name)
        suppressWarnings(haven::write_sas(tibble::tibble(x = x), path))
        meta <- read_sas_metadata(
          path,
          catalog_file = file.path(readstat_dir(), catalog$file)
        )

        expect_equal(meta$value_labels, list(x = values), label = catalog$file)
        n <- n + 1L
      }
    }
  }
  expect_equal(n, 10L)
})

test_that("a SAS catalog's format is found whatever its width and case", {
  catalog <- file.path(readstat_dir(), "20-01-sas7bcat.sas7bcat")
  path <- withr::local_tempfile(fileext = ".sas7bdat")

  for (format in c("LabelSet", "LABELSET.", "labelset8.", "LabelSet8.2")) {
    x <- structure(c(1, 2), format.sas = format)
    suppressWarnings(haven::write_sas(tibble::tibble(x = x), path))

    expect_equal_data(
      read_sas(path, catalog_file = catalog),
      tibble::tibble(x = c("One", "Two"))
    )
  }
})

test_that("the files other software wrote for ReadStat are read like haven", {
  paths <- readstat_resources()
  paths <- paths[!endsWith(paths, ".sas7bcat")]

  expect_length(paths, 11L)
  expected <- lapply(rlang::set_names(paths, basename), read_haven)
  # MINGUO is a date format of SAS that haven doesn't know.
  minguo <- expected$datetime.sas7bdat$Taiw
  expect_type(minguo, "double")
  expect_false(inherits(minguo, "Date"))
  expected$datetime.sas7bdat$Taiw <- as.Date(minguo, "1960-01-01")

  expect_equal_data(
    lapply(rlang::set_names(paths, basename), read_codes),
    expected
  )
})
