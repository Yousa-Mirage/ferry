mod base30;
pub(crate) mod data;
pub(crate) mod error;
pub(crate) mod header;
pub(crate) mod metadata;
pub(crate) mod por;
pub(crate) mod reader;
pub(crate) mod types;

pub use error::{Error, Result};
pub use reader::SpssReader;
pub use types::{Endian, Header, Metadata, VarType};

/// SPSS display format names by format type code, as ReadStat lists them.
const FORMAT_NAMES: [&str; 42] = [
    "", "A", "AHEX", "COMMA", "DOLLAR", "F", "IB", "PIBHEX", "P", "PIB", "PK", "RB", "RBHEX", "",
    "", "Z", "N", "E", "", "", "DATE", "TIME", "DATETIME", "ADATE", "JDATE", "DTIME", "WKDAY",
    "MONTH", "MOYR", "QYR", "WKYR", "PCT", "DOT", "CCA", "CCB", "CCC", "CCD", "CCE", "EDATE",
    "SDATE", "MTIME", "YMDHMS",
];

/// A display format as SPSS writes it, e.g. `F8.2`, `A20` or `DATE11`, like
/// ReadStat (and so haven): `F` and formats with decimals always show them.
/// `None` for an unknown type code.
pub fn format_string(code: u32, width: u32, decimals: u32) -> Option<String> {
    let name = *FORMAT_NAMES.get(usize::try_from(code).ok()?)?;
    if name.is_empty() {
        return None;
    }
    Some(if decimals > 0 || name == "F" {
        format!("{name}{width}.{decimals}")
    } else if width > 0 {
        format!("{name}{width}")
    } else {
        name.to_string()
    })
}

const SPSS_DURATION_MICROS_PER_SECOND: f64 = 1_000_000.0;

/// Seconds from SPSS's epoch (1582-10-14) to 1970-01-01.
const SPSS_EPOCH_SHIFT_SECS: f64 = 12_219_379_200.0;

/// SPSS date (seconds since 1582-10-14) → days since 1970-01-01.
pub(crate) fn spss_date_to_days(seconds: f64) -> i32 {
    ((seconds - SPSS_EPOCH_SHIFT_SECS) / 86_400.0).floor() as i32
}

/// SPSS datetime (seconds since 1582-10-14) → milliseconds since 1970-01-01,
/// keeping fractional seconds.
pub(crate) fn spss_datetime_to_millis(seconds: f64) -> i64 {
    ((seconds - SPSS_EPOCH_SHIFT_SECS) * 1_000.0).round() as i64
}

/// SPSS time (seconds since midnight) → nanoseconds, keeping fractional seconds.
pub(crate) fn spss_time_to_nanos(seconds: f64) -> i64 {
    (seconds * 1_000_000_000.0).round() as i64
}

pub(crate) fn spss_duration_to_micros(seconds: f64) -> Result<i64> {
    let micros = (seconds * SPSS_DURATION_MICROS_PER_SECOND).round();
    let upper_exclusive = -(i64::MIN as f64);
    if !micros.is_finite() || micros < i64::MIN as f64 || micros >= upper_exclusive {
        return Err(Error::Unsupported(
            "SPSS DTIME value is outside the Duration(us) range".to_string(),
        ));
    }
    Ok(micros as i64)
}

#[cfg(test)]
mod format_string_tests {
    use super::format_string;

    #[test]
    fn formats_are_written_like_spss() {
        assert_eq!(format_string(5, 8, 2).as_deref(), Some("F8.2"));
        assert_eq!(format_string(5, 8, 0).as_deref(), Some("F8.0"));
        assert_eq!(format_string(1, 20, 0).as_deref(), Some("A20"));
        assert_eq!(format_string(20, 11, 0).as_deref(), Some("DATE11"));
        assert_eq!(format_string(3, 10, 2).as_deref(), Some("COMMA10.2"));
    }

    #[test]
    fn unknown_type_codes_have_no_format() {
        assert_eq!(format_string(0, 8, 0), None);
        assert_eq!(format_string(13, 8, 0), None);
        assert_eq!(format_string(42, 8, 0), None);
    }
}
