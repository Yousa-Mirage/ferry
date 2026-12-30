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
    Code
      read_readstat("data.dta", col_select = 1:2)
    Condition
      Error in `read_readstat()`:
      ! `col_select` must be a character vector of column names or `NULL`, not an integer vector.
    Code
      read_readstat("data.dta", col_select = character())
    Condition
      Error in `read_readstat()`:
      ! `col_select` must name at least one column.
      i Use `NULL` to read all columns.
    Code
      read_readstat("data.dta", col_select = c("a", NA))
    Condition
      Error in `read_readstat()`:
      ! `col_select` can't contain missing values.
    Code
      read_readstat("data.dta", col_select = c("a", "b", "a"))
    Condition
      Error in `read_readstat()`:
      ! `col_select` can't name a column more than once.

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

# reader failures name the file and keep the cause

    Code
      read_sav("empty.dta")
    Condition
      Error in `read_sav()`:
      ! Can't read 'empty.dta'.
      Caused by error:
      ! the file ends too early; it may be truncated or damaged

# unknown columns in col_select are an error naming them

    Code
      read_sav("iris.sav", col_select = c("Species", "no_such_column"))
    Condition
      Error in `read_sav()`:
      ! `col_select` names a column that isn't in 'iris.sav': "no_such_column".
      i The file has 5 columns: "Sepal.Length", "Sepal.Width", "Petal.Length", "Petal.Width", and "Species".
    Code
      read_sav("iris.sav", col_select = c("nope", "{neither}"))
    Condition
      Error in `read_sav()`:
      ! `col_select` names columns that aren't in 'iris.sav': "nope" and "{neither}".
      i The file has 5 columns: "Sepal.Length", "Sepal.Width", "Petal.Length", "Petal.Width", and "Species".
    Code
      read_sav("one.sav", col_select = "nope")
    Condition
      Error in `read_sav()`:
      ! `col_select` names a column that isn't in 'one.sav': "nope".
      i The file has 1 column: "x".

# unknown columns with a name like that of another one suggest it

    Code
      read_sav("iris.sav", col_select = "species")
    Condition
      Error in `read_sav()`:
      ! `col_select` names a column that isn't in 'iris.sav': "species".
      i Did you mean "Species"?
    Code
      read_sav("iris.sav", col_select = c("Sepal.Lenght", "Petal.width"))
    Condition
      Error in `read_sav()`:
      ! `col_select` names columns that aren't in 'iris.sav': "Sepal.Lenght" and "Petal.width".
      i Did you mean "Sepal.Length" and "Petal.Width"?

# arguments given in the order of haven's are an error suggesting their names

    Code
      read_sas("data.sas7bdat", "formats.sas7bcat")
    Condition
      Error in `read_sas()`:
      ! `col_select` names a column that isn't in 'data.sas7bdat': "formats.sas7bcat".
      i Did you mean `catalog_file = "formats.sas7bcat"`?
    Code
      read_dta("data.dta", "latin1")
    Condition
      Error in `read_dta()`:
      ! `col_select` names a column that isn't in 'data.dta': "latin1".
      i Did you mean `encoding = "latin1"`?

# a column name the file has twice is an R error

    Code
      read_dta("repeated.dta")
    Condition
      Error in `read_dta()`:
      ! Can't read 'repeated.dta'.
      Caused by error:
      ! the file has more than one column named "var1"
    Code
      read_dta("repeated.dta", col_select = c("other", "var1"))
    Condition
      Error in `read_dta()`:
      ! Can't read 'repeated.dta'.
      Caused by error:
      ! the file has more than one column named "var1"

# a corrupt file is an R error, not a crash

    Code
      read_readstat("sas/data/invalid_magic_number.err", format = "sas")
    Condition
      Error in `read_readstat()`:
      ! Can't read 'sas/data/invalid_magic_number.err'.
      Caused by error:
      ! Invalid magic number in file header

# an SPSS file cut off inside a row is an error, like haven

    Code
      read_sav("cut.sav")
    Condition
      Error in `read_sav()`:
      ! Can't read 'cut.sav'.
      Caused by error:
      ! the file ends too early; it may be truncated or damaged

# metadata reader failures name the file and keep the cause

    Code
      read_readstat_metadata("missing.dta")
    Condition
      Error in `read_readstat_metadata()`:
      ! File 'missing.dta' doesn't exist.
    Code
      read_readstat_metadata("empty.dta", format = "stat")
    Condition
      Error in `read_readstat_metadata()`:
      ! `format` must be one of "sas", "xpt", "stata", "spss", or "por", not "stat".
      i Did you mean "stata"?
    Code
      read_readstat_metadata("empty.dta")
    Condition
      Error in `read_readstat_metadata()`:
      ! Can't read 'empty.dta'.
      Caused by error:
      ! the file ends too early; it may be truncated or damaged

# metadata errors name the metadata reader called and suggest the others

    Code
      read_readstat_metadata("data.bin")
    Condition
      Error in `read_readstat_metadata()`:
      ! Can't tell the format of 'data.bin' from its extension.
      i Known extensions: "sas7bdat", "xpt", "xpt5", "xpt8", "dta", "sav", "zsav", and "por".
      i Set `format`, or use `read_dta_metadata()`, `read_sas_metadata()`, `read_xpt_metadata()`, `read_sav_metadata()`, or `read_por_metadata()`.
    Code
      read_sav_metadata("empty.dta")
    Condition
      Error in `read_sav_metadata()`:
      ! Can't read 'empty.dta'.
      Caused by error:
      ! the file ends too early; it may be truncated or damaged
    Code
      read_stata_metadata("missing.dta")
    Condition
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
    Condition
      Error in `read_readstat()`:
      ! File 'missing.sas7bcat' doesn't exist.
    Code
      read_readstat(not_catalog, catalog_file = data)
    Condition
      Error in `read_readstat()`:
      ! `catalog_file` only applies to SAS data files ('.sas7bdat'), not format "stata".
    Code
      read_readstat(data, catalog_file = not_catalog)
    Condition
      Error in `read_readstat()`:
      ! Can't read 'sas/haven/hadley.sas7bdat'.
      Caused by error:
      ! can't read the SAS format catalog: Invalid magic number in file header
    Code
      read_readstat_metadata(data, catalog_file = not_catalog)
    Condition
      Error in `read_readstat_metadata()`:
      ! Can't read 'sas/haven/hadley.sas7bdat'.
      Caused by error:
      ! can't read the SAS format catalog: Invalid magic number in file header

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
    Code
      read_readstat("data.dta", col_select = "a", missing_codes = c("b", "c"))
    Condition
      Error in `read_readstat()`:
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
    Condition
      Error in `read_readstat()`:
      ! `missing_codes` names a column that isn't in 'stata/missing_test.dta': "no_such_column".
      i The file has 9 columns: "var1", "var2", "var3", ..., "var8", and "var9".

# missing_codes naming a column that can't have missing values is an R error

    Code
      read_readstat("stata/sample.dta", missing_codes = "col_21")
    Condition
      Error in `read_readstat()`:
      ! Can't read 'stata/sample.dta'.
      Caused by error:
      ! `missing_codes` names column "col_21", which can't have special or user-defined missing values: only numeric Stata and SAS columns and SPSS columns with user-defined missing values can

# a column of the file isn't taken for the codes that missing_codes asks for

    Code
      read_readstat("data.dta", missing_codes = "x")
    Condition
      Error in `read_readstat()`:
      ! Can't read 'data.dta'.
      Caused by error:
      ! `missing_codes` names column "x", which can't have special or user-defined missing values: only numeric Stata and SAS columns and SPSS columns with user-defined missing values can

# missing_codes is an R error when the file has a column named like a codes column

    Code
      read_readstat("data.dta", missing_codes = TRUE)
    Condition
      Error in `read_readstat()`:
      ! Can't read 'data.dta'.
      Caused by error:
      ! can't add column 'x_missing' for the missing values of 'x': the file already has a column of that name

