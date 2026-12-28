//! Stata's date and datetime display formats, and the dates their values are.

use crate::stata::types::{NumericType, VarType};

#[derive(Debug, Clone, Copy)]
pub(crate) enum StataTimeFormatKind {
    Date(StataDateUnit),
    /// `%tc`, in which every day has 86,400 seconds.
    DateTime,
    /// `%tC`, which counts leap seconds too.
    DateTimeWithLeapSeconds,
}

/// Unit of a Stata date-like display format. Only `Day` (`%td`) counts days
/// since 1960-01-01; the others count periods since 1960 (`%ty` holds the
/// calendar year itself) and are mapped to the first day of the period.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StataDateUnit {
    Day,
    Week,
    Month,
    Quarter,
    Half,
    Year,
}

impl StataDateUnit {
    fn from_char(c: char) -> Option<Self> {
        match c {
            'd' => Some(Self::Day),
            'w' => Some(Self::Week),
            'm' => Some(Self::Month),
            'q' => Some(Self::Quarter),
            'h' => Some(Self::Half),
            'y' => Some(Self::Year),
            _ => None,
        }
    }
}

/// Days from 1970-01-01 to the given proleptic Gregorian date
/// (Howard Hinnant's `days_from_civil`).
const fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Convert a Stata period value (`%tw/%tm/%tq/%th/%ty`) to days since
/// 1970-01-01, i.e. the first day of that period. Stata weeks are 52 per
/// year, starting on Jan 1 (week 52 absorbs the remaining 1–2 days).
fn stata_period_to_days(value: f64, unit: StataDateUnit) -> Option<i32> {
    if !value.is_finite() {
        return None;
    }
    let v = value.floor();
    // Far outside any representable date; avoids i64 overflow below.
    if v.abs() > 1e12 {
        return None;
    }
    let v = v as i64;
    let (year, month, extra_days) = match unit {
        StataDateUnit::Day => (1960, 1, v),
        StataDateUnit::Week => (1960 + v.div_euclid(52), 1, 7 * v.rem_euclid(52)),
        StataDateUnit::Month => (1960 + v.div_euclid(12), v.rem_euclid(12) + 1, 0),
        StataDateUnit::Quarter => (1960 + v.div_euclid(4), 3 * v.rem_euclid(4) + 1, 0),
        StataDateUnit::Half => (1960 + v.div_euclid(2), 6 * v.rem_euclid(2) + 1, 0),
        StataDateUnit::Year => (v, 1, 0),
    };
    i32::try_from(days_from_civil(year, month, 1) + extra_days).ok()
}

fn allow_date(var_type: &VarType) -> bool {
    matches!(
        var_type,
        VarType::Numeric(NumericType::Byte)
            | VarType::Numeric(NumericType::Int)
            | VarType::Numeric(NumericType::Long)
            | VarType::Numeric(NumericType::Float)
            | VarType::Numeric(NumericType::Double)
    )
}

fn allow_datetime(var_type: &VarType) -> bool {
    matches!(
        var_type,
        VarType::Numeric(NumericType::Long)
            | VarType::Numeric(NumericType::Float)
            | VarType::Numeric(NumericType::Double)
    )
}

pub(crate) fn stata_time_format_kind(
    format: Option<&str>,
    var_type: &VarType,
) -> Option<StataTimeFormatKind> {
    // `%[-]t<unit>...`, or the older `%[-]<unit>...`; `-` only left-aligns.
    let body = format?.trim().strip_prefix('%')?;
    let body = body.strip_prefix('-').unwrap_or(body);
    let body = body.strip_prefix('t').unwrap_or(body);
    match body.chars().next()? {
        // `%tc`/`%tC` values are milliseconds since 1960-01-01 00:00 whatever
        // the display format shows, so a time-only display is still a datetime.
        'c' => allow_datetime(var_type).then_some(StataTimeFormatKind::DateTime),
        'C' => allow_datetime(var_type).then_some(StataTimeFormatKind::DateTimeWithLeapSeconds),
        unit @ ('d' | 'w' | 'm' | 'q' | 'h' | 'y') => {
            if allow_date(var_type) {
                StataDateUnit::from_char(unit).map(StataTimeFormatKind::Date)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Days from 1960-01-01, Stata's epoch, to 1970-01-01.
const EPOCH_DAYS: f64 = 3653.0;

/// The days since 1970-01-01 of a value of a date format, whole ones.
pub(crate) fn stata_date(value: f64, unit: StataDateUnit) -> Option<f64> {
    match unit {
        StataDateUnit::Day => Some(value.floor() - EPOCH_DAYS),
        _ => stata_period_to_days(value, unit).map(f64::from),
    }
}

/// The seconds since 1970-01-01 00:00 of a value of a datetime format. Stata
/// counts whole milliseconds, so it is rounded to them.
pub(crate) fn stata_datetime(value: f64) -> f64 {
    (value.round() - EPOCH_DAYS * 86_400_000.0) / 1_000.0
}

/// The first days after a leap second, which was 23:59:60 of the day before:
/// years and months. None has been announced since the last.
const AFTER_LEAP_SECONDS: [(i64, i64); 27] = [
    (1972, 7),
    (1973, 1),
    (1974, 1),
    (1975, 1),
    (1976, 1),
    (1977, 1),
    (1978, 1),
    (1979, 1),
    (1980, 1),
    (1981, 7),
    (1982, 7),
    (1983, 7),
    (1985, 7),
    (1988, 1),
    (1990, 1),
    (1991, 1),
    (1992, 7),
    (1993, 7),
    (1994, 7),
    (1996, 1),
    (1997, 7),
    (1999, 1),
    (2006, 1),
    (2009, 1),
    (2012, 7),
    (2015, 7),
    (2017, 1),
];

/// When each leap second was over, in milliseconds since 1970 that count it
/// and those before it.
const LEAP_SECOND_ENDS: [f64; 27] = {
    let mut ends = [0.0; 27];
    let mut i = 0;
    while i < ends.len() {
        let (year, month) = AFTER_LEAP_SECONDS[i];
        let seconds = days_from_civil(year, month, 1) * 86_400 + i as i64 + 1;
        ends[i] = (seconds * 1_000) as f64;
        i += 1;
    }
    ends
};

/// [`stata_datetime`] of a value that counts leap seconds, like Stata's
/// `cofC()`. A time in a leap second, which other clocks don't have, is one
/// in the second after it, as in POSIX.
pub(crate) fn stata_datetime_with_leap_seconds(value: f64) -> f64 {
    let since_1970 = value.round() - EPOCH_DAYS * 86_400_000.0;
    let leap_seconds = LEAP_SECOND_ENDS.partition_point(|&end| end <= since_1970);
    (since_1970 - leap_seconds as f64 * 1_000.0) / 1_000.0
}

#[cfg(test)]
mod tests {
    use super::{
        days_from_civil, stata_date, stata_datetime, stata_datetime_with_leap_seconds,
        stata_period_to_days, StataDateUnit,
    };

    fn days(y: i64, m: i64, d: i64) -> Option<i32> {
        i32::try_from(days_from_civil(y, m, d)).ok()
    }

    #[test]
    fn civil_epoch() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(1960, 1, 1), -3653);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
    }

    #[test]
    fn every_tc_format_is_a_datetime() {
        use super::{stata_time_format_kind, StataTimeFormatKind as K};
        use crate::stata::types::{NumericType, VarType};
        let dbl = VarType::Numeric(NumericType::Double);
        let kind = |f: &str| stata_time_format_kind(Some(f), &dbl);
        assert!(matches!(kind("%tc"), Some(K::DateTime)));
        assert!(matches!(kind("%tC"), Some(K::DateTimeWithLeapSeconds)));
        assert!(matches!(
            kind("%-tCHH:MM:SS"),
            Some(K::DateTimeWithLeapSeconds)
        ));
        assert!(matches!(kind("%tcCCYY-NN-DD_HH:MM:SS"), Some(K::DateTime)));
        assert!(matches!(kind("%tcDD_Mon_CCYY"), Some(K::DateTime)));
        // A time-only display still stores a full datetime.
        assert!(matches!(kind("%tcHH:MM:SS"), Some(K::DateTime)));
        assert!(matches!(kind("%tchh:MM_am"), Some(K::DateTime)));
    }

    #[test]
    fn left_aligned_and_old_style_formats_are_recognised() {
        use super::{stata_time_format_kind, StataDateUnit as U, StataTimeFormatKind as K};
        use crate::stata::types::{NumericType, VarType};
        let dbl = VarType::Numeric(NumericType::Double);
        let kind = |f: &str| stata_time_format_kind(Some(f), &dbl);
        assert!(matches!(kind("%-td"), Some(K::Date(U::Day))));
        assert!(matches!(kind("%-tdDD/NN/CCYY"), Some(K::Date(U::Day))));
        assert!(matches!(kind("%-tm"), Some(K::Date(U::Month))));
        assert!(matches!(kind("%-tcHH:MM"), Some(K::DateTime)));
        assert!(matches!(kind("%d"), Some(K::Date(U::Day))));
        assert!(matches!(kind("%-d"), Some(K::Date(U::Day))));
        assert!(kind("%9.0g").is_none());
        assert!(kind("%-9.0g").is_none());
        assert!(kind("%-12s").is_none());
        assert!(kind("%tb").is_none());
        assert!(
            stata_time_format_kind(Some("%-tc"), &VarType::Numeric(NumericType::Int)).is_none()
        );
    }

    #[test]
    fn stata_periods_map_to_period_start() {
        use StataDateUnit::*;
        assert_eq!(stata_period_to_days(0.0, Day), days(1960, 1, 1));
        assert_eq!(stata_period_to_days(600.0, Month), days(2010, 1, 1));
        assert_eq!(stata_period_to_days(-1.0, Month), days(1959, 12, 1));
        assert_eq!(stata_period_to_days(201.0, Quarter), days(2010, 4, 1));
        assert_eq!(stata_period_to_days(101.0, Half), days(2010, 7, 1));
        assert_eq!(stata_period_to_days(2010.0, Year), days(2010, 1, 1));
        assert_eq!(
            stata_period_to_days(52.0 * 50.0 + 1.0, Week),
            days(2010, 1, 8)
        );
        assert_eq!(stata_period_to_days(f64::NAN, Month), None);
    }

    #[test]
    fn days_are_counted_from_1960_without_their_fraction() {
        let day = |v| stata_date(v, StataDateUnit::Day);
        assert_eq!(day(0.0), Some(-3653.0));
        assert_eq!(day(3653.9), Some(0.0));
        assert_eq!(day(-0.5), Some(-3654.0));
        assert_eq!(day(1e10), Some(1e10 - 3653.0));
    }

    #[test]
    fn leap_seconds_are_not_counted() {
        // Milliseconds since 1960 of midnight on 1972-07-01, before which the
        // first leap second was, and on 2017-01-01, before which the 27th was.
        for (midnight, before) in [(394_416_000_000.0, 0.0), (1_798_848_000_000.0, 26.0)] {
            let clock = stata_datetime(midnight);
            // Seconds from the start of the leap second.
            let at = |seconds: f64| {
                stata_datetime_with_leap_seconds(midnight + (before + seconds) * 1e3) - clock
            };
            assert_eq!(at(-1.0), -1.0);
            assert_eq!(at(0.0), 0.0);
            assert_eq!(at(0.5), 0.5);
            assert_eq!(at(1.0), 0.0);
            assert_eq!(at(61.0), 60.0);
        }
        assert_eq!(stata_datetime_with_leap_seconds(0.0), stata_datetime(0.0));
    }

    #[test]
    fn datetimes_are_milliseconds_from_1960() {
        assert_eq!(stata_datetime(315_619_200_000.0), 0.0);
        assert_eq!(stata_datetime(315_619_200_001.9), 0.002);
        assert_eq!(stata_datetime(1e19), (1e19 - 315_619_200_000.0) / 1e3);
    }
}
