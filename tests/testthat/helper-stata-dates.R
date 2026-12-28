# Stata's periods and leap seconds, which haven doesn't convert.

# Named vector of the Stata period unit ("w", "m", "q", "h" or "y") of each
# column of `path` with a %tw/%tm/%tq/%th/%ty format (also left-aligned).
stata_period_units <- function(path) {
  formats <- vapply(
    haven::read_dta(path, n_max = 0),
    haven_format,
    character(1)
  )
  formats[is.na(formats)] <- ""
  units <- sub("^%-?t([wmqhy]).*$", "\\1", formats)
  units[units != formats]
}

# First day of Stata period `x` (periods since 1960) as a Date, as Stata's
# dofw()/dofm()/dofq()/dofh() do; %ty holds the year itself. Stata years have
# 52 weeks, starting on 1 January.
stata_period_start <- function(x, unit) {
  first_of_month <- function(year, month) {
    month <- rep_len(month, length(year))
    out <- rep(as.Date(NA), length(year))
    ok <- !is.na(year)
    out[ok] <- as.Date(sprintf("%04d-%02d-01", year[ok], month[ok]))
    out
  }
  switch(
    unit,
    w = first_of_month(1960 + x %/% 52, 1) + 7 * (x %% 52),
    m = first_of_month(1960 + x %/% 12, 1 + x %% 12),
    q = first_of_month(1960 + x %/% 4, 1 + 3 * (x %% 4)),
    h = first_of_month(1960 + x %/% 2, 1 + 6 * (x %% 2)),
    y = first_of_month(x, 1)
  )
}

# The columns of `path` with a %tC format (also left-aligned), whose values
# count leap seconds.
stata_leap_second_columns <- function(path) {
  formats <- vapply(
    haven::read_dta(path, n_max = 0),
    haven_format,
    character(1)
  )
  names(formats)[grepl("^%-?tC", formats)]
}

# The datetimes that `x`, which count the leap seconds since 1972, are on a
# clock without them, by R's own list of leap seconds: as Stata's cofC() does.
without_leap_seconds <- function(x) {
  ends <- as.numeric(.leap.seconds) + seq_along(.leap.seconds)
  x - findInterval(as.numeric(x), ends)
}
