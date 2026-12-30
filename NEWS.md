# ferry 0.1.0

First version, split off from
[`polarsreadstat`](https://github.com/Yousa-Mirage/PolarsReadStat) 0.2.2.

- `read_readstat()` reads SAS (`.sas7bdat`, `.xpt`), Stata (`.dta`) and SPSS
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

- `read_readstat_metadata()` reads the metadata of a file without its data.
