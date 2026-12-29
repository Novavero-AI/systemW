//! Small helpers over the Win32 API.
use crate::Result;
use std::path::Path;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, LocalFree, HANDLE};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
    GetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{
    LookupAccountNameW, OWNER_SECURITY_INFORMATION, PSID, SECURITY_ATTRIBUTES,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateDirectoryW, GetFileAttributesW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    INVALID_FILE_ATTRIBUTES,
};

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub unsafe fn from_wide(pointer: *const u16) -> String {
    if pointer.is_null() {
        return String::new();
    }
    let mut length = 0;
    while *pointer.add(length) != 0 {
        length += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(pointer, length))
}

pub fn error_code() -> u32 {
    unsafe { GetLastError() }
}

pub fn describe(what: &str, code: u32) -> String {
    format!("{what}: {}", std::io::Error::from_raw_os_error(code as i32))
}

pub fn failed(what: &str) -> String {
    describe(what, error_code())
}

/// A kernel handle, closed when dropped.
pub struct Owned(pub HANDLE);
unsafe impl Send for Owned {}
unsafe impl Sync for Owned {}
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

unsafe fn sid_text(sid: PSID) -> Result<String> {
    let mut text = null_mut();
    if ConvertSidToStringSidW(sid, &mut text) == 0 {
        return Err(failed("ConvertSidToStringSid"));
    }
    let owned = from_wide(text);
    LocalFree(text as _);
    Ok(owned)
}

/// The SID of an account, as text.
pub fn account_sid(account: &str) -> Result<String> {
    let name = wide(account);
    let mut sid = [0u64; 16];
    let mut domain = [0u16; 256];
    let (mut sid_size, mut domain_size, mut kind) = (128u32, 256u32, 0);
    unsafe {
        if LookupAccountNameW(
            null(), name.as_ptr(), sid.as_mut_ptr() as _, &mut sid_size,
            domain.as_mut_ptr(), &mut domain_size, &mut kind,
        ) == 0
        {
            return Err(failed(&format!("looking up the account {account}")));
        }
        sid_text(sid.as_mut_ptr() as _)
    }
}

fn owner_of(path: &str) -> Result<String> {
    let name = wide(path);
    let (mut owner, mut descriptor) = (null_mut(), null_mut());
    unsafe {
        let code = GetNamedSecurityInfoW(
            name.as_ptr(), SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION,
            &mut owner, null_mut(), null_mut(), null_mut(), &mut descriptor,
        );
        if code != 0 {
            return Err(describe(&format!("reading the owner of {path}"), code));
        }
        let text = sid_text(owner);
        LocalFree(descriptor);
        text
    }
}

const SYSTEM: &str = "S-1-5-18";
const ADMINISTRATORS: &str = "S-1-5-32-544";

/// Makes a directory with the access list `sddl` gives. One that is there is
/// kept only if it is a real directory that SYSTEM or Administrators own: any
/// user can create folders in ProgramData, and one of theirs must not be used.
pub fn protected_dir(path: &Path, sddl: &str) -> Result<()> {
    let shown = path.display().to_string();
    let name = wide(&shown);
    let descriptor_text = wide(sddl);
    unsafe {
        let mut descriptor = null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            descriptor_text.as_ptr(), SDDL_REVISION_1, &mut descriptor, null_mut(),
        ) == 0
        {
            return Err(failed("reading an access list"));
        }
        let attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let made = CreateDirectoryW(name.as_ptr(), &attributes) != 0;
        let code = error_code();
        LocalFree(descriptor);
        if made {
            return Ok(());
        }
        if code != 183 {
            return Err(describe(&format!("creating {shown}"), code));
        }
        let found = GetFileAttributesW(name.as_ptr());
        if found == INVALID_FILE_ATTRIBUTES
            || found & FILE_ATTRIBUTE_DIRECTORY == 0
            || found & FILE_ATTRIBUTE_REPARSE_POINT != 0
        {
            return Err(format!("{shown} is not a plain directory"));
        }
    }
    let owner = owner_of(&shown)?;
    if owner != SYSTEM && owner != ADMINISTRATORS {
        return Err(format!("{shown} is owned by {owner}, not by SYSTEM or Administrators; move it away"));
    }
    Ok(())
}

use crate::calendar::Civil;
use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, HKEY_LOCAL_MACHINE, KEY_READ, REG_CREATED_NEW_KEY, REG_OPTION_VOLATILE,
};
use windows_sys::Win32::System::Time::{
    FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime, TzSpecificLocalTimeToSystemTime,
};

/// 1601 to 1970, in milliseconds.
const EPOCH_MS: u64 = 11_644_473_600_000;

/// Milliseconds since 1970, UTC.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

pub fn local_time(ms: u64) -> Civil {
    let ticks = (ms + EPOCH_MS) * 10_000;
    let file = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let t = unsafe {
        let (mut utc, mut local): (SYSTEMTIME, SYSTEMTIME) = (std::mem::zeroed(), std::mem::zeroed());
        FileTimeToSystemTime(&file, &mut utc);
        SystemTimeToTzSpecificLocalTime(null(), &utc, &mut local);
        local
    };
    Civil {
        year: t.wYear as i64, month: t.wMonth as u32, day: t.wDay as u32,
        hour: t.wHour as u32, minute: t.wMinute as u32, second: t.wSecond as u32,
    }
}

pub fn utc_ms(c: Civil) -> u64 {
    let local = SYSTEMTIME {
        wYear: c.year as u16, wMonth: c.month as u16, wDayOfWeek: 0, wDay: c.day as u16,
        wHour: c.hour as u16, wMinute: c.minute as u16, wSecond: c.second as u16, wMilliseconds: 0,
    };
    unsafe {
        let mut utc: SYSTEMTIME = std::mem::zeroed();
        let mut file: FILETIME = std::mem::zeroed();
        TzSpecificLocalTimeToSystemTime(null(), &local, &mut utc);
        SystemTimeToFileTime(&utc, &mut file);
        (((file.dwHighDateTime as u64) << 32 | file.dwLowDateTime as u64) / 10_000).saturating_sub(EPOCH_MS)
    }
}

/// Whether this is the first call since Windows started: a volatile key is gone
/// after a restart.
pub fn first_since_boot() -> bool {
    let (mut key, mut how) = (null_mut(), 0);
    unsafe {
        let code = RegCreateKeyExW(HKEY_LOCAL_MACHINE, wide(r"SOFTWARE\systemw-booted").as_ptr(), 0, null(),
            REG_OPTION_VOLATILE, KEY_READ, null(), &mut key, &mut how);
        if code != 0 {
            return false;
        }
        RegCloseKey(key);
    }
    how == REG_CREATED_NEW_KEY
}
