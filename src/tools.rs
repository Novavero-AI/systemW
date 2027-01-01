//! The commands on the PATH of every user: `C:\Program Files\systemw\bin` is a
//! link to the folder of the version in force.
use crate::win::{describe, wide};
use crate::{paths, Result};
use std::path::Path;
use std::ptr::null_mut;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE};

const ENVIRONMENT: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";

fn is(entry: &str, folder: &str) -> bool {
    entry.trim_end_matches('\\').eq_ignore_ascii_case(folder)
}

/// The PATH with the folder in it once, at the end where it was not there, or
/// without it. Everything else stays as it is, letter by letter.
fn changed(path: &str, folder: &str, there: bool) -> String {
    if there && path.split(';').any(|e| is(e, folder)) {
        return path.to_owned();
    }
    if there {
        let between = if path.is_empty() || path.ends_with(';') { "" } else { ";" };
        return format!("{path}{between}{folder}");
    }
    path.split(';').filter(|e| !is(e, folder)).collect::<Vec<_>>().join(";")
}

/// The machine's PATH as it is stored, with its %NAMES%, and the type it has.
fn read(key: HKEY) -> Result<(String, u32)> {
    let mut size = 0;
    let mut kind = 0;
    let name = wide("Path");
    let code = unsafe { RegQueryValueExW(key, name.as_ptr(), null_mut(), &mut kind, null_mut(), &mut size) };
    if code != 0 {
        return Err(describe("reading the machine's PATH", code));
    }
    if kind != REG_SZ && kind != REG_EXPAND_SZ {
        return Err("the machine's PATH is not a text; it is left as it is".into());
    }
    let mut buffer = vec![0u16; size as usize / 2 + 1];
    let code = unsafe { RegQueryValueExW(key, name.as_ptr(), null_mut(), &mut kind, buffer.as_mut_ptr() as _, &mut size) };
    if code != 0 {
        return Err(describe("reading the machine's PATH", code));
    }
    buffer.truncate(size as usize / 2);
    while buffer.last() == Some(&0) {
        buffer.pop();
    }
    let text = String::from_utf16(&buffer).map_err(|_| "the machine's PATH is not valid text; it is left as it is")?;
    Ok((text, kind))
}

fn on_path(there: bool) -> Result<()> {
    let folder = paths::tools().display().to_string();
    let mut key = null_mut();
    let code = unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, wide(ENVIRONMENT).as_ptr(), 0, KEY_READ | KEY_SET_VALUE, &mut key) };
    if code != 0 {
        return Err(describe("opening the machine's environment", code));
    }
    let done = read(key).and_then(|(old, kind)| {
        let new = changed(&old, &folder, there);
        if new == old {
            return Ok(false);
        }
        let text = wide(&new);
        let code = unsafe { RegSetValueExW(key, wide("Path").as_ptr(), 0, kind, text.as_ptr() as _, text.len() as u32 * 2) };
        if code == 0 { Ok(true) } else { Err(describe("writing the machine's PATH", code)) }
    });
    unsafe { RegCloseKey(key) };
    if done? {
        // So that Explorer gives the new PATH to the terminals it starts.
        let what = wide("Environment");
        unsafe { SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, what.as_ptr() as _, SMTO_ABORTIFHUNG, 1000, null_mut()) };
        if there {
            println!("novaos-rebuild, systemctl and journalctl are on the PATH of new terminals");
        }
    }
    Ok(())
}

/// Removes the link, never what it leads to, nor a folder that is no link.
fn unlink(link: &Path) -> Result<()> {
    match std::fs::symlink_metadata(link) {
        Err(_) => Ok(()),
        Ok(m) if !m.is_symlink() => Err(format!("{} is not a link that systemw made", link.display())),
        Ok(_) => std::fs::remove_dir(link).map_err(|e| format!("removing {}: {e}", link.display())),
    }
}

/// Gives every user the commands of a version.
pub fn provide(version: &Path) -> Result<()> {
    let link = paths::tools();
    if std::fs::read_link(&link).ok().as_deref() != Some(version) {
        unlink(&link)?;
        std::os::windows::fs::symlink_dir(version, &link).map_err(|e| format!("making {}: {e}", link.display()))?;
    }
    on_path(true)
}

pub fn remove() -> Result<()> {
    on_path(false)?;
    unlink(&paths::tools())
}

#[cfg(test)]
mod tests {
    use super::changed;

    #[test]
    fn the_path_keeps_everything_else() {
        let old = r"%SystemRoot%\system32;C:\Program Files\Git\cmd";
        let new = changed(old, r"C:\n\bin", true);
        assert_eq!(new, r"%SystemRoot%\system32;C:\Program Files\Git\cmd;C:\n\bin");
        assert_eq!(changed(&new, r"c:\N\bin", true), new);
        assert_eq!(changed(&new, r"C:\n\bin", false), old);
        assert_eq!(changed(r"a;;b;C:\n\bin\", r"C:\n\bin", false), "a;;b");
        assert_eq!(changed("a;", "b", true), "a;b");
    }
}
