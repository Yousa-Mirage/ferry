# ferry (development version)

- `dates = FALSE` reads dates, datetimes and times as the numbers the file
  stores, instead of as `Date`, `POSIXct` and `hms`. This keeps what these
  types lose, such as the fraction of a day of a SAS date.

# ferry 0.1.2

- Control characters in SAS and SPSS files in ISO-8859-1, ISO-8859-9 or
  ISO-8859-11 are read as in haven.

# ferry 0.1.1

- Numeric and date columns in which only missing values have labels keep their
  type instead of becoming text.

- `read_data_arrow()` uses less memory and is faster for files with many
  thousands of columns.

- `read_data_arrow()` gives a clearer error when it can't tell a file's format.

- Add a logo.

# ferry 0.1.0

First version, split off from
[`polarsreadstat`](https://github.com/Yousa-Mirage/PolarsReadStat) 0.2.2.

- `read_data()` reads SAS (`.sas7bdat`, `.xpt`), Stata (`.dta`) and SPSS
  (`.sav`, `.zsav`, `.por`) files into tibbles, or only some of their columns
  and rows. `read_dta()` (or `read_stata()`), `read_sas()`, `read_xpt()`,
  `read_sav()` and `read_por()` read one format, and `read_spss()` reads all
  those of SPSS.

- `col_select` selects columns as `dplyr::select()` does: by name, range, helpers
  such as `starts_with()`, or type (`where(is.numeric)`).

- Columns have the labels of their variables as the `"label"` attribute. Value
  labels become text, or are left out with `value_labels = FALSE`.

- `missing_codes` adds columns that tell which special or user-defined missing
  value each `NA` was.

- `read_metadata()` reads the metadata of a file without its data.

- `read_data_arrow()` reads a file into an Arrow stream instead of a tibble, for
  packages that use Arrow data, such as polars.
