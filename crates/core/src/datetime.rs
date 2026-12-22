//! Helpers for Flutter's ISO-8601 timestamps.
//!
//! Flutter's `DateTime.toIso8601String()` emits local-naive forms
//! (`2026-12-12T22:33:37.458653`) and UTC forms (`2026-12-11T16:31:13.800Z`)
//! with variable fractional precision (3 digits for milliseconds, 6 when
//! microseconds are non-zero). The serde models store these as raw strings for
//! byte-exact round-trips; this module parses/compares/formats them for logic.

use chrono::NaiveDateTime;

/// Parse a Flutter ISO-8601 timestamp into a naive date-time (wall-clock).
///
/// Accepts an optional trailing `Z` (UTC) and optional fractional seconds, and
/// a space instead of `T`. UTC and local forms are compared by wall-clock,
/// which is exact for the same-form timestamps sources produce.
pub fn parse_naive(s: &str) -> Option<NaiveDateTime> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let s = s
        .strip_suffix('Z')
        .or_else(|| s.strip_suffix('z'))
        .unwrap_or(s);
    let s = s.replace(' ', "T");
    // chrono's `%.f` accepts an optional fractional part.
    NaiveDateTime::parse_from_str(&s, "%Y-%m-%dT%H:%M:%S%.f").ok()
}

/// Compare two ISO-8601 timestamp strings chronologically. Unparseable values
/// fall back to string ordering so sorting never panics on bad data.
pub fn cmp_iso(a: &str, b: &str) -> std::cmp::Ordering {
    match (parse_naive(a), parse_naive(b)) {
        (Some(x), Some(y)) => x.cmp(&y),
        _ => a.cmp(b),
    }
}

/// Format a naive date-time the way Flutter's `toIso8601String()` does:
/// `YYYY-MM-DDTHH:MM:SS` plus at least `.mmm` (milliseconds), six digits when
/// sub-millisecond microseconds are non-zero, and a trailing `Z` when `utc` is
/// set. Even whole seconds include `.000` in Dart.
pub fn format_flutter(dt: NaiveDateTime, utc: bool) -> String {
    let base = dt.format("%Y-%m-%dT%H:%M:%S").to_string();
    let micros = dt.and_utc().timestamp_subsec_micros();
    let millis = micros / 1000;
    let sub_millis = micros % 1000;
    let frac = if sub_millis != 0 {
        format!(".{:03}{:03}", millis, sub_millis)
    } else {
        format!(".{millis:03}")
    };
    let z = if utc { "Z" } else { "" };
    format!("{base}{frac}{z}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_local_and_utc_forms() {
        assert!(parse_naive("2026-12-12T22:33:37.458653").is_some());
        assert!(parse_naive("2026-12-11T16:31:13.800Z").is_some());
        assert!(parse_naive("2026-12-17T10:08:48").is_some());
        assert!(parse_naive("2026-12-17 10:08:48").is_some());
        assert!(parse_naive("").is_none());
        assert!(parse_naive("not-a-date").is_none());
    }

    #[test]
    fn compares_chronologically() {
        assert_eq!(
            cmp_iso("2026-12-11T16:31:13.800Z", "2026-12-12T22:33:37.458653"),
            std::cmp::Ordering::Less
        );
        assert_eq!(
            cmp_iso("2026-12-12T22:33:37.458653", "2026-12-11T16:31:13.800Z"),
            std::cmp::Ordering::Greater
        );
    }

    #[test]
    fn formats_like_flutter() {
        let dt = parse_naive("2026-12-17T10:08:48.933633").unwrap();
        assert_eq!(format_flutter(dt, false), "2026-12-17T10:08:48.933633");
        let utc = parse_naive("2026-12-11T16:31:13.800Z").unwrap();
        assert_eq!(format_flutter(utc, true), "2026-12-11T16:31:13.800Z");
        let whole = parse_naive("2026-12-17T10:08:48").unwrap();
        assert_eq!(format_flutter(whole, false), "2026-12-17T10:08:48.000");
        assert_eq!(format_flutter(whole, true), "2026-12-17T10:08:48.000Z");
        let one_micro = parse_naive("2026-12-17T10:08:48.000001").unwrap();
        assert_eq!(
            format_flutter(one_micro, false),
            "2026-12-17T10:08:48.000001"
        );
    }
}
