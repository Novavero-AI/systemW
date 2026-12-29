//! The rights of an administrator, asked for through Windows' prompt. The process
//! that Windows starts with them joins the console of the one that asked, so its
//! words are read in the same window.
use crate::child::quote;
use crate::win::{describe, error_code, failed, wide, Owned};
use crate::Result;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{ERROR_CANCELLED, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Security::{GetTokenInformation, TokenElevation, SECURITY_ATTRIBUTES, TOKEN_ELEVATION, TOKEN_QUERY};
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows_sys::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
use windows_sys::Win32::System::Console::{
    AttachConsole, FreeConsole, GetConsoleWindow, SetConsoleCtrlHandler, SetStdHandle, ATTACH_PARENT_PROCESS,
    STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetExitCodeProcess, OpenProcessToken, WaitForSingleObject, INFINITE,
};
use windows_sys::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

/// The first argument of the process that was started with rights.
pub const WITH_RIGHTS: &str = "--with-rights";
/// What it exits with where it could not begin, so that nobody read its words.
const NOT_BEGUN: u32 = 0x2000_0001;

/// Whether this process has an administrator's rights.
pub fn held() -> bool {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let token = Owned(token);
        let (mut elevation, mut size) = (TOKEN_ELEVATION { TokenIsElevated: 0 }, 0);
        let bytes = std::mem::size_of::<TOKEN_ELEVATION>() as u32;
        GetTokenInformation(token.0, TokenElevation, &mut elevation as *mut _ as _, bytes, &mut size) != 0
            && elevation.TokenIsElevated != 0
    }
}

/// Runs this program again with rights and these arguments, and answers its exit
/// status. The words of the run go to the console, also where this process's are
/// redirected.
pub fn ask(arguments: &[&str]) -> Result<u32> {
    let program = std::env::current_exe().map_err(|e| format!("finding this program: {e}"))?.display().to_string();
    let line: Vec<String> = [WITH_RIGHTS].iter().chain(arguments).map(|a| quote(a)).collect();
    let (verb, program, line) = (wide("runas"), wide(&program), wide(&line.join(" ")));
    unsafe {
        let com = CoInitializeEx(null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32);
        let mut asked: SHELLEXECUTEINFOW = std::mem::zeroed();
        asked.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        asked.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
        asked.hwnd = GetConsoleWindow();
        asked.lpVerb = verb.as_ptr();
        asked.lpFile = program.as_ptr();
        asked.lpParameters = line.as_ptr();
        asked.nShow = SW_HIDE;
        let started = ShellExecuteExW(&mut asked) != 0;
        let code = error_code();
        if com >= 0 {
            CoUninitialize();
        }
        if !started && code == ERROR_CANCELLED {
            return Err("the rights of an administrator were not given; nothing has changed".into());
        }
        if !started || asked.hProcess.is_null() {
            return Err(describe("asking for the rights of an administrator", code));
        }
        let process = Owned(asked.hProcess);
        // Ctrl-C is for the run with rights, whose end this one waits for.
        SetConsoleCtrlHandler(None, 1);
        WaitForSingleObject(process.0, INFINITE);
        SetConsoleCtrlHandler(None, 0);
        let mut status = 0;
        if GetExitCodeProcess(process.0, &mut status) == 0 {
            return Err(failed("reading how the run with rights ended"));
        }
        if status == NOT_BEGUN {
            return Err("the run with rights could not begin; run this in a window that runs as administrator".into());
        }
        Ok(status)
    }
}

/// Begins the run with rights: joins the console of the process that asked. Ends
/// the process where it has no rights, which would otherwise ask for ever.
pub fn begin() {
    if !held() || join_console().is_err() {
        std::process::exit(NOT_BEGUN as i32);
    }
}

fn join_console() -> Result<()> {
    unsafe {
        FreeConsole();
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            return Err(failed("joining the console"));
        }
        for (name, which) in [("CONIN$", &[STD_INPUT_HANDLE][..]), ("CONOUT$", &[STD_OUTPUT_HANDLE, STD_ERROR_HANDLE][..])] {
            // Inherited, so that nova-nix writes there too.
            let attributes = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: null_mut(), bInheritHandle: 1,
            };
            let handle = CreateFileW(wide(name).as_ptr(), GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE,
                &attributes, OPEN_EXISTING, 0, null_mut());
            if handle == INVALID_HANDLE_VALUE {
                return Err(failed("opening the console"));
            }
            for standard in which {
                SetStdHandle(*standard, handle);
            }
        }
    }
    Ok(())
}
