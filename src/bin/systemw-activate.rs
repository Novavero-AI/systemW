//! Brings the SCM to what a generation says. systemw starts it as the service
//! `systemw-activate`, from the folder of the version it brings, so that it goes on
//! while the manager is replaced and when the terminal is closed.
//!
//!   systemw-activate --dry-run FILE   run by hand: says what a switch to the
//!                                     manifest in FILE would change
//!   arguments of the service: NUMBER, --uninstall, or none to undo a switch that
//!   was cut off, which is also how Windows starts it again where it crashed
use systemw::child::{command_line, listeners, quote};
use systemw::plan::{self, Plan};
use systemw::scm::{self, Registration, Scm};
use systemw::unit::{scm_name, Account, Kind, Manifest, Unit, FORMAT};
use systemw::{paths, svc, win, Result};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows_sys::Win32::System::Services::SERVICE_QUERY_STATUS;

use systemw::paths::MANAGER;

/// Says something to who runs the switch, who reads it from a file.
fn say(text: &str) {
    println!("{text}");
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(paths::activity()) {
        let _ = writeln!(file, "{text}");
    }
}

fn unit_file(name: &str, hash: &str) -> PathBuf {
    paths::units().join(format!("{name}-{hash}.json"))
}

fn exists(scm: &Scm, service: &str) -> Result<bool> {
    Ok(scm.service(service, SERVICE_QUERY_STATUS)?.is_some())
}

/// Our services by plain name, with the hash in the name of their unit file.
fn registered(scm: &Scm) -> Result<BTreeMap<String, String>> {
    Ok(scm::ours(scm)?.into_iter().map(|(service, file)| {
        let name = service.strip_prefix("nix-").unwrap_or(&service).to_owned();
        let stem = Path::new(&file).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        (name, stem.rsplit('-').next().unwrap_or_default().to_owned())
    }).collect())
}

fn registration(wanted: &Manifest, name: &str) -> Result<Registration> {
    let entry = &wanted.services[name];
    let (unit, file) = (&entry.unit, unit_file(name, &entry.hash));
    let name = scm_name(&unit.name);
    let command = match unit.kind {
        Kind::Native => command_line(&unit.argv),
        _ => format!("\"{}\" --unit {}", paths::version(&wanted.package)?.join("systemw-host.exe").display(), quote(&file.display().to_string())),
    };
    Ok(Registration {
        display: format!("{} (Nix)", unit.name),
        description: unit.description.clone(),
        command,
        account: match unit.account {
            Account::Virtual => format!(r"NT SERVICE\{name}"),
            Account::LocalService => r"NT AUTHORITY\LocalService".into(),
            Account::NetworkService => r"NT AUTHORITY\NetworkService".into(),
            Account::System => "LocalSystem".into(),
        },
        dependencies: unit.dependencies(),
        at_boot: wanted.starts_at_boot(&unit.name),
        stop_timeout: Duration::from_secs(unit.timeout_stop_sec as u64),
        unit_file: file.display().to_string(),
        name,
    })
}

fn describe(plan: &Plan) -> Vec<String> {
    let mut lines = Vec::new();
    for (word, names) in [("remove", &plan.remove), ("change", &plan.change), ("add", &plan.add), ("keep", &plan.keep)] {
        lines.extend(names.iter().map(|name| format!("  {word:<7} {name}")));
    }
    if plan.is_empty() {
        lines.push("  no service changes".into());
    }
    lines
}

fn work_out(scm: &Scm, wanted: &Manifest) -> Result<Plan> {
    let plan = plan::plan(&registered(scm)?, wanted)?;
    let new = plan.add.iter().map(|n| scm_name(n)).chain([MANAGER.to_owned()]);
    for service in new {
        if exists(scm, &service)? && scm::marker(&service).is_none() {
            return Err(format!("there is a service {service} that systemw did not make; nothing has changed"));
        }
    }
    for name in plan.add.iter().chain(&plan.change) {
        check_program(&wanted.services[name].unit)?;
        check_ports(scm, &wanted.services[name].unit)?;
    }
    Ok(plan)
}

/// Refuses a service whose program is not there.
fn check_program(unit: &Unit) -> Result<()> {
    let program = &unit.argv[0];
    if Path::new(program).is_file() {
        return Ok(());
    }
    let how = if program.to_lowercase().replace('\\', "/").ends_with("/system32/openssh/sshd.exe") {
        "; Windows installs it with: Add-WindowsCapability -Online -Name OpenSSH.Server~~~~0.0.1.0"
    } else { "" };
    Err(format!("{}: there is no {program}{how}; nothing has changed", unit.name))
}

/// Refuses a service whose port a program has that is not of a service of ours.
/// One of ours may be about to change, and gives it up then.
fn check_ports(scm: &Scm, unit: &Unit) -> Result<()> {
    if unit.listens.is_empty() {
        return Ok(());
    }
    let processes = win::processes();
    let ours: Vec<u32> = scm::ours(scm)?.keys().filter_map(|s| scm.status(s).ok()).map(|s| s.pid).filter(|p| *p != 0).collect();
    for port in &unit.listens {
        for pid in listeners(*port) {
            // The program of a service is below its host.
            let mut above = std::iter::successors(Some(pid), |p| processes.get(p).map(|(parent, _)| *parent)).take(8);
            if !above.any(|p| ours.contains(&p)) {
                let who = processes.get(&pid).map_or("a program", |(_, name)| name);
                return Err(format!("{} takes port {port}, which {who} (process {pid}) listens on; nothing has changed", unit.name));
            }
        }
    }
    Ok(())
}

fn apply(scm: &Scm, wanted: &Manifest) -> Result<()> {
    let plan = work_out(scm, wanted)?;
    describe(&plan).iter().for_each(|l| say(l));
    let mut start: Vec<String> = Vec::new();
    for name in plan.remove.iter().chain(plan.change.iter().rev()) {
        for stopped in scm.stop(&scm_name(name))? {
            say(&format!("stopped {stopped}"));
            start.push(stopped);
        }
    }
    for name in &plan.remove {
        scm.delete(&scm_name(name))?;
        say(&format!("removed {}", scm_name(name)));
    }
    for name in plan.add.iter().chain(&plan.change) {
        let entry = &wanted.services[name];
        let file = unit_file(name, &entry.hash);
        let text = serde_json::to_string_pretty(&entry.unit).map_err(|e| e.to_string())?;
        paths::write_whole(&file, &text)?;
        let service = registration(wanted, name)?;
        if plan.add.contains(name) { scm.create(&service)? } else { scm.change(&service)? }
        paths::make_service_dirs(name, &win::account_sid(&format!(r"NT SERVICE\{}", service.name))?)?;
        // Its timer starts one that has a timer.
        if entry.unit.start_at.is_none() {
            start.push(service.name);
        } else {
            start.retain(|s| *s != service.name);
        }
    }
    for name in &plan.keep {
        let service = registration(wanted, name)?;
        let moved = scm.command(&service.name)? != service.command;
        // Always, since who starts it at boot depends on other services too.
        scm.change(&service)?;
        if moved {
            say(&format!("{name} runs on, and uses the new systemw-host from its next start"));
        }
    }
    // What was stopped for a service it needs starts again, and nothing that an
    // administrator had stopped does.
    let removed: Vec<_> = plan.remove.iter().map(|n| scm_name(n)).collect();
    let mut order: Vec<_> = plan::start_order(wanted)?.iter().map(|n| scm_name(n)).filter(|n| start.contains(n)).collect();
    for name in start {
        if !order.contains(&name) && !removed.contains(&name) {
            order.push(name);
        }
    }
    for name in order {
        let ends = name.strip_prefix("nix-").and_then(|n| wanted.services.get(n)).is_some_and(|e| e.unit.kind == Kind::Oneshot);
        scm.start(&name, ends)?;
        say(&format!("started {name}"));
    }
    paths::write_whole(&paths::active(), &wanted.text()?)?;
    bring_manager(scm, &wanted.package)
}

/// Brings the manager to a version, or removes it where there is none.
fn bring_manager(scm: &Scm, package: &str) -> Result<()> {
    let there = exists(scm, MANAGER)?;
    if package.is_empty() {
        if there {
            scm.stop(MANAGER)?;
            scm.delete(MANAGER)?;
            say("removed the manager");
        }
        return Ok(());
    }
    let program = paths::version(package)?.join("systemw-manager.exe").display().to_string();
    let service = Registration {
        name: MANAGER.into(),
        display: "systemw manager".into(),
        description: "Starts the services of systemw at their times".into(),
        command: command_line(std::slice::from_ref(&program)),
        account: "LocalSystem".into(),
        dependencies: vec![],
        at_boot: true,
        stop_timeout: Duration::from_secs(10),
        unit_file: program,
    };
    if there && scm.command(MANAGER)? == service.command {
        return scm.start(MANAGER, false);
    }
    if there {
        scm.stop(MANAGER)?;
        scm.change(&service)?;
    } else {
        scm.create(&service)?;
    }
    scm.start(MANAGER, false)?;
    say(if there { "the manager runs its new version" } else { "started the manager" });
    Ok(())
}

fn forget_old_units(scm: &Scm) -> Result<()> {
    let used: Vec<_> = scm::ours(scm)?.into_values().map(|f| f.to_lowercase()).collect();
    for file in std::fs::read_dir(paths::units()).map_err(|e| e.to_string())?.flatten() {
        if !used.contains(&file.path().display().to_string().to_lowercase()) {
            let _ = std::fs::remove_file(file.path());
        }
    }
    Ok(())
}

fn nothing() -> Manifest {
    Manifest { format: FORMAT, ..Default::default() }
}

fn manifest_or_nothing(generation: Option<u32>) -> Result<Manifest> {
    generation.map_or_else(|| Ok(nothing()), |n| Manifest::read(&paths::manifest(n)))
}

/// Ends a switch: `generation` is in force, or no service of ours is.
fn finish(scm: &Scm, generation: Option<u32>) -> Result<()> {
    match generation {
        Some(number) => paths::write_whole(&paths::current(), &number.to_string())?,
        None => {
            let _ = std::fs::remove_file(paths::current());
            let _ = std::fs::remove_file(paths::active());
        }
    }
    let _ = std::fs::remove_file(paths::journal());
    forget_old_units(scm)
}

fn switch(to: Option<u32>) -> Result<()> {
    let scm = Scm::open(true)?;
    let wanted = manifest_or_nothing(to)?;
    let from = paths::read_current();
    work_out(&scm, &wanted)?;
    paths::write_whole(&paths::journal(), &serde_json::json!({ "from": from, "to": to }).to_string())?;
    let Err(why) = apply(&scm, &wanted) else { return finish(&scm, to) };
    say(&format!("failed: {why}"));
    say(&format!("going back to {}", from.map_or("no services".into(), |n| format!("generation {n}"))));
    apply(&scm, &manifest_or_nothing(from)?).map_err(|e| format!("{why}; going back failed too: {e}"))?;
    finish(&scm, from)?;
    Err(format!("{why}; the services are as they were before"))
}

/// Undoes a switch that was cut off.
fn recover() -> Result<()> {
    if !paths::journal().exists() {
        return Ok(());
    }
    let scm = Scm::open(true)?;
    let from = paths::read_current();
    apply(&scm, &manifest_or_nothing(from)?)?;
    finish(&scm, from)
}

fn as_service(arguments: &[String]) -> u32 {
    svc::running();
    let result = match arguments.first().map(String::as_str) {
        None | Some("--recover") => recover(),
        Some("--uninstall") => switch(None),
        Some(number) => number.parse().map_err(|_| "not a generation".to_owned()).and_then(|n| switch(Some(n))),
    };
    result.map_or_else(|why| { say(&format!("error: {why}")); 1 }, |_| 0)
}

fn dry_run(manifest: &str) -> Result<()> {
    let plan = work_out(&Scm::open(false)?, &Manifest::read(Path::new(manifest))?)?;
    describe(&plan).iter().for_each(|l| println!("{l}"));
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [flag, manifest] if flag == "--dry-run" => dry_run(manifest),
        _ => svc::run(false, |arguments, _| as_service(&arguments)),
    };
    if let Err(why) = result {
        eprintln!("systemw-activate: {why}");
        std::process::exit(1);
    }
}
