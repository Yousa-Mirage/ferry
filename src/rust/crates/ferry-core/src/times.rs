//! Dates, datetimes and times.
//!
//! Every format stores them as numbers, from an epoch and in a unit of its
//! own. They are read as `Float64` columns too, counted as [`TimeKind`] says:
//! doubles hold whatever a file does, which integers of a fixed unit don't.

use arrow_schema::Field;
use std::collections::HashMap;

/// What the numbers of a `Float64` column stand for, other than numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeKind {
    /// Whole days since 1970-01-01.
    Date,
    /// Seconds since 1970-01-01 00:00, on a clock without a time zone.
    DateTime,
    /// Seconds since midnight.
    Time,
    /// Seconds.
    Duration,
}

impl TimeKind {
    /// The key of the kind in the metadata of a [`Field`].
    const KEY: &'static str = "ferry.time";

    fn name(self) -> &'static str {
        match self {
            Self::Date => "date",
            Self::DateTime => "datetime",
            Self::Time => "time",
            Self::Duration => "duration",
        }
    }

    /// The kind of the column `field` describes, `None` if it isn't one of
    /// times.
    pub fn of_field(field: &Field) -> Option<Self> {
        let name = field.metadata().get(Self::KEY)?;
        [Self::Date, Self::DateTime, Self::Time, Self::Duration]
            .into_iter()
            .find(|kind| kind.name() == name)
    }

    /// `field`, as that of a column of this kind.
    pub(crate) fn mark(self, field: Field) -> Field {
        let metadata = HashMap::from([(Self::KEY.to_string(), self.name().to_string())]);
        field.with_metadata(metadata)
    }
}

/// `seconds` since an epoch as seconds since 1970, `shift` seconds later.
///
/// A file has the double nearest to a time, which the subtraction shows: 0.001
/// seconds past 1970 is 0.0010013580322265625 in SPSS, which counts from
/// 1582. If a time in whole milliseconds, or else microseconds, is stored as
/// the same double, it is taken for the one that was meant.
pub(crate) fn since_1970(seconds: f64, shift: f64) -> f64 {
    let exact = seconds - shift;
    [1e3, 1e6]
        .into_iter()
        .map(|per_second| (exact * per_second).round() / per_second)
        .find(|rounded| rounded + shift == seconds)
        .unwrap_or(exact)
}

#[cfg(test)]
mod tests {
    use super::*;
    use arrow_schema::DataType;

    #[test]
    fn a_field_has_the_kind_it_was_marked_with() {
        let field = Field::new("x", DataType::Float64, true);
        assert_eq!(TimeKind::of_field(&field), None);
        for kind in [
            TimeKind::Date,
            TimeKind::DateTime,
            TimeKind::Time,
            TimeKind::Duration,
        ] {
            assert_eq!(TimeKind::of_field(&kind.mark(field.clone())), Some(kind));
        }
    }

    const SPSS: f64 = 12_219_379_200.0;
    const SAS: f64 = 315_619_200.0;

    #[test]
    fn decimals_lost_to_the_epoch_are_recovered() {
        for shift in [SAS, SPSS] {
            for time in [0.001, 0.29, -1.001, 1_577_773_230.123] {
                assert_eq!(since_1970(time + shift, shift), time);
            }
        }
        assert_eq!(since_1970(1.000_002 + SAS, SAS), 1.000_002);
    }

    #[test]
    fn times_between_microseconds_stay_what_the_file_has() {
        let stored = 1.0 / 3.0 + SAS;
        assert_eq!(since_1970(stored, SAS), stored - SAS);
    }

    #[test]
    fn times_of_any_size_are_kept() {
        assert_eq!(since_1970(1e300, SPSS), 1e300);
        assert_eq!(since_1970(f64::INFINITY, SPSS), f64::INFINITY);
        assert_eq!(since_1970(1e13, SPSS), 1e13 - SPSS);
    }
}
