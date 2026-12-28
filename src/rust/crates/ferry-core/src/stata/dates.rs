//! Stata's date and datetime display formats, and the dates their values are.

use crate::stata::types::{NumericType, VarType};

#[derive(Debug, Clone, Copy)]
pub(crate) enum StataTimeFormatKind {
    Date(StataDateUnit),
    DateTime,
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
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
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
        StataDateUnit::Day => return i32::try_from(v - 3653).ok(),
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
        'c' | 'C' => allow_datetime(var_type).then_some(StataTimeFormatKind::DateTime),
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
const EPOCH_DAYS: i64 = 3653;
const EPOCH_MILLIS: i64 = EPOCH_DAYS * 86_400_000;

/// `value` truncated to a whole number; `None` if it has none in range.
fn whole(value: f64) -> Option<i64> {
    // `i64::MAX as f64` is 2^63, one too many.
    (value >= i64::MIN as f64 && value < i64::MAX as f64).then_some(value as i64)
}

/// The days since 1970-01-01 of a value of a date format.
pub(crate) fn stata_date_to_days(value: f64, unit: StataDateUnit) -> Option<i32> {
    match unit {
        StataDateUnit::Day => i32::try_from(whole(value.floor())?.checked_sub(EPOCH_DAYS)?).ok(),
        _ => stata_period_to_days(value, unit),
    }
}

/// The milliseconds since 1970-01-01 00:00 of a value of a datetime format,
/// rounded to whole ones.
pub(crate) fn stata_datetime_to_millis(value: f64) -> Option<i64> {
    whole(value.round())?.checked_sub(EPOCH_MILLIS)
}

#[cfg(test)]
mod tests {
    use super::{
        days_from_civil, stata_date_to_days, stata_datetime_to_millis, stata_period_to_days,
        StataDateUnit,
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
        assert!(matches!(kind("%tC"), Some(K::DateTime)));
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
        let day = |v| stata_date_to_days(v, StataDateUnit::Day);
        assert_eq!(day(0.0), days(1960, 1, 1));
        assert_eq!(day(3653.9), days(1970, 1, 1));
        assert_eq!(day(-0.5), days(1959, 12, 31));
        assert_eq!(day(1e10), None);
        assert_eq!(day(f64::NAN), None);
    }

    #[test]
    fn datetimes_are_milliseconds_from_1960() {
        assert_eq!(stata_datetime_to_millis(315_619_200_000.0), Some(0));
        assert_eq!(stata_datetime_to_millis(315_619_200_001.9), Some(2));
        assert_eq!(stata_datetime_to_millis(i64::MIN as f64), None);
        assert_eq!(stata_datetime_to_millis(1e19), None);
        assert_eq!(stata_datetime_to_millis(f64::NAN), None);
    }
}
