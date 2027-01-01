

<!-- README.md 由 README.qmd 生成，请修改后者。它是上一级目录中 README.qmd 的翻译。 -->

# ferry <img src="../man/figures/logo.png" align="right" height="150" alt="ferry 的 logo" />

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

[English](https://ferry.yousa-mirage.com/) \| 中文

</div>

`ferry`（渡船）把 SAS、Stata 和 SPSS 数据文件读取为 tibble，速度通常是
[`haven`](https://haven.tidyverse.org)（避风港）的 **10 倍以上**。文件由
Rust 编写的解析器多线程读取。

对读取数据的工具来说，准确是最重要的。我们用 1,200
多个由各种程序、各个版本写出的真实数据文件，把 `ferry` 的读取结果与
`haven` 逐一对比，以确保结果准确；并通过长时间的模糊测试（fuzz
testing），确保它能稳定地处理损坏的文件。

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

## 特性

- **准确**：`ferry` 读出的值与 `haven`
  相同，只有少数类型是[有意设计得不同](#与-haven-的区别)。
- **极快**：速度通常是 `haven` 的 [10 到 40 倍](#性能测试)。
- **支持多种格式**：SAS（`.sas7bdat`、传输格式 `.xpt`
  v5/v8）、Stata（`.dta` 格式 102 到 119）和 SPSS（`.sav`、压缩的
  `.zsav`、便携格式 `.por`）。
- **部分读取**：可以只读取需要的列和行，支持
  [tidy-select](https://tidyselect.r-lib.org/reference/language.html)。
- **类型正确**：日期、日期时间、时间和时长都会成为 R 中对应的类型。
- **变量标签**会保留下来，在 Positron 和 RStudio
  的数据查看器中可以直接看到。
- **值标签**可以转换为文本，也可以保留原来的编码。支持 SAS
  的格式目录（format catalog）。
- **缺失值**：各种缺失值都能正确处理，并且可以保留它们的原始值。
- **元数据**：不读取数据，就能查看标签、显示格式、缺失值等信息。

## 安装

### 从 CRAN 安装

``` r
install.packages("ferry")
```

### 从 R-universe 或 R-multiverse 安装

[R-universe](https://yousa-mirage.r-universe.dev) 和
[R-multiverse](https://community.r-multiverse.org) 提供 Windows、macOS
和 Ubuntu 24.04 的二进制包：

``` r
install.packages(
  "ferry",
  repos = c(
    "https://yousa-mirage.r-universe.dev",
    "https://community.r-multiverse.org"
  )
)
```

### 从源码安装

用 [pak](https://pak.r-lib.org/) 从 GitHub 安装开发版：

``` r
pak::pak("Yousa-Mirage/ferry")
```

这种方式需要编译 Rust 代码，在其他 Linux
发行版上安装时也一样，因此要先安装 [Rust
工具链](https://rustup.rs)（1.88 或更高版本）。

## 用法

`read_data()`
根据文件扩展名自动选择读取方式；`read_dta()`、`read_sas()`、`read_xpt()`、`read_sav()`
和 `read_por()` 则各读取一种格式，不看扩展名。与 `haven`
一样，`read_stata()` 就是 `read_dta()`，而 `read_spss()` 可以自动读取
`.sav`、`.zsav` 和 `.por` 文件。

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

`haven`
中有同名的函数。如果同时加载这两个包，后加载的会覆盖先加载的，因此必要时请写明
`ferry::read_dta()` 或 `haven::read_dta()`，以确定调用的是哪一个。

带标签的值默认会转换为标签文本。设置 `value_labels = FALSE`
可以保留编码；用 `col_select`、`skip` 和 `n_max`
可以只读取文件的一部分：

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

### 读取元数据

`read_metadata()`
读取文件中关于变量的信息，而不读取数据。每个读取函数都有对应的元数据版本：`read_dta_metadata()`、`read_sav_metadata()`、`read_spss_metadata()`
等。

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

`meta$variables` 是一个数据框，每个变量一行，行名就是变量名。值标签和
SPSS 的用户自定义缺失值保存在以变量名命名的列表中：

``` r
meta$variables["Species", c("format", "measure")]
#>         format measure
#> Species   F8.0 nominal
meta$value_labels$Species
#>     setosa versicolor  virginica 
#>          1          2          3
```

### 读取为 polars 数据框

`read_data_arrow()` 把文件读取为 Arrow 数据流，而不是
tibble。[polars](https://pola-rs.github.io/r-polars/) 等使用 Arrow
数据的包可以直接接收，不用再转换一次：

``` r
polars::as_polars_df(read_data_arrow("survey.sav"))
```

想直接得到 Polars DataFrame，请用
[`polarsreadstat`](https://polarsreadstat.yousa-mirage.com/)。

### 各格式的专用选项

SAS 的值标签保存在单独的格式目录文件中，可以用 `catalog_file` 指定：

``` r
read_sas("data.sas7bdat", catalog_file = "formats.sas7bcat")
```

对于 SPSS，设置 `user_na = TRUE` 可以把用户自定义缺失值（例如 99 =
“拒绝回答”）作为普通的值保留下来：

``` r
read_sav("survey.sav", user_na = TRUE)
```

也可以把它们读取为 `NA`，另外增加一列
`<列名>_missing`，记录每个缺失值的代码：SPSS 是原来的值，Stata
的特殊缺失值是 `".a"` 到 `".z"`，SAS 的是 `".A"` 到 `".Z"` 或 `"._"`。

``` r
read_dta("survey.dta", missing_codes = TRUE)
```

Stata 14 之前的文件不记录文本编码，默认与 `haven` 一样按 Windows-1252
读取。如果文件来自其他环境，例如中文系统，或者 SAS、SPSS
文件记录的编码有误，可以用
[`encoding`](https://ferry.yousa-mirage.com/zh/articles/details.html#encodings)
指定编码：

``` r
read_dta("old_chinese.dta", encoding = "GBK")
```

## 与 `haven` 的区别

`ferry` 读出的值与 `haven` 相同。测试中用 1,200
多个由各种程序、各个版本写出的文件对比两者的结果，其中包括
[`haven`](https://github.com/tidyverse/haven/tree/464867bb038fe05016ad9adc93cb432aada30337/tests/testthat)、[`ReadStat`](https://github.com/WizardMac/ReadStat/tree/b076cefccfe0f9c5fbbc5e2b0a84105936b8db41/src/test)
和
[`polars_readstat`](https://github.com/Yousa-Mirage/ferry/releases/tag/test-data-1)
的测试文件。

以下区别是有意为之：

|  | `haven` | `ferry` |
|----|----|----|
| Stata 整数 | 双精度浮点数 | 整数 |
| 带标签的值 | `labelled` 向量（编码 + 标签） | 标签文本，或编码（`value_labels = FALSE`） |
| 特殊缺失值 | 带标记的 `NA`（tagged `NA`） | `NA`，用 `missing_codes` 可以另加一列代码 |
| 显示格式和宽度 | 列的属性 | 在 `read_metadata()` 中 |
| Stata 的 `%tw`、`%tm`、`%tq`、`%th`、`%ty` | 时期的序号 | 日期（该时期的第一天） |
| Stata 的 `%tC` 日期时间 | 因计入闰秒而有偏差 | 时钟显示的时间 |
| 左对齐的 Stata 日期格式（`%-td`、`%-tc`） | 数值 | 日期 |
| SAS 的 `MINGUO` 格式（民国纪年日期） | 天数 | 日期 |
| SAS 传输格式 v5 文件末尾的空行 | 丢弃 | 保留，除非它们可能是填充 |
| 带有小数部分的日期 | 保留小数 | 只保留整天并给出警告，或用 `convert_dates = FALSE` 读取存储的数字 |
| SPSS 的 `DTIME` 时长 | `hms` | `difftime` |
| Stata 格式 102 和 103 | 报错 | 可以读取 |
| 没有变量的 SAS 文件 | 报错 | 空的 tibble |
| 在文件编码中无效的字节 | 报错，或得到无效文本 | U+FFFD，并给出警告 |
| 损坏的文件 | 报错，或返回能读出的数据 | 报错，或返回数据并给出警告 |
| 空字符串 | `""` | `NA`，或它的值标签（`empty_as_na = FALSE` 可保留 `""`） |
| URL 上的文件 | 可以读取 | 需要先下载 |

关于 `ferry`
如何读取较少见的数据，请看[细节与特殊情况](https://ferry.yousa-mirage.com/zh/articles/details.html)。

## 性能测试

在绝大多数情况下，`ferry` 的速度都是 `haven` 的 **10 倍以上**。[^1]

| 文件                     | 大小 (MB) |         行 × 列 | haven (秒) | ferry (秒) | 倍数 |
|:-------------------------|----------:|----------------:|-----------:|-----------:|-----:|
| randhrs1992_2022v1.sav   |      1026 | 45,234 × 19,880 |      66.40 |       5.62 |  12× |
| clinical.sas7bdat        |       452 |    600,000 × 10 |       1.29 |       0.04 |  35× |
| clinical.xpt             |       446 |    600,000 × 10 |       1.45 |       0.03 |  45× |
| clinical-binary.sas7bdat |        61 |    600,000 × 10 |       1.26 |       0.03 |  40× |
| clinical-char.sas7bdat   |        57 |    600,000 × 10 |       1.28 |       0.03 |  40× |
| mixed.dta                |       179 |  2,000,000 × 18 |       2.76 |       0.08 |  34× |
| mixed.sas7bdat           |       260 |  2,000,000 × 18 |       2.70 |       0.09 |  31× |
| mixed.sav                |       287 |  2,000,000 × 18 |       2.86 |       0.11 |  27× |
| mixed.xpt                |       257 |  2,000,000 × 18 |       3.37 |       0.07 |  45× |
| mixed.zsav               |       169 |  2,000,000 × 18 |       3.11 |       0.15 |  21× |
| strings.dta              |       549 |   1,000,000 × 4 |       1.34 |       0.06 |  21× |
| strings.sas7bdat         |       558 |   1,000,000 × 4 |       1.39 |       0.06 |  24× |
| strings.sav              |       538 |   1,000,000 × 4 |       2.64 |       0.10 |  26× |
| wide.dta                 |       297 |  20,000 × 2,000 |       2.09 |       0.09 |  22× |
| wide.sas7bdat            |       313 |  20,000 × 2,000 |       2.06 |       0.09 |  24× |
| wide.sav                 |       333 |  20,000 × 2,000 |       2.14 |       0.12 |  18× |

`randhrs1992_2022v1` 是真实的调查数据，有数千个带标签的变量；其他文件由
`haven`
写出。各个文件的内容、计时方法、内存占用，以及只读取部分列和单线程读取的速度，请看[性能测试](https://ferry.yousa-mirage.com/zh/articles/benchmark.html)一文。

## 致谢

- 解析器最初来自 [Jon Rothbaum](https://github.com/jrothbaum) 的
  [`polars-readstat-rs`](https://github.com/jrothbaum/polars_readstat)，它用纯
  Rust 重新实现了 `ReadStat`。此后我们修复、扩展了这些代码，并改写为输出
  Arrow 数据（见
  [`ferry-core`](https://github.com/Yousa-Mirage/ferry/tree/main/src/rust/crates/ferry-core)）。我们也使用了它的测试文件。
- Evan Miller 的 [`ReadStat`](https://github.com/WizardMac/ReadStat) 是
  `haven`、`pandas` 和 `pyreadstat` 背后的 C
  库，也是了解这些文件格式的重要资料。
- [`haven`](https://haven.tidyverse.org) 确立了在 R
  中读取这些文件的标准行为，也是 `ferry` 测试时的对照。
- [`savvy`](https://github.com/yutannihilation/savvy) 连接了 R 和 Rust。

## 许可证

MIT，包括来自 `polars-readstat-rs` 的部分。

[^1]: 读取整个文件的秒数，取 3 次的平均值；每次都是 R
    会话中的第一次读取（不计加载包的时间）。测试环境为 Apple M5、R
    version 4.6.2 (2026-10-29)、`ferry` 0.1.0 和 `haven` 2.6.1。
