# ferry 0.1.1

- Columns of numbers and dates keep their type if only missing values have
  labels, such as an income of which only `-99`, "refused", has one and is
  defined as missing. They became character columns, although no label showed,
  as these values are read as `NA`. This changes the type of such columns by
  default, in `read_data_arrow()` as well. With `user_na = TRUE`, columns whose
  labels are of user-defined missing values of SPSS still become text.

- `read_data_arrow()` needs much less memory for files with many thousands of
  columns, and is faster: 13 GB instead of 22 GB for one of 45,234 rows and
  19,880 columns. Their data come in a few large batches instead of hundreds of
  small ones.

- When `read_data_arrow()` can't tell the format of a file from its extension,
  the error now says which values `format` can have. It suggested `read_dta()`
  and other functions that read into tibbles, not into Arrow data.

- The README points to
  [`polarsreadstat`](https://polarsreadstat.yousa-mirage.com/), which reads
  files into Polars DataFrames.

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
