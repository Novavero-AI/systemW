//! The times `journalctl --since` and `--until` take, as systemd.time(7) writes
//! them: `2026-12-29 10:00`, `10:00`, `today`, `yesterday`, `now`, `1 hour ago`,
//! `-1h`.
use crate::calendar::Civil;
use crate::{win, Result};

const DAY_MS: u64 = 86_400_000;

/// The milliseconds of a span such as `45s`, `1h 30min` or `2 days`.
fn span(text: &str) -> Option<u64> {
    let mut total: u64 = 0;
    let mut rest = text.trim();
    if rest.is_empty() {
        return None;
    }
    while !rest.is_empty() {
        let digits = rest.find(|c: char| !c.is_ascii_digit())?;
        let number: u64 = rest[..digits].parse().ok()?;
        rest = rest[digits..].trim_start();
        let letters = rest.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(rest.len());
        let unit = match &rest[..letters] {
            "s" | "sec" | "second" | "seconds" => 1_000,
            "m" | "min" | "minute" | "minutes" => 60_000,
            "h" | "hr" | "hour" | "hours" => 3_600_000,
            "d" | "day" | "days" => DAY_MS,
            "w" | "week" | "weeks" => 7 * DAY_MS,
            _ => return None,
        };
        total = total.checked_add(number.checked_mul(unit)?)?;
        rest = rest[letters..].trim_start();
    }
    Some(total)
}

fn numbers<const N: usize>(text: &str, between: char) -> Option<[u32; N]> {
    let parts: Vec<u32> = text.split(between)
        .map(|p| p.bytes().all(|b| b.is_ascii_digit()).then(|| p.parse().ok()).flatten())
        .collect::<Option<_>>()?;
    parts.try_into().ok()
}

fn clock(text: &str) -> Option<(u32, u32, u32)> {
    let (hour, minute, second) = match numbers::<3>(text, ':') {
        Some([h, m, s]) => (h, m, s),
        None => numbers::<2>(text, ':').map(|[h, m]| (h, m, 0))?,
    };
    (hour < 24 && minute < 60 && second < 60).then_some((hour, minute, second))
}

fn date(text: &str) -> Option<(i64, u32, u32)> {
    let [year, month, day] = numbers::<3>(text, '-')?;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 => 28 + u32::from(leap),
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    ((1970..=9999).contains(&year) && (1..=days).contains(&day)).then_some((year as i64, month, day))
}

/// The local time that a text means, where it is not one counted from now.
fn civil(text: &str, now: Civil, yesterday: Civil) -> Option<Civil> {
    let midnight = |c: Civil| Civil { hour: 0, minute: 0, second: 0, ..c };
    match text {
        "today" => return Some(midnight(now)),
        "yesterday" => return Some(midnight(yesterday)),
        _ => {}
    }
    let (day, time) = match text.split_once([' ', 'T']) {
        Some((day, time)) => (Some(day), Some(time.trim())),
        None if text.contains(':') => (None, Some(text)),
        None => (Some(text), None),
    };
    let (year, month, day) = day.map_or(Some((now.year, now.month, now.day)), date)?;
    let (hour, minute, second) = time.map_or(Some((0, 0, 0)), clock)?;
    Some(Civil { year, month, day, hour, minute, second })
}

/// Milliseconds since 1970, UTC.
pub fn parse(text: &str, now: u64) -> Result<u64> {
    let text = text.trim();
    if text == "now" {
        return Ok(now);
    }
    if let Some(ms) = text.strip_suffix("ago").or_else(|| text.strip_prefix('-')).and_then(span) {
        return Ok(now.saturating_sub(ms));
    }
    let today = win::local_time(now);
    // Noon of today less a day is yesterday, also where a day has 23 or 25 hours.
    let yesterday = win::local_time(win::utc_ms(Civil { hour: 12, minute: 0, second: 0, ..today }) - DAY_MS);
    civil(text, today, yesterday).map(win::utc_ms)
        .ok_or(format!("'{text}' is not a time such as '2026-12-29 10:00', 10:00, today, yesterday, '1 hour ago' or -1h"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(year: i64, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> Civil {
        Civil { year, month, day, hour, minute, second }
    }

    #[test]
    fn spans_count_back_from_now() {
        let now = 1_000_000_000_000;
        for (text, back) in [("-1h", 3_600_000), ("1 hour ago", 3_600_000), ("1h 30min ago", 5_400_000), ("-45s", 45_000), ("2 days ago", 2 * DAY_MS), ("now", 0)] {
            assert_eq!(parse(text, now).unwrap(), now - back, "{text}");
        }
    }

    #[test]
    fn dates_and_times_are_local() {
        let (now, before) = (at(2026, 1, 1, 15, 4, 5), at(2025, 12, 31, 12, 0, 0));
        let read = |text| civil(text, now, before);
        assert_eq!(read("today"), Some(at(2026, 1, 1, 0, 0, 0)));
        assert_eq!(read("yesterday"), Some(at(2025, 12, 31, 0, 0, 0)));
        assert_eq!(read("09:30"), Some(at(2026, 1, 1, 9, 30, 0)));
        assert_eq!(read("2025-02-28"), Some(at(2025, 2, 28, 0, 0, 0)));
        assert_eq!(read("2024-02-29 23:59:58"), Some(at(2024, 2, 29, 23, 59, 58)));
    }

    #[test]
    fn refuses_what_is_no_time() {
        for text in ["", "1h", "soon", "-1x", "- 5", "2025-02-29", "2025-13-01", "24:00", "10", "+5:00", "2025-01-01 noon"] {
            assert!(parse(text, 1_000_000_000_000).is_err(), "{text}");
        }
    }
}
