//! Bringing nova-nix's daemon to the release a generation names. The release
//! installs itself, since a release may change the build accounts, the privileges
//! and the network filters too. It refuses to run as SYSTEM, so the administrator
//! who runs the switch runs it, and not systemw-activate.
use crate::unit::NovaNix;
use crate::{paths, Result};
use std::cmp::Ordering;
use std::process::Command;

fn compare(a: &str, b: &str) -> Ordering {
    let parts = |t: &str| t.split('.').map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    parts(a).cmp(&parts(b))
}

pub fn installed() -> Result<String> {
    let output = Command::new(paths::NOVA_NIX).arg("--version").output().map_err(|e| format!("running nova-nix: {e}"))?;
    let text = String::from_utf8_lossy(&output.stdout);
    text.trim().strip_prefix("nova-nix ").map(str::to_owned).ok_or(format!("nova-nix gives its version as '{}'", text.trim()))
}

/// The release that is there, where `wanted` is a newer one.
pub fn outdated(wanted: &NovaNix) -> Result<Option<String>> {
    let have = installed()?;
    match compare(&have, &wanted.version) {
        Ordering::Equal => Ok(None),
        Ordering::Less if compare(&wanted.version, WITHOUT_SELF) != Ordering::Greater => Err(format!(
            "nova-nix {} cannot install itself; name a release after {WITHOUT_SELF}, or install it with its installer", wanted.version
        )),
        Ordering::Less => Ok(Some(have)),
        Ordering::Greater => Err(format!(
            "the configuration names nova-nix {}, and this PC has {have}; a release may not read the store of a newer one, so it is not gone back to", wanted.version
        )),
    }
}

/// The last release that cannot install itself.
const WITHOUT_SELF: &str = "0.25.0.0";

/// Copies the archive where only administrators can change it, checks it there,
/// unpacks it, and has the release install itself.
const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$archive = "$env:NOVA_TO\release.zip"
Copy-Item -LiteralPath $env:NOVA_ARCHIVE -Destination $archive -Force
if ((Get-FileHash -Algorithm SHA256 -LiteralPath $archive).Hash -ne $env:NOVA_ARCHIVE_SHA256) { throw "$archive does not have the hash that the configuration gives" }
Expand-Archive -LiteralPath $archive -DestinationPath "$env:NOVA_TO\release"
$program = @(Get-ChildItem "$env:NOVA_TO\release" -Recurse -Filter nova-nix.exe | Where-Object { $_.Directory.Name -eq 'bin' })
if ($program.Count -ne 1) { throw "the release has no bin\nova-nix.exe" }
& $program[0].FullName self install --daemon --yes
exit $LASTEXITCODE
"#;

pub fn update(wanted: &NovaNix) -> Result<()> {
    let folder = paths::data().join("nova-nix");
    // What an update that was cut off left.
    let _ = std::fs::remove_dir_all(&folder);
    paths::make_shared_dir(&folder)?;
    let status = Command::new(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", SCRIPT])
        .env("NOVA_TO", &folder)
        .env("NOVA_ARCHIVE", wanted.archive.path.replace('/', "\\"))
        .env("NOVA_ARCHIVE_SHA256", &wanted.archive.sha256)
        .status().map_err(|e| format!("running PowerShell: {e}"))?;
    let _ = std::fs::remove_dir_all(&folder);
    let now = installed()?;
    if !status.success() || now != wanted.version {
        return Err(format!("the update of nova-nix to {} failed, and this PC has {now}", wanted.version));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_numbers() {
        assert_eq!(compare("0.9.0.0", "0.24.0.0"), Ordering::Less);
        assert_eq!(compare("1.0.0.0", "0.24.0.0"), Ordering::Greater);
        assert_eq!(compare("0.24.0.0", "0.24.0.0"), Ordering::Equal);
    }
}
