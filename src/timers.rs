//! When each timer elapsed last and does next. The manager keeps it in a file, so
//! that a time that passed while the PC was off is seen.
use crate::calendar::Calendar;
use crate::unit::Unit;
use crate::win::{local_time, utc_ms};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Times {
    /// The expression these are of.
    pub when: String,
    pub last: Option<u64>,
    pub next: Option<u64>,
}

pub type Timers = BTreeMap<String, Times>;

/// The first time after `ms`, in milliseconds since 1970.
pub fn next_after(calendar: &Calendar, ms: u64) -> Option<u64> {
    let mut from = local_time(ms);
    // An hour that a clock change repeats or skips can give a time that is past.
    for _ in 0..5 {
        let at = calendar.next(from)?;
        let utc = utc_ms(at);
        if utc > ms {
            return Some(utc);
        }
        from = at;
    }
    None
}

fn following(unit: &Unit, when: &str, ms: u64, chance: u64) -> Option<u64> {
    let delay = unit.timer.randomized_delay_sec as u64 * 1000;
    next_after(&Calendar::parse(when).ok()?, ms).map(|n| n + chance.checked_rem(delay).unwrap_or(0))
}

/// Brings the times to the units there are. `starting` is whether the manager has
/// just started, where a timer that is not persistent forgets a time it missed.
pub fn adopt<'a>(timers: &mut Timers, units: impl Iterator<Item = &'a Unit>, now: u64, starting: bool, chance: u64) {
    let mut kept = Timers::new();
    for unit in units {
        let Some(when) = &unit.start_at else { continue };
        let old = timers.remove(&unit.name).filter(|t| t.when == *when);
        let last = old.as_ref().and_then(|t| t.last);
        let next = match old {
            Some(old) if unit.timer.persistent || !starting => old.next,
            _ => following(unit, when, now, chance),
        };
        kept.insert(unit.name.clone(), Times { when: when.clone(), last, next });
    }
    *timers = kept;
}

/// The timers that elapsed, whose next times are set.
pub fn elapsed<'a>(timers: &mut Timers, unit_of: impl Fn(&str) -> Option<&'a Unit>, now: u64, chance: u64) -> Vec<String> {
    let mut due = Vec::new();
    for (name, times) in timers.iter_mut() {
        if times.next.is_some_and(|n| n <= now) {
            times.last = Some(now);
            times.next = unit_of(name).and_then(|u| following(u, &times.when, now, chance));
            due.push(name.clone());
        }
    }
    due
}

#[cfg(test)]
mod tests {
    use super::*;
    const DAY: u64 = 86_400_000;
    const NOW: u64 = 1_798_365_600_000;

    fn unit(persistent: bool) -> Unit {
        let mut unit = Unit::example("job", &[]);
        unit.start_at = Some("daily".into());
        unit.timer.persistent = persistent;
        unit
    }

    #[test]
    fn a_new_timer_waits_for_its_time_and_then_elapses_once() {
        let unit = unit(true);
        let mut timers = Timers::new();
        adopt(&mut timers, [&unit].into_iter(), NOW, true, 0);
        let next = timers["job"].next.unwrap();
        assert!(next > NOW && next <= NOW + DAY + 3_600_000);
        assert!(elapsed(&mut timers, |_| Some(&unit), next - 1, 0).is_empty());
        assert_eq!(elapsed(&mut timers, |_| Some(&unit), next, 0), ["job"]);
        assert!(elapsed(&mut timers, |_| Some(&unit), next + 1, 0).is_empty());
        assert_eq!(timers["job"].last, Some(next));
    }

    #[test]
    fn only_a_persistent_timer_makes_up_for_a_missed_time() {
        for persistent in [true, false] {
            let unit = unit(persistent);
            let mut timers = Timers::new();
            adopt(&mut timers, [&unit].into_iter(), NOW, true, 0);
            // The PC is off for three days.
            let later = NOW + 3 * DAY;
            adopt(&mut timers, [&unit].into_iter(), later, true, 0);
            assert_eq!(elapsed(&mut timers, |_| Some(&unit), later, 0).len(), usize::from(persistent));
        }
    }

    #[test]
    fn local_time_and_back() {
        assert_eq!(utc_ms(local_time(NOW)), NOW);
    }
}
