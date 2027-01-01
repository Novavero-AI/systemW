//! Shows and controls the services systemw registered.
use systemw::scm::{self, Scm};
use systemw::timers::Timers;
use systemw::unit::{scm_name, Kind, Unit};
use systemw::win::local_time;
use systemw::{logfile, paths, Result};
use windows_sys::Win32::Foundation::ERROR_SERVICE_NEVER_STARTED;
use windows_sys::Win32::System::Services::{SERVICE_RUNNING, SERVICE_START_PENDING, SERVICE_STOP_PENDING};

const USAGE: &str = "usage:
  systemctl [list-units]
  systemctl status NAME...
  systemctl start | stop | restart NAME...
  systemctl is-active NAME...
  systemctl cat NAME...
  systemctl list-timers
  systemctl list-dependencies NAME
NAME is the name in the configuration, with or without .service.
status and is-active exit with 0 where all are active, with 3 where one is not,
and with 4 where there is no such service.";

/// What systemctl exits with where a service is not active, and where there is none.
const NOT_ACTIVE: i32 = 3;
const NO_SUCH_UNIT: i32 = 4;

fn unit_text(service: &str) -> Result<String> {
    let file = scm::marker(service).ok_or(format!("{service} is not a service of systemw's"))?;
    std::fs::read_to_string(&file).map_err(|e| format!("reading {file}: {e}"))
}

fn list(scm: &Scm) -> Result<()> {
    println!("{:<24} {:<10} {:>7}  DESCRIPTION", "NAME", "STATE", "PID");
    for service in scm::ours(scm)?.keys() {
        let status = scm.status(service)?;
        let about = unit_text(service).ok().and_then(|t| serde_json::from_str::<Unit>(&t).ok()).map_or(String::new(), |u| u.description);
        let pid = if status.pid == 0 { "-".into() } else { status.pid.to_string() };
        println!("{:<24} {:<10} {pid:>7}  {about}", service.strip_prefix("nix-").unwrap_or(service), status.word());
    }
    Ok(())
}

/// The exit status that systemctl gives for a service.
fn exit_of(scm: &Scm, name: &str) -> Result<i32> {
    let service = scm_name(name);
    if scm::marker(&service).is_none() {
        return Ok(NO_SUCH_UNIT);
    }
    Ok(if scm.status(&service)?.state == SERVICE_RUNNING { 0 } else { NOT_ACTIVE })
}

/// Shows whether each service is active, in the words of systemd.
fn is_active(scm: &Scm, names: &[&str]) -> Result<i32> {
    let mut exit = 0;
    for name in names {
        exit = exit.max(exit_of(scm, name)?);
        let service = scm_name(name);
        println!("{}", if scm::marker(&service).is_none() { "unknown" } else {
            let status = scm.status(&service)?;
            match status.state {
                SERVICE_RUNNING => "active",
                SERVICE_START_PENDING => "activating",
                SERVICE_STOP_PENDING => "deactivating",
                _ if status.reason().is_some() && status.exit != ERROR_SERVICE_NEVER_STARTED => "failed",
                _ => "inactive",
            }
        });
    }
    Ok(exit)
}

/// Whether a service starts with Windows is what the configuration says, and an
/// answer that names the place is worth more than a change the next switch undoes.
fn declared(verb: &str, names: &[&str]) -> String {
    let name = names.first().copied().unwrap_or("NAME");
    format!(
        "{verb} changes nothing here: the configuration says which services there are.\nSet windows.services.{name}.enable = {}; or the enable of its own module in\n{}, and run novaos-rebuild switch",
        verb == "enable", paths::configuration().display()
    )
}

fn status(scm: &Scm, name: &str) -> Result<()> {
    let service = scm_name(name);
    let unit: Unit = serde_json::from_str(&unit_text(&service)?).map_err(|e| e.to_string())?;
    let status = scm.status(&service)?;
    println!("{name} - {}", unit.description);
    println!("  state     {}{}", status.word(), status.reason().map_or(String::new(), |r| format!(" ({r})")));
    if status.pid != 0 {
        println!("  host pid  {}", status.pid);
    }
    println!("  service   {service}");
    println!("  program   {}", unit.argv[0]);
    if let Some(when) = &unit.start_at {
        println!("  timer     {when}");
    }
    if !unit.requires.is_empty() {
        println!("  requires  {}", unit.requires.join(", "));
    }
    match logfile::tail(&paths::log(name), 10) {
        Ok(lines) => {
            println!();
            for line in lines {
                println!("  {:<4} {}", line.from, line.text);
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => println!("\n  its log can be read by an administrator"),
        Err(_) => println!("\n  no log yet"),
    }
    Ok(())
}

fn unit_of(service: &str) -> Result<Unit> {
    serde_json::from_str(&unit_text(service)?).map_err(|e| e.to_string())
}

fn ends(service: &str) -> bool {
    unit_of(service).is_ok_and(|u| u.kind == Kind::Oneshot)
}

fn list_timers() -> Result<()> {
    let text = std::fs::read_to_string(paths::timers()).map_err(|_| "there are no timers")?;
    let timers: Timers = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let shown = |at: Option<u64>| at.map_or("-".into(), |ms| {
        let t = local_time(ms);
        format!("{}-{:02}-{:02} {:02}:{:02}:{:02}", t.year, t.month, t.day, t.hour, t.minute, t.second)
    });
    println!("{:<20} {:<20} {:<20} WHEN", "NEXT", "LAST", "NAME");
    for (name, t) in timers {
        println!("{:<20} {:<20} {name:<20} {}", shown(t.next), shown(t.last), t.when);
    }
    Ok(())
}

/// What a service waits for, as a tree. Switches refuse a circle.
fn show_dependencies(name: &str, depth: usize) {
    let Ok(unit) = unit_of(&scm_name(name)) else { return };
    for (word, names) in [("requires", &unit.requires), ("bindsTo", &unit.binds_to), ("wants", &unit.wants), ("after", &unit.after)] {
        for other in names {
            println!("{}{other} ({word})", "  ".repeat(depth));
            show_dependencies(other, depth + 1);
        }
    }
}

fn control(scm: &Scm, verb: &str, name: &str) -> Result<()> {
    let service = scm_name(name);
    unit_text(&service)?;
    if verb == "start" {
        for wanted in unit_of(&service)?.wants {
            if let Err(why) = scm.start(&scm_name(&wanted), ends(&scm_name(&wanted))) {
                println!("{wanted}, which {name} wants, did not start: {why}");
            }
        }
        return scm.start(&service, ends(&service));
    }
    let stopped = scm.stop(&service)?;
    for other in stopped.iter().filter(|s| **s != service) {
        println!("stopped {other} too, which requires {name}");
    }
    if verb == "restart" {
        scm.start(&service, ends(&service))?;
        for other in stopped.iter().rev().filter(|s| **s != service) {
            scm.start(other, ends(other))?;
        }
    }
    Ok(())
}

fn run(args: &[&str]) -> Result<i32> {
    if let [verb @ ("enable" | "disable"), names @ ..] = args {
        return Err(declared(verb, names));
    }
    let scm = Scm::open(false)?;
    let each = |names: &[&str], act: &dyn Fn(&str) -> Result<()>| names.iter().try_for_each(|name| act(name)).map(|_| 0);
    match args {
        [] | ["list-units"] => list(&scm).map(|_| 0),
        ["status", names @ ..] if !names.is_empty() => {
            let mut exit = 0;
            for (n, name) in names.iter().enumerate() {
                if n > 0 {
                    println!();
                }
                let this = exit_of(&scm, name)?;
                if this == NO_SUCH_UNIT {
                    eprintln!("there is no service {name}");
                } else {
                    status(&scm, name)?;
                }
                exit = exit.max(this);
            }
            Ok(exit)
        }
        ["is-active", names @ ..] if !names.is_empty() => is_active(&scm, names),
        [verb @ ("start" | "stop" | "restart"), names @ ..] if !names.is_empty() => each(names, &|name| control(&scm, verb, name)),
        ["cat", names @ ..] if !names.is_empty() => each(names, &|name| unit_text(&scm_name(name)).map(|t| println!("{t}"))),
        ["list-timers"] => list_timers().map(|_| 0),
        ["list-dependencies", name] => {
            unit_text(&scm_name(name))?;
            println!("{name}");
            show_dependencies(name, 1);
            Ok(0)
        }
        _ => Err(USAGE.into()),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(|a| a.strip_suffix(".service").unwrap_or(a)).filter(|a| *a != "--no-pager").collect();
    match run(&args) {
        Ok(exit) => std::process::exit(exit),
        Err(why) => {
            eprintln!("systemctl: {why}");
            std::process::exit(1);
        }
    }
}
