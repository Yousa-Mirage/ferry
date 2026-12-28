# ferry-core

Readers for SAS (`.sas7bdat`, `.xpt`, `.sas7bcat`), Stata (`.dta`) and SPSS
(`.sav`, `.zsav`, `.por`) files. They output Arrow record batches and know
nothing of R; the R package's crate (`src/rust/src/`) adapts them.

This crate started as
[`polars-readstat-rs`](https://crates.io/crates/polars-readstat-rs) 0.27.1 by
Jon Rothbaum, MIT-licensed (see `LICENSE`). `CHANGES.md` records how it was
changed until it became this crate.
