//! A service's program: started in a job object of its own, so that no process
//! it starts outlives it, and asked to stop with Ctrl-Break before it is ended.
use crate::svc::Stop;
use crate::win::{failed, wide, Owned};
use crate::Result;
use std::collections::BTreeMap;
use std::fs::File;
use std::mem::size_of;
use std::os::windows::io::FromRawHandle;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    SetHandleInformation, GENERIC_READ, GENERIC_WRITE, HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE,
    WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::NetworkManagement::IpHelper::{GetExtendedTcpTable, TCP_TABLE_OWNER_PID_LISTENER};
use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows_sys::Win32::System::Console::{GenerateConsoleCtrlEvent, CTRL_BREAK_EVENT};
use windows_sys::Win32::System::JobObjects::{
    CreateJobObjectW, IsProcessInJob, JobObjectExtendedLimitInformation, SetInformationJobObject,
    TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess,
    InitializeProcThreadAttributeList, OpenProcess, UpdateProcThreadAttribute, WaitForMultipleObjects,
    WaitForSingleObject, CREATE_NEW_PROCESS_GROUP, CREATE_UNICODE_ENVIRONMENT,
    EXTENDED_STARTUPINFO_PRESENT, INFINITE, PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_JOB_LIST, STARTF_USESTDHANDLES,
    STARTUPINFOEXW,
};

/// How often a stop that is under way is reported.
const STOP_TICK_MS: u32 = 500;

/// One argument, quoted as CommandLineToArgvW and the C runtime read it.
pub fn quote(argument: &str) -> String {
    if !argument.is_empty() && !argument.contains([' ', '\t', '\n', '\x0b', '"']) {
        return argument.to_owned();
    }
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in argument.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', slashes * 2 + 1));
                slashes = 0;
                out.push('"');
                continue;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', slashes));
                slashes = 0;
                out.push(c);
                continue;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', slashes * 2));
    out.push('"');
    out
}

/// The program, spelled as Windows spells a path.
fn program_path(argv: &[String]) -> String {
    argv[0].replace('/', "\\")
}

/// The program is always quoted, so Windows never guesses where its path ends.
pub fn command_line(argv: &[String]) -> String {
    let mut parts = vec![format!("\"{}\"", program_path(argv))];
    parts.extend(argv[1..].iter().map(|a| quote(a)));
    parts.join(" ")
}

/// This process's environment with `changes` made; names match in any case.
fn environment_block(changes: &BTreeMap<String, String>) -> Vec<u16> {
    let mut all: BTreeMap<String, (String, String)> = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .map(|(k, v)| (k.to_uppercase(), (k, v)))
        .collect();
    for (k, v) in changes {
        all.insert(k.to_uppercase(), (k.clone(), v.clone()));
    }
    let mut block: Vec<u16> = all.values().flat_map(|(k, v)| wide(&format!("{k}={v}"))).collect();
    block.push(0);
    block
}

fn output_pipe() -> Result<(File, Owned)> {
    let (mut read, mut write): (HANDLE, HANDLE) = (null_mut(), null_mut());
    unsafe {
        if CreatePipe(&mut read, &mut write, null(), 0) == 0 {
            return Err(failed("CreatePipe"));
        }
        let (read, write) = (File::from_raw_handle(read as _), Owned(write));
        if SetHandleInformation(write.0, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) == 0 {
            return Err(failed("SetHandleInformation"));
        }
        Ok((read, write))
    }
}

fn null_device() -> Result<Owned> {
    let inherit = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: null_mut(),
        bInheritHandle: 1,
    };
    let handle = unsafe {
        CreateFileW(wide("NUL").as_ptr(), GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE,
            &inherit, OPEN_EXISTING, 0, null_mut())
    };
    if handle == INVALID_HANDLE_VALUE { Err(failed("opening NUL")) } else { Ok(Owned(handle)) }
}

fn new_job() -> Result<Owned> {
    unsafe {
        let job = CreateJobObjectW(null(), null());
        if job.is_null() {
            return Err(failed("CreateJobObject"));
        }
        let job = Owned(job);
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(job.0, JobObjectExtendedLimitInformation, &limits as *const _ as _,
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32) == 0
        {
            return Err(failed("SetInformationJobObject"));
        }
        Ok(job)
    }
}

/// A program that is started. Dropping it ends it and all it started.
pub struct Started {
    process: Owned,
    pub pid: u32,
    job: Owned,
    output: Option<(File, File)>,
}

/// Starts a program, its output going to pipes, or nowhere unless `piped`.
pub fn start(argv: &[String], environment: &BTreeMap<String, String>, directory: &Path, piped: bool) -> Result<Started> {
    let job = new_job()?;
    let input = null_device()?;
    let (output, out_write, err_write) = if piped {
        let (out, out_write) = output_pipe()?;
        let (err, err_write) = output_pipe()?;
        (Some((out, err)), out_write, err_write)
    } else {
        (None, null_device()?, null_device()?)
    };
    let handles = [input.0, out_write.0, err_write.0];
    let jobs = [job.0];
    let mut line = wide(&command_line(argv));
    let block = environment_block(environment);
    let directory = wide(&directory.display().to_string());
    unsafe {
        let mut size = 0;
        InitializeProcThreadAttributeList(null_mut(), 2, 0, &mut size);
        let mut storage = vec![0usize; size.div_ceil(size_of::<usize>())];
        let list = storage.as_mut_ptr() as _;
        if InitializeProcThreadAttributeList(list, 2, 0, &mut size) == 0 {
            return Err(failed("InitializeProcThreadAttributeList"));
        }
        // The program is in the job from its first instruction, and inherits
        // these three handles and no other.
        let set = UpdateProcThreadAttribute(list, 0, PROC_THREAD_ATTRIBUTE_JOB_LIST as usize,
                jobs.as_ptr() as _, std::mem::size_of_val(&jobs), null_mut(), null()) != 0
            && UpdateProcThreadAttribute(list, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                handles.as_ptr() as _, std::mem::size_of_val(&handles), null_mut(), null()) != 0;
        if !set {
            let why = failed("UpdateProcThreadAttribute");
            DeleteProcThreadAttributeList(list);
            return Err(why);
        }
        let mut startup: STARTUPINFOEXW = std::mem::zeroed();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = input.0;
        startup.StartupInfo.hStdOutput = out_write.0;
        startup.StartupInfo.hStdError = err_write.0;
        startup.lpAttributeList = list;
        let mut made: PROCESS_INFORMATION = std::mem::zeroed();
        let started = CreateProcessW(wide(&program_path(argv)).as_ptr(), line.as_mut_ptr(), null(), null(), 1,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | CREATE_NEW_PROCESS_GROUP,
            block.as_ptr() as _, directory.as_ptr(), &startup.StartupInfo, &mut made);
        let why = if started == 0 { failed(&format!("starting {}", argv[0])) } else { String::new() };
        DeleteProcThreadAttributeList(list);
        if started == 0 {
            return Err(why);
        }
        drop(Owned(made.hThread));
        Ok(Started { process: Owned(made.hProcess), pid: made.dwProcessId, job, output })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    /// The program ended by itself, with this exit code.
    Exited(u32),
    StopAsked,
    TimedOut,
}

impl Started {
    pub fn take_output(&mut self) -> Option<(File, File)> {
        self.output.take()
    }

    /// Waits for the program to end or `stop` to be set, whichever is first.
    pub fn wait(&self, stop: &Stop, longest: Option<Duration>) -> Event {
        let handles = [self.process.0, stop.0 .0];
        let ms = longest.map_or(INFINITE, |d| d.as_millis() as u32);
        unsafe {
            match WaitForMultipleObjects(2, handles.as_ptr(), 0, ms) {
                WAIT_OBJECT_0 => {
                    let mut code = 0;
                    GetExitCodeProcess(self.process.0, &mut code);
                    Event::Exited(code)
                }
                WAIT_TIMEOUT => Event::TimedOut,
                _ => Event::StopAsked,
            }
        }
    }

    /// Asks the program to stop. Answers whether it did in time; `waiting` is
    /// called while it is waited for.
    pub fn ask_to_stop(&self, longest: Duration, waiting: impl Fn()) -> bool {
        unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, self.pid) };
        let deadline = Instant::now() + longest;
        loop {
            waiting();
            if unsafe { WaitForSingleObject(self.process.0, STOP_TICK_MS) } == WAIT_OBJECT_0 {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
        }
    }

    /// Ends the program and everything it started.
    pub fn end(&self) {
        unsafe { TerminateJobObject(self.job.0, 1) };
    }

    /// Whether one of the program's processes listens on a TCP port.
    pub fn listens_on(&self, port: u16) -> bool {
        listeners(port).into_iter().any(|pid| unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                return false;
            }
            let process = Owned(process);
            let mut inside = 0;
            IsProcessInJob(process.0, self.job.0, &mut inside) != 0 && inside != 0
        })
    }
}

/// The processes that listen on a port, on IPv4 or IPv6.
pub fn listeners(port: u16) -> Vec<u32> {
    fn table(family: u32) -> Vec<u32> {
        let mut size = 16 * 1024u32;
        for _ in 0..8 {
            let mut words = vec![0u32; (size as usize).div_ceil(4)];
            let code = unsafe {
                GetExtendedTcpTable(words.as_mut_ptr() as _, &mut size, 0, family, TCP_TABLE_OWNER_PID_LISTENER, 0)
            };
            match code {
                0 => return words,
                122 => size += 4 * 1024,
                _ => break,
            }
        }
        vec![0]
    }
    // A port is in network order in the low half of its word.
    let same = |word: u32| u16::from_be(word as u16) == port;
    let v4 = table(AF_INET as u32);
    let v6 = table(AF_INET6 as u32);
    // Rows after the count: state, address, port, peer, peer port, pid; and for
    // IPv6 address (4), scope, port, peer (4), scope, port, state, pid.
    let of_v4 = v4[1..].chunks_exact(6).take(v4[0] as usize).filter(|r| same(r[2])).map(|r| r[5]);
    let of_v6 = v6[1..].chunks_exact(14).take(v6[0] as usize).filter(|r| same(r[5])).map(|r| r[13]);
    of_v4.chain(of_v6).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_who_listens() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0");
        // A sandboxed build has no sockets.
        let Ok(listener) = listener else { return };
        assert_eq!(listeners(listener.local_addr().unwrap().port()), [std::process::id()]);
    }

    #[test]
    fn the_program_is_quoted_with_backslashes() {
        let argv = ["C:/nix/store/x/a.exe", "--at", "/keep/this"].map(String::from);
        assert_eq!(command_line(&argv), r#""C:\nix\store\x\a.exe" --at /keep/this"#);
    }

    #[test]
    fn quotes_as_the_c_runtime_reads() {
        for (given, quoted) in [
            ("plain", "plain"), ("", "\"\""), ("a b", "\"a b\""), (r"C:\a b\", r#""C:\a b\\""#),
            ("say \"hi\"", r#""say \"hi\"""#), (r#"\""#, r#""\\\"""#), (r"C:\x\", r"C:\x\"),
        ] {
            assert_eq!(quote(given), quoted);
        }
    }
}
