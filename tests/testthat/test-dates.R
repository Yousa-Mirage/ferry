# Write `df` with haven to a temporary file with extension `ext`, which lasts
# until the calling test ends, and return its path.
local_written <- function(df, ext, env = parent.frame()) {
  path <- withr::local_tempfile(fileext = paste0(".", ext), .local_envir = env)
  switch(
    ext,
    sas7bdat = haven::write_sas(df, path),
    xpt = haven::write_xpt(df, path, name = "data"),
    sav = haven::write_sav(df, path),
    dta = haven::write_dta(df, path)
  )
  path
}

test_that("a date with a fraction of a day is the day it's in, as R prints haven's", {
  dates <- structure(c(100.6, -100.6, 0.5, -0.5, -3653.4), class = "Date")
  expected <- data.frame(d = as.Date(format(dates)))

  for (ext in c("sas7bdat", "xpt", "sav", "dta")) {
    path <- local_written(data.frame(d = dates), ext)

    expect_equal(read_ours(path), expected)
    expect_equal(format(read_ours(path)$d), format(read_haven(path)$d))
  }
})
