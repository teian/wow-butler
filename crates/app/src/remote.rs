//! Shared remote-addon presentation helpers. Zoned RFC-3339 timestamps are
//! converted to the local calendar day like Flutter's `DateTime.toLocal()`;
//! naive timestamps already represent local wall time and pass through unchanged.

use chrono::{NaiveDateTime, TimeZone};
use wow_butler_core::datetime::parse_naive;
use wow_butler_core::format::{format_date, format_relative};

pub(crate) fn generation_is_current(candidate: u64, current: u64) -> bool {
    candidate == current
}

pub(crate) fn release_date_in_timezone<Tz: TimeZone>(
    date: &str,
    timezone: &Tz,
) -> Option<NaiveDateTime> {
    chrono::DateTime::parse_from_rfc3339(date)
        .ok()
        .map(|date| date.with_timezone(timezone).naive_local())
        .or_else(|| parse_naive(date))
}

pub(crate) fn format_remote_date(date: Option<&str>) -> String {
    format_date(date.and_then(|date| release_date_in_timezone(date, &chrono::Local)))
}

pub(crate) fn format_remote_relative(date: Option<&str>, now: NaiveDateTime) -> String {
    let date = date.and_then(|date| release_date_in_timezone(date, &chrono::Local));
    format_relative(date, now)
}

#[cfg(test)]
mod tests {
    use super::{format_remote_date, release_date_in_timezone};
    use wow_butler_core::format::format_date;

    #[test]
    fn zoned_dates_convert_to_the_local_calendar_day() {
        let offset = chrono::FixedOffset::east_opt(2 * 60 * 60).unwrap();
        let date = release_date_in_timezone("2026-12-17T23:30:00Z", &offset);
        assert_eq!(format_date(date), "18.12.2026");
        let naive = release_date_in_timezone("2026-12-17T23:30:00.000", &offset);
        assert_eq!(format_date(naive), "17.12.2026");
    }

    #[test]
    fn naive_date_format_and_invalid_fallback_are_stable() {
        assert_eq!(
            format_remote_date(Some("2026-12-17T22:33:37.000")),
            "17.12.2026"
        );
        assert_eq!(format_remote_date(None), "–");
        assert_eq!(format_remote_date(Some("invalid")), "–");
    }
}
