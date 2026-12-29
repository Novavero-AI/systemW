//! What an administrator runs: builds a configuration and switches to it.
use systemw::child::command_line;
use systemw::scm::{self, Registration, Scm};
use systemw::unit::Manifest;
use systemw::{novanix, paths, tools, Result};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use windows_sys::Win32::System::Services::{SERVICE_QUERY_STATUS, SERVICE_STOPPED};

const USAGE: &str = r"usage:
  systemw switch [PATH] [--dry-run] build the configuration in PATH and switch to it;
                                        C:\ProgramData\systemw\configuration.nix
                                        where there is no PATH
  systemw rollback [NUMBER]         switch to the generation before, or to NUMBER
  systemw history                   list the generations
  systemw uninstall                 remove every service of systemw's, and keep
                                        the generations, logs and state";
const ACTIVATE: &str = "systemw-activate";
const PROGRAMS: [&str; 6] =
    ["systemw-host.exe", "systemw-manager.exe", "systemw-activate.exe", "systemw.exe", "systemctl.exe", "journalctl.exe"];

/// Builds through the daemon, which sandboxes the build, and never by opening
/// the store directly, which nova-nix would do for an administrator.
fn build(path: &str, link: Option<&Path>) -> Result<PathBuf> {
    let mut command = Command::new(paths::NOVA_NIX);
    command.args(["build", path, "--store", "daemon"]).stderr(Stdio::inherit());
    match link {
        Some(link) => command.arg("-o").arg(link),
        None => command.arg("--no-out-link"),
    };
    let output = command.output().map_err(|e| format!("running {}: {e}", paths::NOVA_NIX))?;
    if !output.status.success() {
        return Err("the configuration does not build; nothing has changed".into());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let last = text.lines().rev().find(|l| !l.trim().is_empty()).ok_or("nova-nix printed no store path")?;
    Ok(PathBuf::from(last.trim()))
}

/// Copies the generation's systemw to Program Files, which only
/// administrators can change. The store's own service can write the store.
fn stage(package: &str) -> Result<PathBuf> {
    let place = paths::version(package)?;
    if place.join("complete").exists() {
        return Ok(place);
    }
    paths::make_program_dir(&place)?;
    for program in PROGRAMS {
        let from = Path::new(package).join("bin").join(program);
        let bytes = std::fs::read(&from).map_err(|e| format!("reading {}: {e}", from.display()))?;
        std::fs::write(place.join(program), bytes).map_err(|e| format!("writing {program}: {e}"))?;
    }
    std::fs::write(place.join("complete"), "").map_err(|e| e.to_string())?;
    Ok(place)
}

fn generations() -> Vec<u32> {
    let mut numbers: Vec<u32> = std::fs::read_dir(paths::generations()).into_iter().flatten().flatten()
        .filter_map(|e| e.file_name().to_str()?.parse().ok()).collect();
    numbers.sort();
    numbers
}

/// Runs systemw-activate of a version as a service, and shows what it says.
fn activate(place: &Path, argument: &str) -> Result<()> {
    let scm = Scm::open(true)?;
    let program = place.join("systemw-activate.exe").display().to_string();
    let service = Registration {
        name: ACTIVATE.into(),
        display: "systemw activation".into(),
        description: "Switches the services of systemw to another generation".into(),
        command: command_line(std::slice::from_ref(&program)),
        account: "LocalSystem".into(),
        dependencies: vec![],
        at_boot: false,
        stop_timeout: Duration::from_secs(10),
        unit_file: program,
    };
    if scm.service(ACTIVATE, SERVICE_QUERY_STATUS)?.is_none() {
        scm.create(&service)?;
    } else if scm::marker(ACTIVATE).is_none() {
        return Err(format!("there is a service {ACTIVATE} that systemw did not make"));
    } else if scm.status(ACTIVATE)?.state != SERVICE_STOPPED {
        return Err("another switch is under way".into());
    } else {
        scm.change(&service)?;
    }
    let _ = std::fs::remove_file(paths::activity());
    if !scm.begin(ACTIVATE, &[argument.to_owned()])? {
        return Err("another switch is under way".into());
    }
    let mut read = 0;
    loop {
        // Asked first, so that what it said last is shown after it stopped.
        let status = scm.status(ACTIVATE)?;
        if let Ok(mut file) = std::fs::File::open(paths::activity()) {
            let mut text = String::new();
            if file.seek(SeekFrom::Start(read)).is_ok() && file.read_to_string(&mut text).is_ok() {
                read += text.len() as u64;
                print!("{text}");
            }
        }
        if status.state == SERVICE_STOPPED {
            return if status.exit == 0 { Ok(()) } else { Err("the switch failed".into()) };
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

fn switch(path: &str, dry_run: bool) -> Result<()> {
    paths::make_all().map_err(|e| format!("{e} (run this as administrator)"))?;
    let built = build(path, None)?;
    let manifest = Manifest::read(&built.join("manifest.json"))?;
    // Before anything changes, since this may refuse.
    let outdated = manifest.nix.as_ref().map(novanix::outdated).transpose()?.flatten();
    let place = stage(&manifest.package)?;
    let link = |n: u32| paths::generations().join(n.to_string());
    let name = built.file_name();
    // Another switch to what is in force makes no generation. One to what an
    // older generation holds does, as Nix has it, so that a rollback goes to
    // what was in force before.
    let known = paths::read_current().filter(|n| std::fs::read_link(link(*n)).is_ok_and(|to| to.file_name() == name));
    let number = known.unwrap_or_else(|| generations().last().map_or(1, |n| n + 1));
    if known.is_none() {
        let text = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
        paths::write_whole(&paths::manifest(number), &text)?;
        build(path, Some(&link(number)))?;
    }
    println!("generation {number}{}", if dry_run { ", as a dry run:" } else { ":" });
    let done = if dry_run {
        let status = Command::new(place.join("systemw-activate.exe")).args(["--dry-run", &number.to_string()]).status();
        if status.map_err(|e| format!("running systemw-activate: {e}"))?.success() { Ok(()) } else { Err("the dry run failed".into()) }
    } else {
        activate(&place, &number.to_string())
    };
    if (dry_run || done.is_err()) && known.is_none() {
        // A directory symlink: this removes the link alone.
        let _ = std::fs::remove_dir(link(number));
        let _ = std::fs::remove_file(paths::manifest(number));
    }
    if !dry_run && done.is_ok() {
        tools::provide(&place).map_err(|e| format!("the services are switched, but {e}"))?;
    }
    if let (Some(have), Some(wanted)) = (outdated, &manifest.nix) {
        if dry_run {
            println!("  update  nova-nix {have} to {}", wanted.version);
        } else if done.is_ok() {
            println!("updating nova-nix {have} to {}; builds wait meanwhile, and it can take many minutes", wanted.version);
            novanix::update(wanted).map_err(|e| format!("the services are switched, but {e}"))?;
        }
    }
    done
}

fn switch_to_own(dry_run: bool) -> Result<()> {
    let file = paths::configuration();
    if !file.exists() {
        return Err(format!("there is no {}; write it, or give the path of another", file.display()));
    }
    switch(&file.display().to_string(), dry_run)
}

/// The version in force, whose systemw-activate goes back or removes things.
fn version_now() -> Result<PathBuf> {
    let now = paths::read_current().ok_or("no generation is in force")?;
    paths::version(&Manifest::read(&paths::manifest(now))?.package)
}

fn rollback(to: Option<&str>) -> Result<()> {
    let now = paths::read_current().ok_or("no generation is in force")?;
    let all = generations();
    let to = match to {
        Some(number) => number.parse().ok().filter(|n| all.contains(n)).ok_or(format!("there is no generation {number}"))?,
        None => all.into_iter().rev().find(|n| *n < now).ok_or(format!("there is no generation before {now}"))?,
    };
    println!("generation {to}:");
    activate(&version_now()?, &to.to_string())?;
    tools::provide(&version_now()?)
}

fn uninstall() -> Result<()> {
    activate(&version_now()?, "--uninstall")?;
    tools::remove()?;
    Scm::open(true)?.delete(ACTIVATE)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        ["switch"] => switch_to_own(false),
        ["switch", "--dry-run"] => switch_to_own(true),
        ["switch", path] => switch(path, false),
        ["switch", path, "--dry-run"] | ["switch", "--dry-run", path] => switch(path, true),
        ["rollback"] => rollback(None),
        ["rollback", number] => rollback(Some(number)),
        ["uninstall"] => uninstall(),
        ["history"] => {
            let now = paths::read_current();
            for n in generations() {
                println!("{n}{}", if Some(n) == now { "  current" } else { "" });
            }
            Ok(())
        }
        _ => Err(USAGE.into()),
    };
    if let Err(why) = result {
        eprintln!("systemw: {why}");
        std::process::exit(1);
    }
}
