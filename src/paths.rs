//! Where systemw keeps things. Only administrators can change any of it, but
//! for a service's own log and state folders.
use crate::{win, Result};
use std::io::Write;
use std::path::PathBuf;

/// Full control for SYSTEM and Administrators, read for Users.
const SHARED: &str = "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)";
/// The same, and an owner gets no implicit right to change the list.
const PROGRAMS: &str =
    "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)(A;OICIIO;0x1200a9;;;OW)";

pub const NOVA_NIX: &str = r"C:\Program Files\nova-nix\bin\nova-nix.exe";

pub fn data() -> PathBuf {
    PathBuf::from(r"C:\ProgramData\systemw")
}
pub fn programs() -> PathBuf {
    PathBuf::from(r"C:\Program Files\systemw")
}
pub fn versions() -> PathBuf {
    programs().join("versions")
}
/// On the PATH: a link to the version in force.
pub fn tools() -> PathBuf {
    programs().join("bin")
}
/// The folder of the PC's configuration, as /etc/nixos is on NixOS.
pub fn configuration_dir() -> PathBuf {
    PathBuf::from(r"C:\ProgramData\nova-nix")
}
/// What `novaos-rebuild switch` builds where it is given no path.
pub fn configuration() -> PathBuf {
    configuration_dir().join("configuration.nix")
}
/// Makes the folder of the configuration, which any user could make otherwise.
pub fn make_configuration_dir() -> Result<()> {
    win::protected_dir(&configuration_dir(), SHARED)?;
    win::only_administrators_change(&configuration_dir())
}
/// Refuses a configuration that somebody can change who is no administrator, since
/// it says what runs as SYSTEM.
pub fn check_configuration() -> Result<()> {
    let folder = configuration_dir();
    let files = crate::edit::files_in(&folder)?;
    [folder].iter().chain(&files).try_for_each(|f| win::only_administrators_change(f))
        .map_err(|why| format!("{why}; `novaos-rebuild edit` saves files as they have to be"))
}
/// nova-nix, without the variables that would have it read what is not in the
/// configuration, such as NIX_PATH.
pub fn nova_nix() -> std::process::Command {
    let mut command = std::process::Command::new(NOVA_NIX);
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().to_uppercase().starts_with("NIX_") {
            command.env_remove(name);
        }
    }
    command
}
pub fn units() -> PathBuf {
    data().join("units")
}
pub fn generations() -> PathBuf {
    data().join("generations")
}
pub fn current() -> PathBuf {
    data().join("current")
}
/// The manifest that is in force, which the manager reads.
pub fn active() -> PathBuf {
    data().join("active.json")
}
/// A generation's manifest, copied here since the store can be written by the
/// account of nova-nix's service.
pub fn manifest(generation: u32) -> PathBuf {
    data().join("manifests").join(format!("{generation}.json"))
}
pub fn timers() -> PathBuf {
    data().join("timers.json")
}
/// What systemw-activate says while it works.
pub fn activity() -> PathBuf {
    data().join("activity.log")
}
/// The folder of a version of systemw, by its store path.
pub fn version(package: &str) -> Result<PathBuf> {
    let name = package.rsplit(['/', '\\']).next().filter(|n| !n.is_empty()).ok_or("the generation names no package")?;
    Ok(versions().join(name))
}

/// Writes a file beside its place and moves it there once it is on the disk, so
/// that it is whole, the old one or the new, even where the PC loses its power.
pub fn write_whole(path: &std::path::Path, text: &str) -> Result<()> {
    let beside = path.with_extension("new");
    std::fs::File::create(&beside)
        .and_then(|mut file| file.write_all(text.as_bytes()).and_then(|_| file.sync_all()))
        .and_then(|_| std::fs::rename(&beside, path))
        .map_err(|e| format!("writing {}: {e}", path.display()))
}

pub fn read_current() -> Option<u32> {
    std::fs::read_to_string(current()).ok()?.trim().parse().ok()
}

/// The service that runs timers, which no service of a configuration can be called.
pub const MANAGER: &str = "systemw-manager";
/// The name of the manager's log. No service can have it.
pub const MANAGER_LOG: &str = "_manager";

pub fn journal() -> PathBuf {
    data().join("journal.json")
}
pub fn log(name: &str) -> PathBuf {
    data().join("log").join(name)
}
pub fn state(name: &str) -> PathBuf {
    data().join("state").join(name)
}

pub fn make_all() -> Result<()> {
    make_configuration_dir()?;
    win::protected_dir(&data(), SHARED)?;
    for name in ["units", "generations", "manifests", "log", "state", r"log\_manager"] {
        win::protected_dir(&data().join(name), SHARED)?;
    }
    win::protected_dir(&programs(), PROGRAMS)?;
    win::protected_dir(&versions(), PROGRAMS)
}

pub fn make_program_dir(path: &std::path::Path) -> Result<()> {
    win::protected_dir(path, PROGRAMS)
}

/// A service's own folders, which it may change and other users may not read.
pub fn make_service_dirs(name: &str, sid: &str) -> Result<()> {
    let list = format!("O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1301bf;;;{sid})");
    win::protected_dir(&log(name), &list)?;
    win::protected_dir(&state(name), &list)
}

pub fn make_shared_dir(path: &std::path::Path) -> Result<()> {
    win::protected_dir(path, SHARED)
}
