//! UTC timestamps for lap file names, without a date/time dependency.
//! Format matches the JS version: `2026-11-29T15-46-00`.

use std::time::{SystemTime, UNIX_EPOCH};

pub fn now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format_unix(secs)
}

pub fn format_unix(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}-{:02}-{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// Days since 1970-01-01 -> (year, month, day). Howard Hinnant's `civil_from_days`.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_timestamps() {
        assert_eq!(format_unix(0), "1970-01-01T00-00-00");
        assert_eq!(format_unix(1_700_000_000), "2023-11-14T22-13-20");
        assert_eq!(format_unix(951_782_400), "2000-02-29T00-00-00"); // leap day
        assert_eq!(format_unix(951_868_800), "2000-03-01T00-00-00");
        assert_eq!(format_unix(86_399), "1970-01-01T23-59-59");
    }

    #[test]
    fn now_has_the_expected_shape() {
        let s = now();
        assert_eq!(s.len(), 19);
        assert_eq!(&s[10..11], "T");
    }
}
