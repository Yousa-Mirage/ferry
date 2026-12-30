# arguments are checked before reading, naming the function called

    Code
      read_readstat("missing.dta")
    Condition
      Error in `read_readstat()`:
      ! File 'missing.dta' doesn't exist.
    Code
      read_readstat(1)
    Condition
      Error in `read_readstat()`:
      ! `path` must be a single file path, not a number.
    Code
      read_readstat("folder.dta")
    Condition
      Error in `read_readstat()`:
      ! 'folder.dta' is a directory, not a file.
    Code
      read_readstat("data.bin")
    Condition
      Error in `read_readstat()`:
      ! Can't tell the format of 'data.bin' from its extension.
      i Known extensions: "sas7bdat", "xpt", "xpt5", "xpt8", "dta", "sav", "zsav", and "por".
      i Set `format`, or use `read_dta()`, `read_sas()`, `read_xpt()`, `read_sav()`, or `read_por()`.
    Code
      read_readstat("data.dta", format = "stat")
    Condition
      Error in `read_readstat()`:
      ! `format` must be one of "sas", "xpt", "stata", "spss", or "por", not "stat".
      i Did you mean "stata"?
    Code
      read_readstat("data.dta", skip = -1)
    Condition
      Error in `read_readstat()`:
      ! `skip` must be a non-negative whole number, not -1.
    Code
      read_readstat("data.dta", n_max = 1.5)
    Condition
      Error in `read_readstat()`:
      ! `n_max` must be a non-negative whole number, not 1.5.
    Code
      read_readstat("data.dta", n_max = -Inf)
    Condition
      Error in `read_readstat()`:
      ! `n_max` must be a non-negative whole number, not -Inf.
    Code
      read_readstat("data.dta", value_labels = NA)
    Condition
      Error in `read_readstat()`:
      ! `value_labels` must be `TRUE` or `FALSE`, not `NA`.
    Code
      read_readstat("data.dta", empty_as_na = "yes")
    Condition
      Error in `read_readstat()`:
      ! `empty_as_na` must be `TRUE` or `FALSE`, not a string.
    Code
      read_readstat("data.dta", user_na = NA)
    Condition
      Error in `read_readstat()`:
      ! `user_na` must be `TRUE` or `FALSE`, not `NA`.
    Code
      read_readstat("data.dta", threads = 0)
    Condition
      Error in `read_readstat()`:
      ! `threads` must be a whole number of at least 1, not 0.

# URLs are an error saying to download the file

    Code
      read_sav("https://example.com/data.sav")
    Condition
      Error in `read_sav()`:
      ! `path` must be a file on this computer, not a URL.
      i Download <https://example.com/data.sav> first, e.g. with `utils::download.file()` and `mode = "wb"`.
    Code
      read_readstat_metadata("ftp://example.com/data.dta")
    Condition
      Error in `read_readstat_metadata()`:
      ! `path` must be a file on this computer, not a URL.
      i Download <ftp://example.com/data.dta> first, e.g. with `utils::download.file()` and `mode = "wb"`.

# compressed files are an error saying to decompress them

    Code
      read_readstat("data.dta.bz2")
    Condition
      Error in `read_readstat()`:
      ! 'data.dta.bz2' is compressed (bzip2).
      i Decompress it first, and read the file that was in it.
    Code
      read_dta("data.dta.xz")
    Condition
      Error in `read_dta()`:
      ! 'data.dta.xz' is compressed (xz).
      i Decompress it first, and read the file that was in it.
    Code
      read_dta_metadata("gzip.dta")
    Condition
      Error in `read_dta_metadata()`:
      ! 'gzip.dta' is compressed (gzip).
      i Decompress it first, and read the file that was in it.
    Code
      read_sav("data.zip")
    Condition
      Error in `read_sav()`:
      ! 'data.zip' is compressed (zip).
      i Decompress it first, and read the file that was in it.

# reader failures name the file

    Code
      read_sav("empty.dta")
    Condition <ferry_error_truncated>
      Error in `read_sav()`:
      ! 'empty.dta' ends too early.
      i It may be damaged, or not have been copied or downloaded completely.

# unknown columns in col_select are an error naming them

    Code
      read_sav("iris.sav", col_select = c("Species", "no_such_column"))
    Condition <ferry_error_unknown_column>
      Error in `read_sav()`:
      ! `col_select` names a column that isn't in 'iris.sav': "no_such_column".
      i The file has 5 columns: "Sepal.Length", "Sepal.Width", "Petal.Length", "Petal.Width", and "Species".
    Code
      read_sav("iris.sav", col_select = c("nope", "{neither}"))
    Condition <ferry_error_unknown_column>
      Error in `read_sav()`:
      ! `col_select` names columns that aren't in 'iris.sav': "nope" and "{neither}".
      i The file has 5 columns: "Sepal.Length", "Sepal.Width", "Petal.Length", "Petal.Width", and "Species".
    Code
      read_sav("one.sav", col_select = "nope")
    Condition <ferry_error_unknown_column>
      Error in `read_sav()`:
      ! `col_select` names a column that isn't in 'one.sav': "nope".
      i The file has 1 column: "x".
    Code
      read_sav("iris.sav", col_select = c(Species, nope))
    Condition <ferry_error_unknown_column>
      Error in `read_sav()`:
      ! `col_select` names a column that isn't in 'iris.sav': "nope".
      i The file has 5 columns: "Sepal.Length", "Sepal.Width", "Petal.Length", "Petal.Width", and "Species".
    Code
      read_sav("iris.sav", col_select = all_of(c("Species", "nope", "no")))
    Condition <ferry_error_unknown_column>
      Error in `read_sav()`:
      ! `col_select` names columns that aren't in 'iris.sav': "nope" and "no".
      i The file has 5 columns: "Sepal.Length", "Sepal.Width", "Petal.Length", "Petal.Width", and "Species".

# unknown columns with a name like that of another one suggest it

    Code
      read_sav("iris.sav", col_select = "species")
    Condition <ferry_error_unknown_column>
      Error in `read_sav()`:
      ! `col_select` names a column that isn't in 'iris.sav': "species".
      i Did you mean "Species"?
    Code
      read_sav("iris.sav", col_select = c("Sepal.Lenght", "Petal.width"))
    Condition <ferry_error_unknown_column>
      Error in `read_sav()`:
      ! `col_select` names columns that aren't in 'iris.sav': "Sepal.Lenght" and "Petal.width".
      i Did you mean "Sepal.Length" and "Petal.Width"?

# selections that aren't possible are an error

    Code
      read_sav("iris.sav", col_select = starts_with("x"))
    Condition
      Error in `read_sav()`:
      ! `col_select` selects no columns of 'iris.sav'.
      i Use `NULL` to read all columns.
    Code
      read_sav("iris.sav", col_select = character())
    Condition
      Error in `read_sav()`:
      ! `col_select` selects no columns of 'iris.sav'.
      i Use `NULL` to read all columns.
    Code
      read_sav("iris.sav", col_select = 9)
    Condition
      Error in `read_sav()`:
      ! Can't select columns past the end.
      i Location 9 doesn't exist.
      i There are only 5 columns.
    Code
      read_sav("iris.sav", col_select = TRUE)
    Condition
      Error in `read_sav()`:
      ! Can't select columns.
      x Subscript must be numeric or character, not `TRUE`.
    Code
      read_sav("iris.sav", col_select = c("Species", NA))
    Condition
      Error in `read_sav()`:
      ! Selections can't have missing values.
    Code
      read_sav("iris.sav", col_select = c(x = Species, x = Petal.Width))
    Condition
      Error in `read_sav()`:
      ! Names must be unique.
      x These names are duplicated:
        * "x" at locations 1 and 2.
    Code
      read_sav("iris.sav", col_select = no_such_helper())
    Condition
      Error in `read_sav()`:
      Caused by error in `no_such_helper()`:
      ! could not find function "no_such_helper"

# a column can't be renamed to the name of another one's codes

    Code
      read_dta("data.dta", col_select = c(a, a_missing = b), missing_codes = "a")
    Condition
      Error in `read_dta()`:
      ! `col_select` can't rename a column to "a_missing": `missing_codes` adds one of that name.

# arguments after the path must be named

    Code
      read_readstat("data.dta", x)
    Condition
      Error in `read_readstat()`:
      ! `...` must be empty.
      x Problematic argument:
      * ..1 = x
      i Did you forget to name an argument?
    Code
      read_sas("data.sas7bdat", "formats.sas7bcat")
    Condition
      Error in `read_sas()`:
      ! `...` must be empty.
      x Problematic argument:
      * ..1 = "formats.sas7bcat"
      i Did you forget to name an argument?
    Code
      read_dta("data.dta", "latin1")
    Condition
      Error in `read_dta()`:
      ! `...` must be empty.
      x Problematic argument:
      * ..1 = "latin1"
      i Did you forget to name an argument?
    Code
      read_spss("data.sav", 1)
    Condition
      Error in `read_spss()`:
      ! `...` must be empty.
      x Problematic argument:
      * ..1 = 1
      i Did you forget to name an argument?
    Code
      read_readstat_metadata("data.dta", "stata")
    Condition
      Error in `read_readstat_metadata()`:
      ! `...` must be empty.
      x Problematic argument:
      * ..1 = "stata"
      i Did you forget to name an argument?
    Code
      read_sas_metadata("data.sas7bdat", "formats.sas7bcat")
    Condition
      Error in `read_sas_metadata()`:
      ! `...` must be empty.
      x Problematic argument:
      * ..1 = "formats.sas7bcat"
      i Did you forget to name an argument?

# unknown and abbreviated names of arguments are an error

    Code
      read_readstat("data.dta", n_rows = 1)
    Condition
      Error in `read_readstat()`:
      ! `...` must be empty.
      x Problematic argument:
      * n_rows = 1
    Code
      read_dta("data.dta", n = 1)
    Condition
      Error in `read_dta()`:
      ! `...` must be empty.
      x Problematic argument:
      * n = 1

# a column name the file has twice is an R error

    Code
      read_dta("repeated.dta")
    Condition <ferry_error_repeated_column>
      Error in `read_dta()`:
      ! 'repeated.dta' has more than one column named "var1".
      i Use `col_select` to read other columns.
    Code
      read_dta("repeated.dta", col_select = c("other", "var1"))
    Condition <ferry_error_repeated_column>
      Error in `read_dta()`:
      ! 'repeated.dta' has more than one column named "var1".
      i Use `col_select` to read other columns.

# a corrupt file is an R error, not a crash

    Code
      read_readstat("sas/data/invalid_magic_number.err", format = "sas")
    Condition <ferry_error_wrong_format>
      Error in `read_readstat()`:
      ! 'sas/data/invalid_magic_number.err' isn't a SAS data file.
      i It may have the wrong extension, or be damaged.

# an SPSS file cut off inside a row is an error, like haven

    Code
      read_sav("cut.sav")
    Condition <ferry_error_truncated>
      Error in `read_sav()`:
      ! 'cut.sav' ends too early.
      i It may be damaged, or not have been copied or downloaded completely.

# metadata reader failures name the file

    Code
      read_readstat_metadata("missing.dta")
    Condition <rlang_error>
      Error in `read_readstat_metadata()`:
      ! File 'missing.dta' doesn't exist.
    Code
      read_readstat_metadata("empty.dta", format = "stat")
    Condition <rlang_error>
      Error in `read_readstat_metadata()`:
      ! `format` must be one of "sas", "xpt", "stata", "spss", or "por", not "stat".
      i Did you mean "stata"?
    Code
      read_readstat_metadata("empty.dta")
    Condition <ferry_error_truncated>
      Error in `read_readstat_metadata()`:
      ! 'empty.dta' ends too early.
      i It may be damaged, or not have been copied or downloaded completely.

# metadata errors name the metadata reader called and suggest the others

    Code
      read_readstat_metadata("data.bin")
    Condition <rlang_error>
      Error in `read_readstat_metadata()`:
      ! Can't tell the format of 'data.bin' from its extension.
      i Known extensions: "sas7bdat", "xpt", "xpt5", "xpt8", "dta", "sav", "zsav", and "por".
      i Set `format`, or use `read_dta_metadata()`, `read_sas_metadata()`, `read_xpt_metadata()`, `read_sav_metadata()`, or `read_por_metadata()`.
    Code
      read_sav_metadata("empty.dta")
    Condition <ferry_error_truncated>
      Error in `read_sav_metadata()`:
      ! 'empty.dta' ends too early.
      i It may be damaged, or not have been copied or downloaded completely.
    Code
      read_stata_metadata("missing.dta")
    Condition <rlang_error>
      Error in `read_stata_metadata()`:
      ! File 'missing.dta' doesn't exist.

# read_spss() and read_spss_metadata() need an SPSS extension

    Code
      read_spss("data.dta")
    Condition
      Error in `read_spss()`:
      ! Can't tell whether 'data.dta' is an SPSS data or portable file from its extension.
      i SPSS extensions: "sav", "zsav", and "por".
      i Use `read_sav()` or `read_por()` instead.
    Code
      read_spss_metadata("data.dta")
    Condition
      Error in `read_spss_metadata()`:
      ! Can't tell whether 'data.dta' is an SPSS data or portable file from its extension.
      i SPSS extensions: "sav", "zsav", and "por".
      i Use `read_sav_metadata()` or `read_por_metadata()` instead.
    Code
      read_spss("missing.sav")
    Condition
      Error in `read_spss()`:
      ! File 'missing.sav' doesn't exist.
    Code
      read_spss(1)
    Condition
      Error in `read_spss()`:
      ! `path` must be a single file path, not a number.

# catalog_file must exist, be a catalog and go with a SAS file

    Code
      read_readstat(data, catalog_file = "missing.sas7bcat")
    Condition <rlang_error>
      Error in `read_readstat()`:
      ! File 'missing.sas7bcat' doesn't exist.
    Code
      read_readstat(not_catalog, catalog_file = data)
    Condition <rlang_error>
      Error in `read_readstat()`:
      ! `catalog_file` only applies to SAS data files ('.sas7bdat'), not format "stata".
    Code
      read_readstat(data, catalog_file = not_catalog)
    Condition <ferry_error_wrong_format>
      Error in `read_readstat()`:
      ! 'stata/sample.dta' isn't a SAS format catalog.
      i It may have the wrong extension, or be damaged.
    Code
      read_readstat_metadata(data, catalog_file = not_catalog)
    Condition <ferry_error_wrong_format>
      Error in `read_readstat_metadata()`:
      ! 'stata/sample.dta' isn't a SAS format catalog.
      i It may have the wrong extension, or be damaged.

# user_na goes with an SPSS file

    Code
      read_dta("data.dta", user_na = TRUE)
    Condition
      Error in `read_dta()`:
      ! `user_na` only applies to SPSS files, not format "stata".
      i To tell the special missing values of Stata and SAS files apart, use `missing_codes`.
    Code
      read_sas("data.sas7bdat", user_na = TRUE)
    Condition
      Error in `read_sas()`:
      ! `user_na` only applies to SPSS files, not format "sas".
      i To tell the special missing values of Stata and SAS files apart, use `missing_codes`.
    Code
      read_xpt("data.xpt", user_na = TRUE)
    Condition
      Error in `read_xpt()`:
      ! `user_na` only applies to SPSS files, not format "xpt".

# encoding must be a known encoding and go with a Stata file

    Code
      read_readstat("stata/sample.dta", encoding = 1)
    Condition
      Error in `read_readstat()`:
      ! `encoding` must be a single string or `NULL`, not a number.
    Code
      read_readstat("stata/sample.dta", encoding = "klingon")
    Condition
      Error in `read_readstat()`:
      ! `encoding` must name a text encoding, not "klingon".
      i Use a label such as "latin1", "GBK", "Shift_JIS" or "UTF-8".
    Code
      read_readstat("stata/sample.dta", encoding = "UTF-16LE")
    Condition
      Error in `read_readstat()`:
      ! `encoding` must name a text encoding, not "UTF-16LE".
      i Use a label such as "latin1", "GBK", "Shift_JIS" or "UTF-8".
    Code
      read_readstat("spss/sample.sav", encoding = "latin1")
    Condition
      Error in `read_readstat()`:
      ! `encoding` only applies to Stata files, not format "spss".
      i SAS and SPSS files record their encoding.
    Code
      read_readstat_metadata("spss/sample.sav", encoding = "latin1")
    Condition
      Error in `read_readstat_metadata()`:
      ! `encoding` only applies to Stata files, not format "spss".
      i SAS and SPSS files record their encoding.

# missing_codes must be TRUE, FALSE or selected column names

    Code
      read_readstat("data.dta", missing_codes = NA)
    Condition
      Error in `read_readstat()`:
      ! `missing_codes` must be `TRUE`, `FALSE` or a character vector of column names, not `NA`.
    Code
      read_readstat("data.dta", missing_codes = 1)
    Condition
      Error in `read_readstat()`:
      ! `missing_codes` must be `TRUE`, `FALSE` or a character vector of column names, not a number.
    Code
      read_readstat("data.dta", missing_codes = character())
    Condition
      Error in `read_readstat()`:
      ! `missing_codes` must be `TRUE`, `FALSE` or a character vector of column names, not an empty character vector.
    Code
      read_readstat("data.dta", missing_codes = c("a", NA))
    Condition
      Error in `read_readstat()`:
      ! `missing_codes` can't contain missing values.
    Code
      read_readstat("data.dta", missing_codes = c("a", "a"))
    Condition
      Error in `read_readstat()`:
      ! `missing_codes` can't name a column more than once.

# missing_codes must name columns in col_select

    Code
      read_dta("data.dta", col_select = "a", missing_codes = c("b", "c"))
    Condition
      Error in `read_dta()`:
      ! `missing_codes` names columns not in `col_select`: "b" and "c".

# missing_codes doesn't go with transport and portable files or user_na

    Code
      read_xpt("data.xpt", missing_codes = TRUE)
    Condition
      Error in `read_xpt()`:
      ! `missing_codes` isn't available for SAS transport and SPSS portable files.
    Code
      read_por("data.por", missing_codes = TRUE)
    Condition
      Error in `read_por()`:
      ! `missing_codes` isn't available for SAS transport and SPSS portable files.
    Code
      read_sav("data.sav", missing_codes = TRUE, user_na = TRUE)
    Condition
      Error in `read_sav()`:
      ! `missing_codes` can't be used with `user_na = TRUE`.
      i With `user_na = TRUE`, user-defined missing values are values, not `NA`.

# unknown columns in missing_codes are an error naming them

    Code
      read_readstat("stata/missing_test.dta", missing_codes = "no_such_column")
    Condition <ferry_error_unknown_column>
      Error in `read_readstat()`:
      ! `missing_codes` names a column that isn't in 'stata/missing_test.dta': "no_such_column".
      i The file has 9 columns: "var1", "var2", "var3", ..., "var8", and "var9".

# missing_codes naming a column that can't have missing values is an R error

    Code
      read_readstat("stata/sample.dta", missing_codes = "col_21")
    Condition <ferry_error_no_missing_codes>
      Error in `read_readstat()`:
      ! `missing_codes` names a column that can't have codes of missing values: "col_21".
      i Only numeric columns can.

# missing_codes naming an SPSS column without user-defined missing values is an error

    Code
      read_sav("data.sav", missing_codes = "x")
    Condition <ferry_error_no_missing_codes>
      Error in `read_sav()`:
      ! `missing_codes` names a column that can't have codes of missing values: "x".
      i Only columns with user-defined missing values can.

# a column of the file isn't taken for the codes that missing_codes asks for

    Code
      read_readstat("data.dta", missing_codes = "x")
    Condition <ferry_error_no_missing_codes>
      Error in `read_readstat()`:
      ! `missing_codes` names a column that can't have codes of missing values: "x".
      i Only numeric columns can.

# missing_codes is an R error when the file has a column named like a codes column

    Code
      read_readstat("data.dta", missing_codes = TRUE)
    Condition <ferry_error_missing_codes_name>
      Error in `read_readstat()`:
      ! `missing_codes` can't add a column "x_missing" for "x": 'data.dta' already has one of that name.
      i Name the columns to add codes for, without "x".

# a file of another format is an error saying so, in every format

    Code
      read_readstat(file)
    Condition <ferry_error_wrong_format>
      Error in `read_readstat()`:
      ! 'text.dta' isn't a Stata data file.
      i It may have the wrong extension, or be damaged.

---

    Code
      read_readstat(file)
    Condition <ferry_error_wrong_format>
      Error in `read_readstat()`:
      ! 'text.sas7bdat' isn't a SAS data file.
      i It may have the wrong extension, or be damaged.

---

    Code
      read_readstat(file)
    Condition <ferry_error_wrong_format>
      Error in `read_readstat()`:
      ! 'text.xpt' isn't a SAS transport file.
      i It may have the wrong extension, or be damaged.

---

    Code
      read_readstat(file)
    Condition <ferry_error_wrong_format>
      Error in `read_readstat()`:
      ! 'text.sav' isn't an SPSS data file.
      i It may have the wrong extension, or be damaged.

---

    Code
      read_readstat(file)
    Condition <ferry_error_wrong_format>
      Error in `read_readstat()`:
      ! 'text.por' isn't an SPSS portable file.
      i It may have the wrong extension, or be damaged.

# a Stata file of a version newer than those known is an error naming it

    Code
      read_dta("new.dta")
    Condition <ferry_error_unsupported_version>
      Error in `read_dta()`:
      ! 'new.dta' is in version 121 of Stata's file format, which ferry can't read.
      i In Stata, `saveold` saves data in an older version.

# a file the user may not read is an error with what the system says

    Code
      read_dta("secret.dta")
    Condition <ferry_error_system>
      Error in `read_dta()`:
      ! The operating system can't read 'secret.dta'.
      x Permission denied

# data that R can't hold is an error saying so

    Code
      fail_with("too_many_rows", c(rows = "3000000000"))
    Condition <ferry_error_too_many_rows>
      Error in `read_dta()`:
      ! 'data.dta' has 3,000,000,000 rows, more than a data frame can have.
      i Use `skip` and `n_max` to read some of them.
    Code
      fail_with("text_too_long")
    Condition <ferry_error_text_too_long>
      Error in `read_dta()`:
      ! 'data.dta' has a text of 2 GB or more, which R can't hold.
      i Use `col_select` to read other columns.

# a bug is an error asking to report it

    Code
      fail_with("bug")
    Condition <ferry_error_bug>
      Error in `read_dta()`:
      ! Can't read 'data.dta' because of a bug in ferry.
      i Please report it at <https://github.com/Yousa-Mirage/ferry/issues>, with `rlang::last_error()$detail`.

# an error of R while reading is kept

    Code
      run_read(stop("cannot allocate vector of size 8.0 Gb", call. = FALSE),
      ReadWarnings$new(), read)
    Condition <ferry_error>
      Error in `read_dta()`:
      ! Can't read 'data.dta'.
      Caused by error:
      ! cannot allocate vector of size 8.0 Gb

