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

use crate::times::{since_1970, TimeKind};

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

/// How the values of a variable with this display format count time, if they do.
fn time_kind_of_format(code: u32) -> Option<TimeKind> {
    match code {
        20 | 23 | 24 | 38 | 39 => Some(TimeKind::Date),
        21 => Some(TimeKind::Time),
        22 | 41 => Some(TimeKind::DateTime),
        25 => Some(TimeKind::Duration),
        _ => None,
    }
}

/// Seconds from SPSS's epoch (1582-10-14) to 1970-01-01.
const SPSS_EPOCH_SHIFT_SECS: f64 = 12_219_379_200.0;

/// An SPSS value counted as `kind` says. SPSS counts everything in seconds,
/// dates and datetimes from 1582-10-14; a date may have a time of day, which
/// is dropped.
pub(crate) fn spss_time(kind: TimeKind, seconds: f64) -> f64 {
    match kind {
        TimeKind::Date => ((seconds - SPSS_EPOCH_SHIFT_SECS) / 86_400.0).floor(),
        TimeKind::DateTime => since_1970(seconds, SPSS_EPOCH_SHIFT_SECS),
        TimeKind::Time | TimeKind::Duration => seconds,
    }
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
