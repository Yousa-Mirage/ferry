

<!-- README.md is generated from README.qmd. Please edit that file -->

# ferry

<div align="center">

<!-- badges: start -->

[![GitHub
Stars](https://img.shields.io/github/stars/Yousa-Mirage/ferry?style=social)](https://github.com/Yousa-Mirage/ferry)
[![R-CMD-check](https://github.com/Yousa-Mirage/ferry/actions/workflows/R-CMD-check.yaml/badge.svg)](https://github.com/Yousa-Mirage/ferry/actions/workflows/R-CMD-check.yaml)
[![R-universe
version](https://yousa-mirage.r-universe.dev/ferry/badges/version)](https://yousa-mirage.r-universe.dev/ferry)
[![Codecov](https://codecov.io/gh/Yousa-Mirage/ferry/graph/badge.svg)](https://app.codecov.io/gh/Yousa-Mirage/ferry)
[![License:
MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](https://opensource.org/licenses/MIT)

<!-- badges: end -->

</div>

`ferry` (“渡船” in Chinese) reads SAS, Stata and SPSS data files into
tibbles, many times faster than [`haven`](https://haven.tidyverse.org)
(“避风港” in Chinese). The files are parsed in Rust, on several threads.

For a data-reading tool, accuracy is of the utmost importance. The
accuracy of `ferry` is ensured by extensive testing against `haven` on
over 1,200 real data files, written by many programs and versions.
Damaged files can be processed stabily, ensured by long-time fuzz tests.

``` r
library(ferry)

path <- system.file("examples", "iris.sav", package = "haven")
read_data(path)
#> # A tibble: 150 × 5
#>    Sepal.Length Sepal.Width Petal.Length Petal.Width Species
#>           <dbl>       <dbl>        <dbl>       <dbl> <chr>  
#>  1          5.1         3.5          1.4         0.2 setosa 
#>  2          4.9         3            1.4         0.2 setosa 
#>  3          4.7         3.2          1.3         0.2 setosa 
#>  4          4.6         3.1          1.5         0.2 setosa 
#>  5          5           3.6          1.4         0.2 setosa 
#>  6          5.4         3.9          1.7         0.4 setosa 
#>  7          4.6         3.4          1.4         0.3 setosa 
#>  8          5           3.4          1.5         0.2 setosa 
#>  9          4.4         2.9          1.4         0.2 setosa 
#> 10          4.9         3.1          1.5         0.1 setosa 
#> # ℹ 140 more rows
```

## Features

- **Accurate**: `ferry` reads the same values as `haven`, apart from a
  few [deliberate type differences](#differences-from-haven).
- **Various formats**: SAS (`.sas7bdat`, transport `.xpt` v5/v8), Stata
  (`.dta` formats 102 to 119) and SPSS (`.sav`, compressed `.zsav`,
  portable `.por`).
- **Reading part of a file**: a subset of columns (`col_select`, with
  the [selection
  helpers](https://tidyselect.r-lib.org/reference/language.html) of
  `dplyr::select()`) or a range of rows (`skip`, `n_max`).
- **Proper types**: dates, datetimes and times become `Date`, `POSIXct`
  (UTC) and `hms`, including Stata’s weekly to yearly periods, and SPSS
  durations become `difftime`; Stata `byte`/`int`/`long` are integers.
- **Variable labels** are kept as the `label` attribute of the columns,
  which Positron’s and RStudio’s data viewer can preview.
- **Value labels** become text (`value_labels = TRUE`) or keep their
  codes. SAS value labels can be read from a format catalog
  (`catalog_file`).
- **Missing values**: system and extended missing values (`.a`–`.z`) are
  `NA`; SPSS user-defined missing values can be `NA` or kept
  (`user_na`). A column of codes tells which missing value each `NA` was
  (`missing_codes`).
- **Text encodings**: SAS and SPSS files declare theirs; old Stata files
  (before Stata 14) can be read in any code page (`encoding`).
- **Metadata** without reading the data: variable labels, display
  formats, value labels, user-defined missing values, SPSS measures
  (`read_metadata()`).

## Installation

### Install from R-universe or R-multiverse

Install `ferry` from [R-universe](https://yousa-mirage.r-universe.dev)
or [R-multiverse](https://community.r-multiverse.org), which have
binaries for Windows, macOS, and Ubuntu 24.04:

``` r
install.packages(
  "ferry",
  repos = c(
    "https://yousa-mirage.r-universe.dev",
    "https://community.r-multiverse.org"
  )
)
```

### Install from source

Install the development version from GitHub with
[pak](https://pak.r-lib.org/):

``` r
pak::pak("Yousa-Mirage/ferry")
```

This, and installing on other Linux platforms, will compile the Rust
code, so it needs the [Rust toolchain](https://rustup.rs) (1.88 or
later).

## Usage

`read_data()` picks the reader from the file extension automatically;
`read_dta()`, `read_sas()`, `read_xpt()`, `read_sav()` and `read_por()`
read one format whatever the extension. As in `haven`, `read_stata()` is
`read_dta()`, and `read_spss()` reads `.sav`, `.zsav` and `.por` files
automatically.

``` r
read_spss(path)
#> # A tibble: 150 × 5
#>    Sepal.Length Sepal.Width Petal.Length Petal.Width Species
#>           <dbl>       <dbl>        <dbl>       <dbl> <chr>  
#>  1          5.1         3.5          1.4         0.2 setosa 
#>  2          4.9         3            1.4         0.2 setosa 
#>  3          4.7         3.2          1.3         0.2 setosa 
#>  4          4.6         3.1          1.5         0.2 setosa 
#>  5          5           3.6          1.4         0.2 setosa 
#>  6          5.4         3.9          1.7         0.4 setosa 
#>  7          4.6         3.4          1.4         0.3 setosa 
#>  8          5           3.4          1.5         0.2 setosa 
#>  9          4.4         2.9          1.4         0.2 setosa 
#> 10          4.9         3.1          1.5         0.1 setosa 
#> # ℹ 140 more rows
```

`haven` has functions of the same names. If you load both packages
together, the one loaded last provides them, so write
`ferry::read_dta()` or `haven::read_dta()` to be sure which one you call
when necessary.

Labelled values come back as their labels. Set `value_labels = FALSE` to
keep the codes, and use `col_select`, `skip` and `n_max` to read part of
a file:

``` r
read_sav(
  path,
  col_select = c(Species, starts_with("Petal")),
  value_labels = FALSE,
  skip = 50,
  n_max = 3
)
#> # A tibble: 3 × 3
#>   Species Petal.Length Petal.Width
#>     <dbl>        <dbl>       <dbl>
#> 1       2          4.7         1.4
#> 2       2          4.5         1.5
#> 3       2          4.9         1.5
```

### Read Metadata

`read_metadata()` reads what the file says about its variables without
reading the data. Each reader has a metadata counterpart:
`read_dta_metadata()`, `read_sav_metadata()`, `read_spss_metadata()` and
so on.

``` r
meta <- read_metadata(path)
meta
#> <ferry_metadata> SPSS file
#> Rows: 150
#> Encoding: UTF-8
#> Variables: 5, 1 with value labels, 0 with user-defined missing values
#> 
#>  name         type    format label
#>  Sepal.Length numeric F8.2   <NA> 
#>  Sepal.Width  numeric F8.2   <NA> 
#>  Petal.Length numeric F8.2   <NA> 
#>  Petal.Width  numeric F8.2   <NA> 
#>  Species      numeric F8.0   <NA>
```

`meta$variables` is a data frame with a row per variable, named after
it. Value labels and SPSS user-defined missing values are in named
lists:

``` r
meta$variables["Species", c("format", "measure")]
#>         format measure
#> Species   F8.0 nominal
meta$value_labels$Species
#>     setosa versicolor  virginica 
#>          1          2          3
```

### Format-specific options

For SAS, value labels live in a separate format catalog and you can
specify it with `catalog_file` to read.

``` r
read_sas("data.sas7bdat", catalog_file = "formats.sas7bcat")
```

For SPSS, you can keep user-defined missing values (e.g. 99 = “refused”)
as values with `user_na = TRUE`.

``` r
read_sav("survey.sav", user_na = TRUE)
```

Or read them as `NA` and add a column `<name>_missing` with the code of
each missing value: the value itself in SPSS, `".a"` to `".z"` for
Stata’s special missing values and `".A"` to `".Z"` or `"._"` for SAS’s.

``` r
read_dta("survey.dta", missing_codes = TRUE)
```

For Stata, files from before Stata 14 don’t record their text encoding
and are read as Windows-1252 by default, the same as in `haven`. For
files written elsewhere, e.g. on a Chinese system, you can specify it
with `encoding`.

``` r
read_dta("old_chinese.dta", encoding = "GBK")
```

## Differences from `haven`

`ferry` reads the same values as `haven`. The tests compare the two on
over 1,200 files, written by many programs and versions, including those
of the test suites of
[`haven`](https://github.com/tidyverse/haven/tree/464867bb038fe05016ad9adc93cb432aada30337/tests/testthat),
[`ReadStat`](https://github.com/WizardMac/ReadStat/tree/b076cefccfe0f9c5fbbc5e2b0a84105936b8db41/src/test),
and
[`polars_readstat`](https://github.com/Yousa-Mirage/ferry/releases/tag/test-data-1).

These differences are on purpose:

|  | `haven` | `ferry` |
|----|----|----|
| Stata integers | double | integer |
| Labelled values | `labelled` vectors (codes + labels) | labels as text, or codes (`value_labels = FALSE`) |
| Special missing values | tagged `NA`s | `NA`, and a column of codes with `missing_codes` |
| Display formats and widths | attributes of the columns | in `read_metadata()` |
| Stata `%tw`, `%tm`, `%tq`, `%th`, `%ty` | period counts | dates (start of the period) |
| Stata `%tC` datetimes | off by the leap seconds they count | the clock time |
| Stata date formats aligned to the left (`%-td`, `%-tc`) | numbers | dates |
| SAS `MINGUO` format (Taiwanese dates) | day counts | dates |
| Empty rows at the end of SAS transport v5 files | dropped | kept, unless they can be padding |
| Dates with a part of a day | keep it | whole days |
| SPSS `DTIME` durations | `hms` | `difftime` |
| Stata formats 102 and 103 | error | readable |
| SAS files with no variables | error | empty tibble |
| Bytes that aren’t valid in the file’s encoding | an error, or invalid text | U+FFFD, with a warning |
| Damaged files | an error, or the data that could be read | an error, or the data with a warning |
| Empty strings | `""` | `NA`, or their value label (`empty_as_na = FALSE` keeps `""`) |
| Files from URLs | read | download first |

[Details and edge
cases](https://ferry.yousa-mirage.com/articles/details.html) has more
about how `ferry` reads rarer kinds of data.

## Benchmark

Mean time of 3 runs in seconds to read whole files, as the first read of
an R session (loading the package isn’t timed), on Apple M5, with R
version 4.6.2 (2026-10-29), `ferry` 0.1.0 and `haven` 2.6.1:

| File                     | Size (MB) |  Rows × columns | haven | ferry | Speedup |
|:-------------------------|----------:|----------------:|------:|------:|--------:|
| randhrs1992_2022v1.sav   |      1026 | 45,234 × 19,880 | 66.40 |  5.62 |     12× |
| clinical.sas7bdat        |       452 |    600,000 × 10 |  1.29 |  0.04 |     35× |
| clinical.xpt             |       446 |    600,000 × 10 |  1.45 |  0.03 |     45× |
| clinical-binary.sas7bdat |        61 |    600,000 × 10 |  1.26 |  0.03 |     40× |
| clinical-char.sas7bdat   |        57 |    600,000 × 10 |  1.28 |  0.03 |     40× |
| mixed.dta                |       179 |  2,000,000 × 18 |  2.76 |  0.08 |     34× |
| mixed.sas7bdat           |       260 |  2,000,000 × 18 |  2.70 |  0.09 |     31× |
| mixed.sav                |       287 |  2,000,000 × 18 |  2.86 |  0.11 |     27× |
| mixed.xpt                |       257 |  2,000,000 × 18 |  3.37 |  0.07 |     45× |
| mixed.zsav               |       169 |  2,000,000 × 18 |  3.11 |  0.17 |     18× |
| strings.dta              |       549 |   1,000,000 × 4 |  1.34 |  0.06 |     21× |
| strings.sas7bdat         |       558 |   1,000,000 × 4 |  1.39 |  0.06 |     24× |
| strings.sav              |       538 |   1,000,000 × 4 |  2.64 |  0.10 |     26× |
| wide.dta                 |       297 |  20,000 × 2,000 |  2.09 |  0.09 |     22× |
| wide.sas7bdat            |       313 |  20,000 × 2,000 |  2.06 |  0.09 |     24× |
| wide.sav                 |       333 |  20,000 × 2,000 |  2.14 |  0.12 |     18× |

`ferry` is 12 to 45 times faster than `haven` at the first read of a
whole file. Reading a file again in the same session, it is 11 to 68
times faster, and 6 to 88 times faster at reading 3 of the columns.

It needs more memory while it reads most of these files: the peak of the
R session is up to 1.8 times that with `haven`. For the largest file, it
is about the same (7.6 and 7.4 GB).

`randhrs1992_2022v1` is a real file, the [RAND HRS Longitudinal File
2022
(V1)](https://www.rand.org/well-being/social-and-behavioral-policy/portfolios/aging-longevity/dataprod/hrs-data.html),
a survey with thousands of labelled variables. The others were written
by `haven`: `mixed` is typical survey data (numbers, integer codes,
short strings, a date, a labelled column); `wide` has 2,000 columns;
`strings` has 3 long text columns; `clinical` is laboratory data of
clinical trials, with text much shorter than its columns are wide, also
in compressed SAS files (`-char`, `-binary`). For more information about
the benchmark, see
[`bench/`](https://github.com/Yousa-Mirage/ferry/tree/main/bench).

## Acknowledgements

- The parsers started as [Jon Rothbaum](https://github.com/jrothbaum)’s
  [`polars-readstat-rs`](https://github.com/jrothbaum/polars_readstat)
  crate, a pure-Rust reimplementation of `ReadStat`. They have since
  been fixed, extended and rewritten to output Arrow data (see
  [`ferry-core`](https://github.com/Yousa-Mirage/ferry/tree/main/src/rust/crates/ferry-core)).
  Its test files are used too.
- [`ReadStat`](https://github.com/WizardMac/ReadStat) by Evan Miller,
  the C library behind `haven`, `pandas` and `pyreadstat`, documents
  these file formats.
- [`haven`](https://haven.tidyverse.org) defines the standard behavior
  of reading these files in R, and is what `ferry` is tested against.
- [`savvy`](https://github.com/yutannihilation/savvy) connects R and
  Rust.

## License

MIT, including the parts from `polars-readstat-rs`.
