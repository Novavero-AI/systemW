//! The service that starts services at their times, starts those at boot that wait
//! for another without requiring it, and stops one that is bound to another that
//! stopped. The SCM does the rest, so nothing else depends on this running.
use systemw::logfile::Log;
use systemw::scm::Scm;
use systemw::svc::{self, Stop};
use systemw::timers::{self, Timers};
use systemw::unit::{scm_name, Kind, Manifest, Unit};
use systemw::{paths, plan, win, Result};
use std::sync::Arc;
use std::time::SystemTime;
use windows_sys::Win32::System::Services::{SERVICE_RUNNING, SERVICE_STOPPED};

const TICK_MS: u32 = 1000;

struct Manager {
    log: Arc<Log>,
    manifest: Manifest,
    read_at: Option<SystemTime>,
    timers: Timers,
}

fn chance() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new().build_hasher().finish()
}

impl Manager {
    fn save(&self) {
        let text = serde_json::to_string_pretty(&self.timers).unwrap_or_default();
        if let Err(why) = paths::write_whole(&paths::timers(), &text) {
            self.log.write("host", &why);
        }
    }

    /// Reads the manifest where a switch replaced it.
    fn reload(&mut self, starting: bool) {
        let changed = std::fs::metadata(paths::active()).and_then(|m| m.modified()).ok();
        if changed.is_none() || changed == self.read_at {
            return;
        }
        match Manifest::read(&paths::active()) {
            Ok(manifest) => {
                self.read_at = changed;
                self.manifest = manifest;
                let units = self.manifest.services.values().map(|e| &e.unit);
                timers::adopt(&mut self.timers, units, win::now_ms(), starting, chance());
                self.save();
                self.log.write("host", &format!("{} services, {} timers", self.manifest.services.len(), self.timers.len()));
            }
            Err(why) => self.log.write("host", &why),
        }
    }

    fn unit(&self, name: &str) -> Option<&Unit> {
        self.manifest.services.get(name).map(|e| &e.unit)
    }

    fn run_timers(&mut self, scm: &Scm) {
        let mut timers = std::mem::take(&mut self.timers);
        let due = timers::elapsed(&mut timers, |n| self.unit(n), win::now_ms(), chance());
        self.timers = timers;
        if due.is_empty() {
            return;
        }
        // Before the start, so that a manager that ends here does not start it twice.
        self.save();
        for name in due {
            let wants = self.unit(&name).map(|u| u.wants.clone()).unwrap_or_default();
            for wanted in wants.iter().filter(|w| self.unit(w).is_some()).chain([&name]) {
                self.log.write("host", &match scm.begin(&scm_name(wanted), &[]) {
                    Ok(true) => format!("the timer of {name} started {wanted}"),
                    Ok(false) => format!("the timer of {name} elapsed, and {wanted} was running"),
                    Err(why) => format!("the timer of {name}: {why}"),
                });
            }
        }
    }

    fn stop_unbound(&self, scm: &Scm) {
        for entry in self.manifest.services.values() {
            let name = scm_name(&entry.unit.name);
            for target in &entry.unit.binds_to {
                let target = target.strip_prefix("windows:").map_or_else(|| scm_name(target), str::to_owned);
                let state = |n: &str| scm.status(n).map(|s| s.state);
                if state(&target) == Ok(SERVICE_STOPPED) && state(&name) == Ok(SERVICE_RUNNING) {
                    let done = scm.stop(&name).map_or_else(|e| e, |_| format!("stopped {name}, since {target} stopped"));
                    self.log.write("host", &done);
                }
            }
        }
    }
}

/// Starts what waits for another service without requiring it, in order.
fn start_the_soft(manifest: &Manifest, log: &Log) -> Result<()> {
    let scm = Scm::open(false)?;
    for name in plan::start_order(manifest)? {
        let unit = &manifest.services[&name].unit;
        if manifest.starts_at_boot(&name) || unit.start_at.is_some() {
            // Windows starts it, and what comes after it waits.
            if unit.start_at.is_none() && manifest.services.values().any(|e| e.unit.after.contains(&name)) {
                let _ = scm.start(&scm_name(&name), unit.kind == Kind::Oneshot && unit.remain_after_exit);
            }
            continue;
        }
        log.write("host", &match scm.start(&scm_name(&name), unit.kind == Kind::Oneshot) {
            Ok(()) => format!("started {name} after boot"),
            Err(why) => format!("starting {name} after boot: {why}"),
        });
    }
    Ok(())
}

fn work(stop: &Stop) -> Result<()> {
    let scm = Scm::open(false)?;
    let log = Arc::new(Log::new(&paths::log(paths::MANAGER_LOG)));
    let timers = match std::fs::read_to_string(paths::timers()) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_else(|why| {
            log.write("host", &format!("the times of the timers cannot be read, so none that was missed is made up for: {why}"));
            Timers::new()
        }),
        Err(_) => Timers::new(),
    };
    let mut manager = Manager { log: log.clone(), manifest: Manifest::default(), read_at: None, timers };
    let booted = win::first_since_boot();
    log.write("host", if booted { "started with Windows" } else { "started" });
    manager.reload(true);
    svc::running();
    if booted && paths::journal().exists() {
        log.write("host", "a switch was cut off; going back to the generation before it");
        if let Err(why) = scm.begin("systemw-activate", &["--recover".into()]) {
            log.write("host", &why);
        }
    } else if booted {
        let (manifest, log) = (manager.manifest.clone(), log.clone());
        std::thread::spawn(move || {
            if let Err(why) = start_the_soft(&manifest, &log) {
                log.write("host", &why);
            }
        });
    }
    while !stop.wait(TICK_MS) {
        // A switch starts and stops services itself.
        if paths::journal().exists() {
            continue;
        }
        manager.reload(false);
        manager.run_timers(&scm);
        manager.stop_unbound(&scm);
    }
    log.write("host", "stopped");
    Ok(())
}

fn main() {
    let done = svc::run(true, |_, stop| match work(stop) {
        Ok(()) => 0,
        Err(why) => {
            Log::new(&paths::log(paths::MANAGER_LOG)).write("host", &why);
            1
        }
    });
    if let Err(why) = done {
        eprintln!("systemw-manager: {why}");
        std::process::exit(1);
    }
}
