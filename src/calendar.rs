//! When a timer elapses: the calendar expressions of systemd.time(7), in local
//! time: `daily`, `Mon..Fri 09:00`, `*-*-01 03:00`, `*:0/15`.
use crate::Result;

/// A local time. Ordered as time is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Civil {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

/// Days since 1970-01-01.
fn day_number(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let of_year = (153 * ((month as i64 + 9) % 12) + 2) / 5 + day as i64 - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

fn date_of(number: i64) -> (i64, u32, u32) {
    let shifted = number + 719_468;
    let era = shifted.div_euclid(146_097);
    let of_era = shifted.rem_euclid(146_097);
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let shifted_month = (5 * of_year + 2) / 153;
    let day = (of_year - (153 * shifted_month + 2) / 5 + 1) as u32;
    let month = if shifted_month < 10 { shifted_month + 3 } else { shifted_month - 9 } as u32;
    (era * 400 + year + i64::from(month <= 2), month, day)
}

#[derive(Clone, Debug, PartialEq)]
struct Field(Vec<(u32, u32, u32)>);

impl Field {
    fn parse(text: &str, low: u32, high: u32) -> Result<Field> {
        let bad = || format!("'{text}' is not a value between {low} and {high}, a list, a range a..b or a step a/n");
        let number = |t: &str| t.parse::<u32>().ok().filter(|n| (low..=high).contains(n)).ok_or_else(bad);
        let part = |part: &str| -> Result<(u32, u32, u32)> {
            let (range, step) = match part.split_once('/') {
                Some((range, step)) => (range, Some(step.parse::<u32>().ok().filter(|s| *s > 0).ok_or_else(bad)?)),
                None => (part, None),
            };
            let (from, to) = match range.split_once("..") {
                _ if range == "*" => (low, high),
                Some((a, b)) => (number(a)?, number(b)?),
                // a/n is every nth from a on.
                None => (number(range)?, if step.is_some() { high } else { number(range)? }),
            };
            if from > to { Err(bad()) } else { Ok((from, to, step.unwrap_or(1))) }
        };
        text.split(',').map(part).collect::<Result<_>>().map(Field)
    }

    fn has(&self, n: u32) -> bool {
        self.0.iter().any(|(from, to, step)| (*from..=*to).contains(&n) && (n - from) % step == 0)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Calendar {
    /// Monday first.
    weekdays: [bool; 7],
    year: Field,
    month: Field,
    day: Field,
    hour: Field,
    minute: Field,
    second: Field,
}

const WEEKDAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
/// Longer than any gap between two days that match, such as two February 29ths.
const LONGEST_GAP_DAYS: i64 = 366 * 41;

fn weekdays(text: &str) -> Option<[bool; 7]> {
    let one = |t: &str| {
        let t = t.to_ascii_lowercase();
        WEEKDAYS.iter().position(|d| t.len() >= 3 && ["mon", "tues", "wednes", "thurs", "fri", "satur", "sun"].iter()
            .zip(WEEKDAYS).any(|(stem, short)| short == *d && (t == short || t == format!("{stem}day"))))
    };
    let mut days = [false; 7];
    for part in text.trim_end_matches(',').split(',') {
        let (from, to) = match part.split_once("..") {
            Some((a, b)) => (one(a)?, one(b)?),
            None => (one(part)?, one(part)?),
        };
        let mut day = from;
        loop {
            days[day] = true;
            if day == to {
                break;
            }
            day = (day + 1) % 7;
        }
    }
    Some(days)
}

impl Calendar {
    pub fn parse(text: &str) -> Result<Calendar> {
        let full = match text.trim() {
            "minutely" => "*-*-* *:*:00",
            "hourly" => "*-*-* *:00:00",
            "daily" => "*-*-* 00:00:00",
            "weekly" => "Mon *-*-* 00:00:00",
            "monthly" => "*-*-01 00:00:00",
            "yearly" | "annually" => "*-01-01 00:00:00",
            other => other,
        };
        let mut words: Vec<&str> = full.split_whitespace().collect();
        let refuse = |why: String| format!("the calendar expression '{text}' cannot be read: {why}");
        if words.is_empty() {
            return Err(refuse("it is empty".into()));
        }
        let days = weekdays(words[0]);
        if days.is_some() {
            words.remove(0);
        }
        let (mut date, mut time) = (["*"; 3], ["00"; 3]);
        for word in words {
            if word.contains(':') {
                let parts: Vec<&str> = word.split(':').collect();
                if parts.len() > 3 {
                    return Err(refuse(format!("'{word}' is not a time")));
                }
                time[..parts.len()].copy_from_slice(&parts);
            } else if word.contains('-') {
                let parts: Vec<&str> = word.split('-').collect();
                match parts.len() {
                    3 => date.copy_from_slice(&parts),
                    2 => date[1..].copy_from_slice(&parts),
                    _ => return Err(refuse(format!("'{word}' is not a date"))),
                }
            } else {
                return Err(refuse(format!("'{word}' is not a weekday, a date or a time")));
            }
        }
        let field = |t, low, high| Field::parse(t, low, high).map_err(refuse);
        Ok(Calendar {
            weekdays: days.unwrap_or([true; 7]),
            year: field(date[0], 1970, 2200)?, month: field(date[1], 1, 12)?, day: field(date[2], 1, 31)?,
            hour: field(time[0], 0, 23)?, minute: field(time[1], 0, 59)?, second: field(time[2], 0, 59)?,
        })
    }

    /// The first time that matches after `now`.
    pub fn next(&self, now: Civil) -> Option<Civil> {
        let today = day_number(now.year, now.month, now.day);
        for number in today..today + LONGEST_GAP_DAYS {
            let (year, month, day) = date_of(number);
            // 1970-01-01 was a Thursday.
            let weekday = (number + 3).rem_euclid(7) as usize;
            if !(self.weekdays[weekday] && self.month.has(month) && self.day.has(day) && self.year.has(year.max(0) as u32)) {
                continue;
            }
            for hour in (0..24).filter(|h| self.hour.has(*h)) {
                for minute in (0..60).filter(|m| self.minute.has(*m)) {
                    for second in (0..60).filter(|s| self.second.has(*s)) {
                        let at = Civil { year, month, day, hour, minute, second };
                        if at > now {
                            return Some(at);
                        }
                    }
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn next(expression: &str, now: &str) -> String {
        let n: Vec<u32> = now.split(['-', ' ', ':']).map(|p| p.parse().unwrap()).collect();
        let now = Civil { year: n[0] as i64, month: n[1], day: n[2], hour: n[3], minute: n[4], second: n[5] };
        Calendar::parse(expression).unwrap().next(now).map_or("never".into(), |c| {
            format!("{}-{:02}-{:02} {:02}:{:02}:{:02}", c.year, c.month, c.day, c.hour, c.minute, c.second)
        })
    }

    #[test]
    fn finds_the_next_time() {
        // 2026-12-27 is a Sunday.
        let now = "2026-12-27 10:07:30";
        for (expression, expected) in [
            ("daily", "2026-12-28 00:00:00"), ("hourly", "2026-12-27 11:00:00"),
            ("minutely", "2026-12-27 10:08:00"), ("weekly", "2026-12-28 00:00:00"),
            ("monthly", "2027-01-01 00:00:00"), ("yearly", "2027-01-01 00:00:00"),
            ("Mon..Fri 09:00", "2026-12-28 09:00:00"), ("Sat,Sun 10:07:31", "2026-12-27 10:07:31"),
            ("Sunday 10:00", "2027-01-03 10:00:00"), ("Fri..Mon 03:00", "2026-12-28 03:00:00"),
            ("*:0/15", "2026-12-27 10:15:00"), ("*-*-01 03:00", "2027-01-01 03:00:00"),
            ("02-29", "2028-02-29 00:00:00"), ("*:*:0/20", "2026-12-27 10:07:40"),
            ("2020-01-01 00:00", "never"),
        ] {
            assert_eq!(next(expression, now), expected, "{expression}");
        }
    }

    #[test]
    fn a_time_that_matches_now_is_not_next() {
        assert_eq!(next("daily", "2026-12-31 00:00:00"), "2027-01-01 00:00:00");
    }

    #[test]
    fn refuses_what_it_cannot_read() {
        for bad in ["", "sometimes", "25:00", "*-13-01", "Mon..Foo", "*:0/0", "1:2:3:4"] {
            assert!(Calendar::parse(bad).is_err(), "{bad}");
        }
    }
}
