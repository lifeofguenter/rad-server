//! Operation intervals: the fixed time slices in which delivery is counted and priorities are set.
//!
//! Rules from Revive's `OX_OperationInterval`.

use chrono::{DateTime, Datelike, Duration, TimeZone, Timelike, Utc};

const MINUTES_PER_DAY: u32 = 24 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("operation interval must divide 60 minutes evenly, got {0}")]
pub struct InvalidInterval(pub u32);

/// Length of an operation interval. Always a divisor of 60 minutes, so every interval lies within
/// one clock hour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OperationInterval {
    minutes: u32,
}

/// One operation interval. `end` is inclusive: the last second that belongs to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
}

impl OperationInterval {
    pub fn new(minutes: u32) -> Result<Self, InvalidInterval> {
        if minutes == 0 || !60u32.is_multiple_of(minutes) {
            return Err(InvalidInterval(minutes));
        }
        Ok(Self { minutes })
    }

    pub fn minutes(self) -> u32 {
        self.minutes
    }

    pub fn seconds(self) -> i64 {
        i64::from(self.minutes) * 60
    }

    pub fn per_day(self) -> u32 {
        MINUTES_PER_DAY / self.minutes
    }

    pub fn per_week(self) -> u32 {
        7 * self.per_day()
    }

    /// Position of the interval within the week, counted from Sunday 00:00 UTC.
    pub fn id(self, at: DateTime<Utc>) -> u32 {
        let minutes =
            at.weekday().num_days_from_sunday() * MINUTES_PER_DAY + at.hour() * 60 + at.minute();
        minutes / self.minutes
    }

    pub fn previous_id(self, id: u32) -> u32 {
        id.checked_sub(1).unwrap_or(self.per_week() - 1)
    }

    pub fn bounds(self, at: DateTime<Utc>) -> Bounds {
        let seconds = at.timestamp();
        let start = seconds - seconds.rem_euclid(self.seconds());
        let start = Utc
            .timestamp_opt(start, 0)
            .single()
            .expect("flooring a valid timestamp keeps it in range");
        Bounds { start, end: start + Duration::seconds(self.seconds() - 1) }
    }

    pub fn previous_bounds(self, at: DateTime<Utc>) -> Bounds {
        self.bounds(self.bounds(at).start - Duration::seconds(1))
    }

    /// Number of intervals between two moments, rounded to the nearest whole interval.
    pub fn remaining(self, start: DateTime<Utc>, end: DateTime<Utc>) -> u32 {
        let seconds = (end - start).num_seconds();
        if seconds <= 0 {
            return 0;
        }
        (seconds as f64 / self.seconds() as f64).round() as u32
    }
}

impl Default for OperationInterval {
    fn default() -> Self {
        Self { minutes: 60 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    #[test]
    fn only_divisors_of_an_hour_are_valid() {
        for minutes in [1, 5, 10, 15, 20, 30, 60] {
            assert!(OperationInterval::new(minutes).is_ok(), "{minutes}");
        }
        for minutes in [0, 7, 45, 61, 120] {
            assert!(OperationInterval::new(minutes).is_err(), "{minutes}");
        }
    }

    #[test]
    fn ids_count_from_sunday_midnight_utc() {
        let hourly = OperationInterval::default();
        assert_eq!(hourly.id(at("2026-12-20T00:00:00Z")), 0);
        assert_eq!(hourly.id(at("2026-12-20T01:30:00Z")), 1);
        assert_eq!(hourly.id(at("2026-12-19T23:59:59Z")), 167);
        assert_eq!(hourly.per_week(), 168);
        assert_eq!(hourly.minutes(), 60);
        assert_eq!(hourly.previous_id(0), 167);
    }

    #[test]
    fn bounds_are_inclusive_and_contiguous() {
        let quarter = OperationInterval::new(15).unwrap();
        let bounds = quarter.bounds(at("2026-12-19T10:44:59Z"));
        assert_eq!(bounds.start, at("2026-12-19T10:30:00Z"));
        assert_eq!(bounds.end, at("2026-12-19T10:44:59Z"));
        let previous = quarter.previous_bounds(at("2026-12-19T10:44:59Z"));
        assert_eq!(previous.end + Duration::seconds(1), bounds.start);
    }

    #[test]
    fn remaining_rounds_to_whole_intervals() {
        let hourly = OperationInterval::default();
        let start = at("2026-12-19T10:00:00Z");
        assert_eq!(hourly.remaining(start, at("2026-12-19T23:59:59Z")), 14);
        assert_eq!(hourly.remaining(start, start), 0);
        assert_eq!(hourly.remaining(start, at("2026-12-19T09:00:00Z")), 0);
    }
}
