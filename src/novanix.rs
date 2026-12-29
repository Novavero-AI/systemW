//! Bringing nova-nix's daemon to the release a generation names. Its installer
//! does the work, since a release may change the build accounts, the privileges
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
        Ordering::Less => Ok(Some(have)),
        Ordering::Greater => Err(format!(
            "the configuration names nova-nix {}, and this PC has {have}; a release may not read the store of a newer one, so it is not gone back to", wanted.version
        )),
    }
}

/// Copies both files where only administrators can change them, checks them there,
/// and runs the installer.
const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
foreach ($file in @($env:NOVA_ARCHIVE, "$env:NOVA_TO\nova-nix-windows-x64.zip", $env:NOVA_ARCHIVE_SHA256), @($env:NOVA_INSTALLER, "$env:NOVA_TO\install.ps1", $env:NOVA_INSTALLER_SHA256)) {
    Copy-Item -LiteralPath $file[0] -Destination $file[1] -Force
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $file[1]).Hash -ne $file[2]) { throw "$($file[1]) does not have the hash that the configuration gives" }
}
[IO.File]::WriteAllText("$env:NOVA_TO\SHA256SUMS", "$env:NOVA_ARCHIVE_SHA256  nova-nix-windows-x64.zip`n")
& ([scriptblock]::Create([IO.File]::ReadAllText("$env:NOVA_TO\install.ps1"))) -Daemon -From $env:NOVA_TO
"#;

pub fn update(wanted: &NovaNix) -> Result<()> {
    let folder = paths::data().join("nova-nix");
    paths::make_shared_dir(&folder)?;
    let status = Command::new(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", SCRIPT])
        .env("NOVA_TO", &folder)
        .env("NOVA_ARCHIVE", wanted.archive.path.replace('/', "\\"))
        .env("NOVA_ARCHIVE_SHA256", &wanted.archive.sha256)
        .env("NOVA_INSTALLER", wanted.installer.path.replace('/', "\\"))
        .env("NOVA_INSTALLER_SHA256", &wanted.installer.sha256)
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
