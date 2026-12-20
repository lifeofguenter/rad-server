//! Days as people know them.

use chrono::{DateTime, Duration, NaiveDate, NaiveTime, TimeZone, Utc};
use chrono_tz::Tz;

pub fn first_moment(day: NaiveDate, timezone: Tz) -> DateTime<Utc> {
    // Midnight does not exist on some days in a few timezones. The day starts an hour later then.
    let midnight = day.and_time(NaiveTime::MIN);
    let local = timezone
        .from_local_datetime(&midnight)
        .earliest()
        .or_else(|| timezone.from_local_datetime(&(midnight + Duration::hours(1))).earliest());
    local.map_or(midnight.and_utc(), |local| local.with_timezone(&Utc))
}

pub fn last_moment(day: NaiveDate, timezone: Tz) -> DateTime<Utc> {
    let next = day.succ_opt().unwrap_or(day);
    first_moment(next, timezone) - Duration::seconds(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_without_midnight_start_later() {
        // Clocks in Beirut go from 0:00 to 1:00 at the start of this day.
        let day = NaiveDate::from_ymd_opt(2026, 3, 29).unwrap();
        let start = first_moment(day, chrono_tz::Asia::Beirut);
        assert_eq!(start.to_rfc3339(), "2026-03-28T22:00:00+00:00");
        let end = last_moment(day.pred_opt().unwrap(), chrono_tz::Asia::Beirut);
        assert_eq!(end, start - Duration::seconds(1));
    }
}
