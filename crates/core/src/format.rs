//! German-locale formatting helpers — ported from `lib/ui/format.dart`.
//!
//! All expected outputs in the tests were captured from the Dart oracle
//! (which uses `intl`'s `NumberFormat.compact(locale: 'de')` and
//! `DateFormat`), so the Rust formatting matches the Flutter app exactly.

use chrono::NaiveDateTime;

/// Non-breaking space used by `intl`'s compact format before the suffix.
const NBSP: char = '\u{00A0}';
/// En dash used for null dates.
const DASH: &str = "\u{2013}";

fn round_sig(value: f64, sig: i32) -> f64 {
    if value == 0.0 {
        return 0.0;
    }
    let digits = value.abs().log10().floor() as i32;
    let factor = 10f64.powi(sig - 1 - digits);
    (value * factor).round() / factor
}

/// Format a compacted value with a German decimal comma, trimming trailing
/// zeros (e.g. `1.0` -> "1", `1.23` -> "1,23", `12.3` -> "12,3").
fn format_de_decimal(value: f64) -> String {
    if value == 0.0 {
        return "0".to_string();
    }
    let digits = value.abs().log10().floor() as i32;
    let decimals = (2 - digits).max(0) as usize;
    let s = format!("{:.*}", decimals, value);
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    let trimmed = if trimmed.is_empty() { "0" } else { trimmed };
    trimmed.replace('.', ",")
}

/// German compact count (`NumberFormat.compact(locale: 'de')`): plain integer
/// below one million, then `Mio.`/`Mrd.`/`Bio.` with up to three significant
/// digits, a decimal comma and a non-breaking space before the suffix.
pub fn format_count(n: Option<u64>) -> String {
    let Some(n) = n else {
        return String::new();
    };
    if n < 1_000_000 {
        return n.to_string();
    }
    const MAGNITUDES: &[(f64, &str)] = &[
        (1e6, "Mio."),
        (1e9, "Mrd."),
        (1e12, "Bio."),
        (1e15, "Bio."),
    ];
    let mut idx = 0;
    for (i, (div, _)) in MAGNITUDES.iter().enumerate() {
        if (n as f64) >= *div {
            idx = i;
        }
    }
    let mut value = round_sig(n as f64 / MAGNITUDES[idx].0, 3);
    // Rounding can push the value to 1000 of the current unit; promote.
    while value >= 1000.0 && idx + 1 < MAGNITUDES.len() {
        idx += 1;
        value = round_sig(n as f64 / MAGNITUDES[idx].0, 3);
    }
    format!("{}{}{}", format_de_decimal(value), NBSP, MAGNITUDES[idx].1)
}

/// Byte size with B/KB/MB/GB; whole bytes for B, one decimal otherwise.
/// Uses a plain space and `.` decimal separator (Dart `toStringAsFixed`).
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0usize;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    let decimals = if unit == 0 { 0 } else { 1 };
    // Match Dart's toStringAsFixed (round half away from zero).
    let factor = 10f64.powi(decimals as i32);
    let rounded = ((value * factor) + 0.5).floor() / factor;
    format!("{:.*} {}", decimals, rounded, UNITS[unit])
}

/// `110200` -> `11.2.0`, `11507` -> `1.15.7`. Shorter strings pass through.
pub fn format_interface(interface: u32) -> String {
    let s = interface.to_string();
    if s.len() < 5 {
        return s;
    }
    let major: u32 = s[..s.len() - 4].parse().unwrap_or(0);
    let minor: u32 = s[s.len() - 4..s.len() - 2].parse().unwrap_or(0);
    let patch: u32 = s[s.len() - 2..].parse().unwrap_or(0);
    format!("{}.{}.{}", major, minor, patch)
}

/// `dd.MM.yyyy` in local time; en dash when absent.
pub fn format_date(d: Option<NaiveDateTime>) -> String {
    match d {
        None => DASH.to_string(),
        Some(dt) => dt.format("%d.%m.%Y").to_string(),
    }
}

/// `dd.MM.yyyy HH:mm` in local time; en dash when absent.
pub fn format_date_time(d: Option<NaiveDateTime>) -> String {
    match d {
        None => DASH.to_string(),
        Some(dt) => dt.format("%d.%m.%Y %H:%M").to_string(),
    }
}

/// Relative time ("gerade eben", "vor N Min.", "vor N Std.", "vor N Tag(en)"),
/// falling back to the date after 30 days. `now` is injectable for tests.
pub fn format_relative(d: Option<NaiveDateTime>, now: NaiveDateTime) -> String {
    let Some(d) = d else {
        return DASH.to_string();
    };
    let diff = now - d;
    let minutes = diff.num_minutes();
    if minutes < 1 {
        return "gerade eben".to_string();
    }
    if minutes < 60 {
        return format!("vor {} Min.", minutes);
    }
    let hours = diff.num_hours();
    if hours < 24 {
        return format!("vor {} Std.", hours);
    }
    let days = diff.num_days();
    if days < 30 {
        return if days == 1 {
            "vor 1 Tag".to_string()
        } else {
            format!("vor {} Tagen", days)
        };
    }
    format_date(Some(d))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn dt(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(y, mo, d)
            .unwrap()
            .and_hms_opt(h, mi, s)
            .unwrap()
    }

    #[test]
    fn count_matches_oracle() {
        // Values captured from the Dart intl oracle.
        assert_eq!(format_count(None), "");
        assert_eq!(format_count(Some(0)), "0");
        assert_eq!(format_count(Some(999)), "999");
        assert_eq!(format_count(Some(1000)), "1000");
        assert_eq!(format_count(Some(1500)), "1500");
        assert_eq!(format_count(Some(12345)), "12345");
        assert_eq!(format_count(Some(999999)), "999999");
        assert_eq!(format_count(Some(1000000)), format!("1{}Mio.", NBSP));
        assert_eq!(format_count(Some(1000001)), format!("1{}Mio.", NBSP));
        assert_eq!(format_count(Some(1100000)), format!("1,1{}Mio.", NBSP));
        assert_eq!(format_count(Some(1234567)), format!("1,23{}Mio.", NBSP));
        assert_eq!(format_count(Some(1999999)), format!("2{}Mio.", NBSP));
        assert_eq!(format_count(Some(12345678)), format!("12,3{}Mio.", NBSP));
        assert_eq!(format_count(Some(123456789)), format!("123{}Mio.", NBSP));
        assert_eq!(format_count(Some(999999999)), format!("1{}Mrd.", NBSP));
        assert_eq!(format_count(Some(1000000000)), format!("1{}Mrd.", NBSP));
        assert_eq!(format_count(Some(1234567890)), format!("1,23{}Mrd.", NBSP));
        assert_eq!(format_count(Some(2500000000)), format!("2,5{}Mrd.", NBSP));
        assert_eq!(format_count(Some(999999999999)), format!("1{}Bio.", NBSP));
        assert_eq!(format_count(Some(1000000000000)), format!("1{}Bio.", NBSP));
    }

    #[test]
    fn bytes_match_oracle() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(1), "1 B");
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1023), "1023 B");
        assert_eq!(format_bytes(1024), "1.0 KB");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_bytes(1048576), "1.0 MB");
        assert_eq!(format_bytes(1073741824), "1.0 GB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
    }

    #[test]
    fn interface_matches_oracle() {
        assert_eq!(format_interface(1), "1");
        assert_eq!(format_interface(1234), "1234");
        assert_eq!(format_interface(11507), "1.15.7");
        assert_eq!(format_interface(50504), "5.5.4");
        assert_eq!(format_interface(110200), "11.2.0");
        assert_eq!(format_interface(120105), "12.1.5");
        assert_eq!(format_interface(10000), "1.0.0");
    }

    #[test]
    fn date_and_datetime_match_oracle() {
        // Oracle: UTC 2026-12-16 14:05:30 -> local 15:05 (UTC+1).
        let local = dt(2026, 12, 16, 15, 5, 30);
        assert_eq!(format_date(Some(local)), "16.12.2026");
        assert_eq!(format_date_time(Some(local)), "16.12.2026 15:05");
        assert_eq!(format_date(None), DASH);
        assert_eq!(format_date_time(None), DASH);
    }

    #[test]
    fn relative_matches_oracle() {
        // Oracle ran on 2026-12-22; use the same reference date.
        let now = dt(2026, 12, 22, 12, 0, 0);
        assert_eq!(format_relative(Some(now), now), "gerade eben");
        assert_eq!(
            format_relative(Some(now - chrono::Duration::seconds(30)), now),
            "gerade eben"
        );
        assert_eq!(
            format_relative(Some(now - chrono::Duration::minutes(5)), now),
            "vor 5 Min."
        );
        assert_eq!(
            format_relative(Some(now - chrono::Duration::minutes(59)), now),
            "vor 59 Min."
        );
        assert_eq!(
            format_relative(Some(now - chrono::Duration::hours(1)), now),
            "vor 1 Std."
        );
        assert_eq!(
            format_relative(Some(now - chrono::Duration::hours(23)), now),
            "vor 23 Std."
        );
        assert_eq!(
            format_relative(Some(now - chrono::Duration::days(1)), now),
            "vor 1 Tag"
        );
        assert_eq!(
            format_relative(Some(now - chrono::Duration::days(5)), now),
            "vor 5 Tagen"
        );
        assert_eq!(
            format_relative(Some(now - chrono::Duration::days(29)), now),
            "vor 29 Tagen"
        );
        assert_eq!(
            format_relative(Some(now - chrono::Duration::days(30)), now),
            "22.11.2026"
        );
        assert_eq!(
            format_relative(Some(now - chrono::Duration::days(40)), now),
            "12.11.2026"
        );
        assert_eq!(format_relative(None, now), DASH);
    }
}
