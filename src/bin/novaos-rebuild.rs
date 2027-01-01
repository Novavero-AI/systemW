//! What an administrator runs: builds a configuration and switches to it.
use systemw::child::command_line;
use systemw::scm::{self, Registration, Scm};
use systemw::unit::Manifest;
use systemw::{edit, elevate, novanix, paths, tools, win, Result};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use windows_sys::Win32::System::Services::{SERVICE_QUERY_STATUS, SERVICE_STOPPED};

const USAGE: &str = r"usage:
  novaos-rebuild switch          bring the PC to C:\ProgramData\nova-nix\configuration.nix
  novaos-rebuild dry-activate    say what a switch would change
  novaos-rebuild build           build it and print where it is
      --rollback                 switch and dry-activate: take the generation before
      -f, --file FILE            take another file; a switch to it needs a window that
                                 runs as administrator
  novaos-rebuild edit [NAME.nix]           edit the configuration, or a file beside it
  novaos-rebuild list-generations
  novaos-rebuild rollback [--to N] [--dry-run]    go to the generation before, or to N
  novaos-rebuild remove [--dry-run]        remove every service of systemw's, and keep the
                                           generations, logs and state
Windows asks for the rights of an administrator where they are needed.";
const ACTIVATE: &str = "systemw-activate";
const PROGRAMS: [&str; 6] =
    ["systemw-host.exe", "systemw-manager.exe", "systemw-activate.exe", "novaos-rebuild.exe", "systemctl.exe", "journalctl.exe"];

/// Builds through the daemon, which sandboxes the build, and never by opening
/// the store directly, which nova-nix would do for an administrator.
fn build(path: &str, link: Option<&Path>) -> Result<PathBuf> {
    let mut command = paths::nova_nix();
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

/// Shows what a switch to a manifest would change, which takes no rights.
fn show_changes(manifest: &Path, activate: &Path) -> Result<()> {
    let status = Command::new(activate.join("systemw-activate.exe")).arg("--dry-run").arg(manifest).status();
    if status.map_err(|e| format!("running systemw-activate: {e}"))?.success() { Ok(()) } else { Err("the switch would be refused".into()) }
}

/// Says what a switch to a generation that was built would change.
fn look(built: &Path) -> Result<()> {
    let manifest = Manifest::read(&built.join("manifest.json"))?;
    show_changes(&built.join("manifest.json"), &Path::new(&manifest.package).join("bin"))?;
    if let Some((have, wanted)) = manifest.nix.as_ref().map(novanix::outdated).transpose()?.flatten().zip(manifest.nix.as_ref()) {
        println!("  update  nova-nix {have} to {}", wanted.version);
    }
    Ok(())
}

fn link(number: u32) -> PathBuf {
    paths::generations().join(number.to_string())
}

/// Whether what was built is the generation in force.
fn in_force(built: &Path) -> Option<u32> {
    paths::read_current().filter(|n| std::fs::read_link(link(*n)).is_ok_and(|to| to.file_name() == built.file_name()))
}

/// Switches to what `path` builds, with rights. `shown` names what the run without
/// rights built and showed: another result was never agreed to.
fn switch(path: &str, shown: Option<&str>) -> Result<()> {
    paths::make_all().map_err(|e| format!("{e} (run this as administrator)"))?;
    let built = build(path, None)?;
    if shown.is_some_and(|name| built.file_name().is_none_or(|n| n != name)) {
        return Err("the configuration now builds something else than what was shown; nothing has changed, so look again".into());
    }
    let manifest = Manifest::read(&built.join("manifest.json"))?;
    // Before anything changes, since this may refuse.
    let outdated = manifest.nix.as_ref().map(novanix::outdated).transpose()?.flatten();
    let place = stage(&manifest.package)?;
    // Another switch to what is in force makes no generation. One to what an
    // older generation holds does, as Nix has it, so that a rollback goes to
    // what was in force before.
    let known = in_force(&built);
    let number = known.unwrap_or_else(|| generations().last().map_or(1, |n| n + 1));
    if known.is_none() {
        paths::write_whole(&paths::manifest(number), &manifest.text()?)?;
        build(path, Some(&link(number)))?;
    }
    println!("generation {number}:");
    if let Err(why) = activate(&place, &number.to_string()) {
        if known.is_none() {
            // A directory symlink: this removes the link alone.
            let _ = std::fs::remove_dir(link(number));
            let _ = std::fs::remove_file(paths::manifest(number));
        }
        return Err(why);
    }
    tools::provide(&place).map_err(|e| format!("the services are switched, but {e}"))?;
    if let (Some(have), Some(wanted)) = (outdated, &manifest.nix) {
        println!("updating nova-nix {have} to {}; builds wait meanwhile, and it can take many minutes", wanted.version);
        novanix::update(wanted).map_err(|e| format!("the services are switched, but {e}"))?;
    }
    Ok(())
}

/// The PC's own configuration, where only administrators can have written it.
fn own_configuration() -> Result<String> {
    let file = paths::configuration();
    if !file.exists() {
        return Err(format!("there is no {}; `novaos-rebuild edit` begins one", file.display()));
    }
    paths::check_configuration()?;
    Ok(file.display().to_string())
}

/// Runs this command with rights, whose words say what went wrong.
fn with_rights(arguments: &[&str]) -> Result<()> {
    match elevate::ask(arguments)? {
        0 => Ok(()),
        status => std::process::exit(status as i32),
    }
}

fn switch_to_own() -> Result<()> {
    let file = own_configuration()?;
    if elevate::held() {
        return switch(&file, None);
    }
    let built = build(&file, None)?;
    println!("this is to change:");
    look(&built)?;
    let name = built.file_name().and_then(|n| n.to_str()).ok_or("nova-nix printed no store path")?;
    with_rights(&["switch", "--shown", name])
}

/// Says what a switch to a file would change.
fn dry_activate(path: &str) -> Result<()> {
    let built = build(path, None)?;
    println!("a switch would do this:");
    look(&built)
}

fn switch_to(path: &str) -> Result<()> {
    if !elevate::held() {
        return Err(format!("a switch to another file than {} takes a window that runs as administrator", paths::configuration().display()));
    }
    switch(path, None)
}

fn print_built(path: &str) -> Result<()> {
    println!("{}", build(path, None)?.display());
    Ok(())
}

/// The version in force, whose systemw-activate goes back or removes things.
fn version_now() -> Result<PathBuf> {
    let now = paths::read_current().ok_or("no generation is in force")?;
    paths::version(&Manifest::read(&paths::manifest(now))?.package)
}

fn rollback(to: Option<&str>, dry_run: bool) -> Result<()> {
    let now = paths::read_current().ok_or("no generation is in force")?;
    let all = generations();
    let to = match to {
        Some(number) => number.parse().ok().filter(|n| all.contains(n)).ok_or(format!("there is no generation {number}"))?,
        None => all.into_iter().rev().find(|n| *n < now).ok_or(format!("there is no generation before {now}"))?,
    };
    let number = to.to_string();
    if dry_run || !elevate::held() {
        println!("generation {to}, {}:", if dry_run { "which a rollback would do this for" } else { "for which this is to change" });
        show_changes(&paths::manifest(to), &version_now()?)?;
        return if dry_run { Ok(()) } else { with_rights(&["rollback", "--to", &number]) };
    }
    println!("generation {to}:");
    activate(&version_now()?, &number)?;
    tools::provide(&version_now()?)
}

fn list_generations() {
    let now = paths::read_current();
    for n in generations() {
        let made = std::fs::metadata(paths::manifest(n)).and_then(|m| m.modified()).ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or("-".into(), |d| {
                let t = win::local_time(d.as_millis() as u64);
                format!("{}-{:02}-{:02} {:02}:{:02}", t.year, t.month, t.day, t.hour, t.minute)
            });
        println!("{n:>4}  {made}{}", if Some(n) == now { "  current" } else { "" });
    }
}

fn remove(dry_run: bool) -> Result<()> {
    if dry_run {
        let now = paths::read_current().ok_or("no generation is in force")?;
        println!("this would be removed:");
        for name in Manifest::read(&paths::manifest(now))?.services.keys() {
            println!("  remove  {name}");
        }
        return Ok(());
    }
    if !elevate::held() {
        version_now()?;
        return with_rights(&["remove"]);
    }
    activate(&version_now()?, "--uninstall")?;
    tools::remove()?;
    Scm::open(true)?.delete(ACTIVATE)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut args: Vec<&str> = args.iter().map(String::as_str).collect();
    let asked = args.first() == Some(&elevate::WITH_RIGHTS);
    if asked {
        args.remove(0);
        elevate::begin();
    }
    let dry_run = args.contains(&"--dry-run");
    args.retain(|a| *a != "--dry-run");
    let result = match args.as_slice() {
        ["switch"] if !dry_run => switch_to_own(),
        ["switch", "--rollback"] if !dry_run => rollback(None, false),
        ["switch", "-f" | "--file", path] if !asked && !dry_run => switch_to(path),
        ["dry-activate"] if !dry_run => own_configuration().and_then(|file| dry_activate(&file)),
        ["dry-activate", "--rollback"] if !dry_run => rollback(None, true),
        ["dry-activate", "-f" | "--file", path] if !dry_run => dry_activate(path),
        ["build"] if !dry_run => own_configuration().and_then(|file| print_built(&file)),
        ["build", "-f" | "--file", path] if !dry_run => print_built(path),
        ["switch", "--shown", name] if asked => own_configuration().and_then(|file| switch(&file, Some(name))),
        ["install", name, from, hash] if asked => edit::install(name, from, hash),
        ["rollback"] => rollback(None, dry_run),
        ["rollback", "--to", number] => rollback(Some(number), dry_run),
        ["remove"] => remove(dry_run),
        ["list-generations"] if !dry_run => Ok(list_generations()),
        ["edit"] if !dry_run => edit::edit(None),
        ["edit", name] if !dry_run => edit::edit(Some(name)),
        _ => Err(USAGE.into()),
    };
    if let Err(why) = result {
        eprintln!("novaos-rebuild: {why}");
        std::process::exit(1);
    }
}
