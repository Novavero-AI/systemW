//! `novaos-rebuild edit`: the configuration's files, edited without rights and put in
//! place with them, as sudoedit does.
use crate::{elevate, paths, win, Result};
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

const TEMPLATE: &str = r#"# The services of this PC. `novaos-rebuild switch` brings the PC to what this file says.
let
  # nova-pkgs at one commit: https://github.com/Novavero-AI/nova-pkgs
  pkgs = import C:/path/to/nova-pkgs { };
in
pkgs.systemw.system {
  # imports = [ ./web.nix ];

  # services.openssh.enable = true;

  # windows.services.web = {
  #   description = "My web server";
  #   argv = [ "C:/apps/web.exe" "--port" "8080" ];
  #   ready.tcp = 8080;
  # };
}
"#;

/// A file of the configuration's folder itself: a name, and no path.
fn checked_name(name: &str) -> Result<&str> {
    let plain = name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
    if plain && name.ends_with(".nix") && !name.starts_with('.') {
        Ok(name)
    } else {
        Err(format!("'{name}' is not the name of a file such as web.nix, in {}", paths::configuration_dir().display()))
    }
}

/// The files of a folder and those below it, without what starts with a dot.
pub fn files_in(folder: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    let read = std::fs::read_dir(folder).map_err(|e| format!("reading {}: {e}", folder.display()))?;
    for entry in read {
        let entry = entry.map_err(|e| format!("reading {}: {e}", folder.display()))?;
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if kind.is_dir() { files.extend(files_in(&entry.path())?) } else { files.push(entry.path()) }
    }
    Ok(files)
}

/// Copies the folder, so that the files find each other beside the edited one.
fn copied(name: &str) -> Result<PathBuf> {
    let folder = std::env::temp_dir().join(format!("systemw-edit-{}-{}", std::process::id(), win::now_ms()));
    let fail = |e: std::io::Error| format!("copying the configuration to {}: {e}", folder.display());
    std::fs::create_dir(&folder).map_err(fail)?;
    let from = paths::configuration_dir();
    if from.exists() {
        for file in files_in(&from)? {
            let to = folder.join(file.strip_prefix(&from).map_err(|e| e.to_string())?);
            std::fs::create_dir_all(to.parent().unwrap_or(&folder)).map_err(fail)?;
            std::fs::write(&to, std::fs::read(&file).map_err(fail)?).map_err(fail)?;
        }
    }
    let file = folder.join(name);
    if !file.exists() {
        let main = paths::configuration().file_name().is_some_and(|n| n == name);
        std::fs::write(&file, if main { TEMPLATE } else { "{ config, lib, pkgs, ... }:\n{\n}\n" }).map_err(fail)?;
    }
    Ok(folder)
}

/// Starts the user's editor and waits for it. EDITOR is a command, such as
/// `code --wait`.
fn open_editor(file: &Path) -> Result<()> {
    use std::os::windows::process::CommandExt;
    let editor = ["VISUAL", "EDITOR"].iter().filter_map(|n| std::env::var(n).ok()).find(|v| !v.trim().is_empty());
    let status = match &editor {
        Some(editor) => Command::new(r"C:\Windows\System32\cmd.exe")
            .raw_arg(format!("/d /s /c \"{editor} \"{}\"\"", file.display())).status(),
        None => Command::new(r"C:\Windows\System32\notepad.exe").arg(file).status(),
    };
    match status {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("the editor ended with {status}")),
        Err(e) => Err(format!("starting the editor: {e}")),
    }
}

/// Whether the configuration in a folder evaluates.
fn evaluates(folder: &Path) -> bool {
    let main = folder.join(paths::configuration().file_name().unwrap_or_default());
    paths::nova_nix().arg("instantiate").arg(main).args(["--store", "daemon"])
        .stdout(std::process::Stdio::null()).status().is_ok_and(|s| s.success())
}

/// Whether to go on, which only somebody at a terminal can say.
fn again() -> bool {
    if !std::io::stdin().is_terminal() {
        return false;
    }
    print!("edit it again? [Y/n] ");
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    let read = std::io::stdin().lock().read_line(&mut answer).unwrap_or(0);
    read > 0 && !answer.trim().to_lowercase().starts_with('n')
}

pub fn edit(name: Option<&str>) -> Result<()> {
    let main = paths::configuration();
    let name = checked_name(name.unwrap_or(main.file_name().and_then(|n| n.to_str()).unwrap_or_default()))?;
    let folder = copied(name)?;
    let file = folder.join(name);
    let before = std::fs::read(paths::configuration_dir().join(name)).ok();
    let kept = |why: String| format!("{why}\nnothing has changed; what you wrote is in {}", file.display());
    let text = loop {
        open_editor(&file).map_err(kept)?;
        let text = std::fs::read(&file).map_err(|e| kept(format!("reading it: {e}")))?;
        if before.as_ref() == Some(&text) {
            let _ = std::fs::remove_dir_all(&folder);
            println!("{name} is as it was");
            return Ok(());
        }
        println!("checking that the configuration evaluates");
        if evaluates(&folder) {
            break text;
        }
        if !again() {
            return Err(kept("the configuration does not evaluate".into()));
        }
    };
    let hash = win::sha256(&text)?;
    let shown = file.display().to_string();
    if elevate::held() {
        install(name, &shown, &hash).map_err(kept)?;
    } else if elevate::ask(&["install", name, &shown, &hash]).map_err(kept)? != 0 {
        return Err(kept(format!("{name} was not saved")));
    }
    let _ = std::fs::remove_dir_all(&folder);
    println!("saved {}; `novaos-rebuild switch` brings the PC to it", paths::configuration_dir().join(name).display());
    Ok(())
}

/// Puts a file in place, with rights: the one whose contents were checked, which
/// is read once, so that what was compared is what is written.
pub fn install(name: &str, from: &str, hash: &str) -> Result<()> {
    let name = checked_name(name)?;
    let text = std::fs::read(from).map_err(|e| format!("reading {from}: {e}"))?;
    if win::sha256(&text)? != hash {
        return Err(format!("{from} was changed after it was checked"));
    }
    paths::make_configuration_dir()?;
    let text = String::from_utf8(text).map_err(|_| format!("{name} is not UTF-8"))?;
    paths::write_whole(&paths::configuration_dir().join(name), &text)?;
    win::owned_by_administrators(&paths::configuration_dir().join(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_names_are_edited() {
        assert!(checked_name("configuration.nix").is_ok() && checked_name("web-2.nix").is_ok());
        for bad in [r"..\x.nix", "a/b.nix", "C:x.nix", ".nix", "web", "web.nix ", ""] {
            assert!(checked_name(bad).is_err(), "{bad}");
        }
    }
}
