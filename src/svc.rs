//! What a program does that the SCM starts: it connects, says how it is, and
//! hears that it is to stop.
use crate::win::{failed, wide, Owned};
use crate::Result;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::{ERROR_CALL_NOT_IMPLEMENTED, NO_ERROR, WAIT_OBJECT_0};
use windows_sys::Win32::System::Services::*;
use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};

/// How long the SCM is told that the next report may take.
const HINT_MS: u32 = 5_000;
const ERROR_SERVICE_SPECIFIC_ERROR: u32 = 1066;

type Work = Box<dyn Fn(Vec<String>, &Stop) -> u32 + Send + Sync>;

/// Set once the service is asked to stop.
pub struct Stop(pub Owned);
impl Stop {
    pub fn new() -> Result<Stop> {
        let event = unsafe { CreateEventW(null(), 1, 0, null()) };
        if event.is_null() { Err(failed("CreateEvent")) } else { Ok(Stop(Owned(event))) }
    }
    pub fn set(&self) {
        unsafe { SetEvent(self.0 .0) };
    }
    /// Waits, and answers whether the service was asked to stop.
    pub fn wait(&self, ms: u32) -> bool {
        unsafe { WaitForSingleObject(self.0 .0, ms) == WAIT_OBJECT_0 }
    }
}

struct Service {
    work: Work,
    stop: Stop,
    stoppable: bool,
}
struct Reporter(SERVICE_STATUS_HANDLE);
unsafe impl Send for Reporter {}
unsafe impl Sync for Reporter {}

static SERVICE: OnceLock<Service> = OnceLock::new();
static REPORTER: OnceLock<Reporter> = OnceLock::new();
static CHECKPOINT: AtomicU32 = AtomicU32::new(0);

fn report(state: u32, failure: u32) {
    let stoppable = SERVICE.get().is_some_and(|s| s.stoppable);
    // A service that is starting can be asked to stop too.
    let accepted = matches!(state, SERVICE_RUNNING | SERVICE_START_PENDING) && stoppable;
    let pending = matches!(state, SERVICE_START_PENDING | SERVICE_STOP_PENDING);
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: if accepted { SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_PRESHUTDOWN } else { 0 },
        dwWin32ExitCode: if failure != 0 { ERROR_SERVICE_SPECIFIC_ERROR } else { NO_ERROR },
        dwServiceSpecificExitCode: failure,
        dwCheckPoint: if pending { CHECKPOINT.fetch_add(1, Ordering::Relaxed) + 1 } else { 0 },
        dwWaitHint: if pending { HINT_MS } else { 0 },
    };
    if let Some(reporter) = REPORTER.get() {
        unsafe { SetServiceStatus(reporter.0, &status) };
    }
}

pub fn starting() {
    report(SERVICE_START_PENDING, 0);
}
pub fn running() {
    report(SERVICE_RUNNING, 0);
}
pub fn stopping() {
    report(SERVICE_STOP_PENDING, 0);
}

unsafe extern "system" fn control(code: u32, _: u32, _: *mut core::ffi::c_void, _: *mut core::ffi::c_void) -> u32 {
    match code {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_PRESHUTDOWN => {
            if let Some(service) = SERVICE.get() {
                service.stop.set();
            }
            NO_ERROR
        }
        SERVICE_CONTROL_INTERROGATE => NO_ERROR,
        _ => ERROR_CALL_NOT_IMPLEMENTED,
    }
}

unsafe extern "system" fn service_main(count: u32, arguments: *mut *mut u16) {
    let handle = RegisterServiceCtrlHandlerExW(wide("").as_ptr(), Some(control), null());
    if handle.is_null() {
        return;
    }
    let _ = REPORTER.set(Reporter(handle));
    starting();
    let arguments = (1..count as usize).map(|i| crate::win::from_wide(*arguments.add(i))).collect();
    let service = SERVICE.get().expect("set before the dispatcher starts");
    report(SERVICE_STOPPED, (service.work)(arguments, &service.stop));
}

/// Runs `work` as the service the SCM started this process for, with the
/// arguments of the start. It answers the service's exit code, 0 being success.
pub fn run(stoppable: bool, work: impl Fn(Vec<String>, &Stop) -> u32 + Send + Sync + 'static) -> Result<()> {
    let _ = SERVICE.set(Service { work: Box::new(work), stop: Stop::new()?, stoppable });
    let mut name = wide("");
    let table = [
        SERVICE_TABLE_ENTRYW { lpServiceName: name.as_mut_ptr(), lpServiceProc: Some(service_main) },
        SERVICE_TABLE_ENTRYW { lpServiceName: null_mut(), lpServiceProc: None },
    ];
    if unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) } == 0 {
        return Err(format!("{}; Windows starts this program as a service", failed("connecting to the Service Control Manager")));
    }
    Ok(())
}
