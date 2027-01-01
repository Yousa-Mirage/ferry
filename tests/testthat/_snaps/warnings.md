# the corrupt row length warning names the row

    Code
      df <- read_sas(path)
    Condition <ferry_warning_corrupt_row_length>
      Warning in `read_sas()`:
      1 compressed row of 'corrupt.sas7bdat' records a length longer than a row.
      i It was read up to the end of the row, but its values may be wrong.
      i In row 2 of the file.

# the corrupt row length warning lists only the first five rows

    Code
      df <- read_sas(path)
    Condition <ferry_warning_corrupt_row_length>
      Warning in `read_sas()`:
      10 compressed rows of 'corrupt.sas7bdat' record a length longer than a row.
      i They were read up to the end of the row, but their values may be wrong.
      i In rows 1, 2, 3, 4, 5, and 5 more of the file.

# rows worked around before a read fails are warned about before the error

    Code
      read_sas(path)
    Condition <ferry_warning_corrupt_row_length>
      Warning in `read_sas()`:
      1 compressed row of 'corrupt.sas7bdat' records a length longer than a row.
      i It was read up to the end of the row, but its values may be wrong.
      i In row 2 of the file.
    Condition <ferry_error_damaged>
      Error in `read_sas()`:
      ! 'corrupt.sas7bdat' is damaged, or isn't a valid SAS data file.
      i If other software can read it, please report this at <https://github.com/Yousa-Mirage/ferry/issues>, with `rlang::last_error()$detail`.

# the corrupt row length warning names rows of the file with any threads

    Code
      df <- read_sas(path, threads = 1)
    Condition <ferry_warning_corrupt_row_length>
      Warning in `read_sas()`:
      3 compressed rows of 'pages.sas7bdat' record a length longer than a row.
      i They were read up to the end of the row, but their values may be wrong.
      i In rows 3, 5000, and 8800 of the file.

---

    Code
      df <- read_sas(path, threads = 4)
    Condition <ferry_warning_corrupt_row_length>
      Warning in `read_sas()`:
      3 compressed rows of 'pages.sas7bdat' record a length longer than a row.
      i They were read up to the end of the row, but their values may be wrong.
      i In rows 3, 5000, and 8800 of the file.

# rows that aren't read aren't warned about with any threads

    Code
      df <- read_sas(path, skip = 2000, n_max = 3000, threads = 1)
    Condition <ferry_warning_corrupt_row_length>
      Warning in `read_sas()`:
      2 compressed rows of 'pages.sas7bdat' record a length longer than a row.
      i They were read up to the end of the row, but their values may be wrong.
      i In rows 4900 and 5000 of the file.

---

    Code
      df <- read_sas(path, skip = 2000, n_max = 3000, threads = 4)
    Condition <ferry_warning_corrupt_row_length>
      Warning in `read_sas()`:
      2 compressed rows of 'pages.sas7bdat' record a length longer than a row.
      i They were read up to the end of the row, but their values may be wrong.
      i In rows 4900 and 5000 of the file.

# rows after one a read fails at aren't warned about with any threads

    Code
      read_sas(path, threads = 1)
    Condition <ferry_warning_corrupt_row_length>
      Warning in `read_sas()`:
      1 compressed row of 'pages.sas7bdat' records a length longer than a row.
      i It was read up to the end of the row, but its values may be wrong.
      i In row 3 of the file.
    Condition <ferry_error_damaged>
      Error in `read_sas()`:
      ! 'pages.sas7bdat' is damaged, or isn't a valid SAS data file.
      i If other software can read it, please report this at <https://github.com/Yousa-Mirage/ferry/issues>, with `rlang::last_error()$detail`.

---

    Code
      read_sas(path, threads = 4)
    Condition <ferry_warning_corrupt_row_length>
      Warning in `read_sas()`:
      1 compressed row of 'pages.sas7bdat' records a length longer than a row.
      i It was read up to the end of the row, but its values may be wrong.
      i In row 3 of the file.
    Condition <ferry_error_damaged>
      Error in `read_sas()`:
      ! 'pages.sas7bdat' is damaged, or isn't a valid SAS data file.
      i If other software can read it, please report this at <https://github.com/Yousa-Mirage/ferry/issues>, with `rlang::last_error()$detail`.

# only text that is read is counted as invalid with any threads

    Code
      df <- read_sas("text.sas7bdat", skip = 2000, n_max = 3000, threads = threads)
    Condition <ferry_warning_invalid_text>
      Warning in `read_sas()`:
      2 text values of 'text.sas7bdat' have bytes that aren't valid UTF-8.
      i Each invalid sequence was read as the replacement character U+FFFD.
      i In column `text` (2 values).
      i If the file isn't in UTF-8, set `encoding` to the encoding it's in.

---

    Code
      df <- read_sas("text.sas7bdat", skip = 2000, n_max = 3000, threads = threads)
    Condition <ferry_warning_invalid_text>
      Warning in `read_sas()`:
      2 text values of 'text.sas7bdat' have bytes that aren't valid UTF-8.
      i Each invalid sequence was read as the replacement character U+FFFD.
      i In column `text` (2 values).
      i If the file isn't in UTF-8, set `encoding` to the encoding it's in.

# the column text warning names the columns

    Code
      df <- read_sas("names.sas7bdat")
    Condition <ferry_warning_column_text_out_of_range>
      Warning in `read_sas()`:
      2 column names, formats or labels of 'names.sas7bdat' point past the file's column text.
      i They were read from the last block of column text, so they may be wrong.
      i In columns 1 and 3.

# the column text warning names only the first of many columns

    Code
      df <- read_sas("names.sas7bdat")
    Condition <ferry_warning_column_text_out_of_range>
      Warning in `read_sas()`:
      7 column names, formats or labels of 'names.sas7bdat' point past the file's column text.
      i They were read from the last block of column text, so they may be wrong.
      i First in columns 1, 2, 3, 4, and 5.

# the catalog warning names the catalog

    Code
      df <- read_sas(path, catalog_file = "formats.sas7bcat")
    Condition <ferry_warning_unreadable_catalog_blocks>
      Warning in `read_sas()`:
      1 block of the SAS catalog 'formats.sas7bcat' couldn't be read in full.
      i Value labels in it may be missing, so some values may have no label.

# the metadata of a SAS file has the warnings of its catalog and column text

    Code
      meta <- read_sas_metadata("names.sas7bdat", catalog_file = "formats.sas7bcat")
    Condition <ferry_warning_column_text_out_of_range>
      Warning in `read_sas_metadata()`:
      1 column name, format or label of 'names.sas7bdat' points past the file's column text.
      i It was read from the last block of column text, so it may be wrong.
      i In column 1.
    Condition <ferry_warning_unreadable_catalog_blocks>
      Warning in `read_sas_metadata()`:
      1 block of the SAS catalog 'formats.sas7bcat' couldn't be read in full.
      i Value labels in it may be missing, so some values may have no label.

# the warnings of a SAS file whose metadata can't be read come before the error

    Code
      read_sas_metadata("arabic.sas7bdat", catalog_file = "formats.sas7bcat")
    Condition <ferry_warning_unsupported_encoding>
      Warning in `read_sas_metadata()`:
      'arabic.sas7bdat' is in the SAS encoding MACARABIC (code 70), which can't be decoded exactly.
      i Its text was decoded as macintosh instead, so text other than ASCII may be wrong.
    Condition <ferry_error_wrong_format>
      Error in `read_sas_metadata()`:
      ! 'formats.sas7bcat' isn't a SAS format catalog.
      i It may have the wrong extension, or be damaged.

# a SAS encoding decoded as another is warned about

    Code
      df <- read_sas("arabic.sas7bdat")
    Condition <ferry_warning_unsupported_encoding>
      Warning in `read_sas()`:
      'arabic.sas7bdat' is in the SAS encoding MACARABIC (code 70), which can't be decoded exactly.
      i Its text was decoded as macintosh instead, so text other than ASCII may be wrong.

# the encoding of a SAS catalog that is decoded as another is warned about

    Code
      df <- read_sas("data.sas7bdat", catalog_file = "arabic.sas7bcat")
    Condition <ferry_warning_unsupported_encoding>
      Warning in `read_sas()`:
      'arabic.sas7bcat' is in the SAS encoding MACARABIC (code 70), which can't be decoded exactly.
      i Its text was decoded as macintosh instead, so text other than ASCII may be wrong.

---

    Code
      df <- read_sas("data.sas7bdat", catalog_file = "arabic.sas7bcat")
    Condition <ferry_warning_unsupported_encoding>
      Warning in `read_sas()`:
      'data.sas7bdat' records an unknown SAS encoding (code 99).
      i Its text was decoded as windows-1252 instead, so text other than ASCII may be wrong.
      Warning in `read_sas()`:
      'arabic.sas7bcat' is in the SAS encoding MACARABIC (code 70), which can't be decoded exactly.
      i Its text was decoded as macintosh instead, so text other than ASCII may be wrong.

# an unknown SAS encoding is warned about

    Code
      df <- read_sas("unknown.sas7bdat")
    Condition <ferry_warning_unsupported_encoding>
      Warning in `read_sas()`:
      'unknown.sas7bdat' records an unknown SAS encoding (code 99).
      i Its text was decoded as windows-1252 instead, so text other than ASCII may be wrong.

# an SPSS encoding that can't be decoded is warned about

    Code
      df <- read_sav("thai.sav")
    Condition <ferry_warning_unsupported_encoding>
      Warning in `read_sav()`:
      'thai.sav' is in the encoding MACTHAI, which ferry can't decode.
      i Its text was decoded as UTF-8 instead, so text other than ASCII may be wrong.

---

    Code
      df <- read_sav("johab.sav")
    Condition <ferry_warning_unsupported_encoding>
      Warning in `read_sav()`:
      'johab.sav' is in the code page 1361, which ferry can't decode.
      i Its text was decoded as windows-1252 instead, so text other than ASCII may be wrong.

---

    Code
      meta <- read_sav_metadata("johab.sav")
    Condition <ferry_warning_unsupported_encoding>
      Warning in `read_sav_metadata()`:
      'johab.sav' is in the code page 1361, which ferry can't decode.
      i Its text was decoded as windows-1252 instead, so text other than ASCII may be wrong.

# the invalid text warning counts the values and suggests encoding

    Code
      df <- read_dta("stata/stata1_encoding_118.dta")
    Condition <ferry_warning_invalid_text>
      Warning in `read_dta()`:
      151 text values of 'stata/stata1_encoding_118.dta' have bytes that aren't valid UTF-8.
      i Each invalid sequence was read as the replacement character U+FFFD.
      i In column `kreis1849` (151 values).
      i If the file isn't in UTF-8, set `encoding` to the encoding it's in.

# the invalid text warning lists only the first five columns

    Code
      df <- read_sav("latin1.sav")
    Condition <ferry_warning_invalid_text>
      Warning in `read_sav()`:
      14 text values of 'latin1.sav' have bytes that aren't valid UTF-8.
      i Each invalid sequence was read as the replacement character U+FFFD.
      i In columns `v1` (2 values), `v2` (2 values), `v3` (2 values), `v4` (2 values), `v5` (2 values), and 2 more.
      i If the file isn't in UTF-8, set `encoding` to the encoding it's in.

# the cut-off text warning counts the values of each column

    Code
      df <- read_xpt("cafe.xpt")
    Condition <ferry_warning_cut_off_text>
      Warning in `read_xpt()`:
      3 text values of 'cafe.xpt' end in an incomplete character, which was dropped.
      i In columns `a` (1 value) and `b` (2 values).
      i If the file isn't in UTF-8, set `encoding` to the encoding it's in.

# the warning about NULs names the columns

    Code
      df <- read_xpt("nuls.xpt")
    Condition <ferry_warning_text_after_nul>
      Warning in `read_xpt()`:
      3 text values of 'nuls.xpt' have a NUL byte, which text in R can't hold.
      i They were read up to that byte, as haven does.
      i In columns `a` (2 values) and `c` (1 value).

# the warning about missing strLs names the columns

    Code
      df <- read_dta("long.dta")
    Condition <ferry_warning_missing_long_text>
      Warning in `read_dta()`:
      1 long string (strL) of 'long.dta' isn't in the file, which may be damaged.
      i It is `NA`.
      i In column `x` (1 value).

# the warning about dates with a fraction says how to keep it

    Code
      df <- read_sas("visits.sas7bdat")
    Condition <ferry_warning_date_fraction>
      Warning in `read_sas()`:
      3 dates of 'visits.sas7bdat' have a fraction, such as half a day, which was dropped.
      i Use `convert_dates = FALSE` to read dates and times as the numbers in the file.
      i In columns `start` (1 value) and `end` (2 values).

---

    Code
      df <- read_sas("visits.sas7bdat", col_select = "start")
    Condition <ferry_warning_date_fraction>
      Warning in `read_sas()`:
      1 date of 'visits.sas7bdat' has a fraction, such as half a day, which was dropped.
      i Use `convert_dates = FALSE` to read dates and times as the numbers in the file.
      i In column `start` (1 value).

