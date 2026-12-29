//! The Service Control Manager.
use crate::win::{describe, error_code, failed, from_wide, wide};
use crate::Result;
use std::collections::BTreeMap;
use std::mem::size_of;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::Services::*;

const SERVICES: &str = r"SYSTEM\CurrentControlSet\Services";
/// The value that says a service is ours: the path of its unit file.
const MARKER: &str = "SystemwUnit";
const NOT_FOUND: u32 = 1060;
const POLL: Duration = Duration::from_millis(100);
/// A service that is starting and has said nothing for this long hangs.
const STALLED: Duration = Duration::from_secs(30);

pub struct Scm(SC_HANDLE);
impl Drop for Scm {
    fn drop(&mut self) {
        unsafe { CloseServiceHandle(self.0) };
    }
}

pub struct Service {
    handle: SC_HANDLE,
    pub name: String,
}
impl Drop for Service {
    fn drop(&mut self) {
        unsafe { CloseServiceHandle(self.handle) };
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Status {
    pub state: u32,
    pub pid: u32,
    pub exit: u32,
    pub specific: u32,
    /// Moves on while a service that is starting or stopping gets on with it.
    pub checkpoint: u32,
}

impl Status {
    pub fn word(&self) -> &'static str {
        match self.state {
            SERVICE_RUNNING => "running",
            SERVICE_STOPPED => "stopped",
            SERVICE_START_PENDING => "starting",
            SERVICE_STOP_PENDING => "stopping",
            _ => "paused",
        }
    }

    /// Why a stopped service stopped, or nothing where it was asked to.
    pub fn reason(&self) -> Option<String> {
        match (self.state, self.exit) {
            (SERVICE_STOPPED, 0) => None,
            (SERVICE_STOPPED, 1077) => Some("not started since the last boot".into()),
            (SERVICE_STOPPED, 1066) => Some(format!("its program ended with exit code {}", self.specific)),
            (SERVICE_STOPPED, code) => Some(describe("Windows says", code)),
            _ => None,
        }
    }
}

/// What a service is registered as.
pub struct Registration {
    pub name: String,
    pub display: String,
    pub description: String,
    pub command: String,
    pub account: String,
    pub dependencies: Vec<String>,
    /// Whether Windows starts it at boot.
    pub at_boot: bool,
    pub stop_timeout: Duration,
    pub unit_file: String,
}

fn start_type(r: &Registration) -> u32 {
    if r.at_boot { SERVICE_AUTO_START } else { SERVICE_DEMAND_START }
}

fn double_wide(items: &[String]) -> Vec<u16> {
    let mut out: Vec<u16> = items.iter().flat_map(|i| wide(i)).collect();
    if items.is_empty() {
        out.push(0);
    }
    out.push(0);
    out
}

impl Scm {
    pub fn open(create: bool) -> Result<Scm> {
        let access = SC_MANAGER_CONNECT | if create { SC_MANAGER_CREATE_SERVICE } else { 0 };
        let handle = unsafe { OpenSCManagerW(null(), null(), access) };
        if handle.is_null() { Err(failed("opening the Service Control Manager")) } else { Ok(Scm(handle)) }
    }

    /// Nothing where there is no such service.
    pub fn service(&self, name: &str, access: u32) -> Result<Option<Service>> {
        let handle = unsafe { OpenServiceW(self.0, wide(name).as_ptr(), access) };
        if !handle.is_null() {
            return Ok(Some(Service { handle, name: name.into() }));
        }
        match error_code() {
            NOT_FOUND => Ok(None),
            code => Err(describe(&format!("opening the service {name}"), code)),
        }
    }

    pub fn need(&self, name: &str, access: u32) -> Result<Service> {
        self.service(name, access)?.ok_or(format!("there is no service {name}"))
    }

    pub fn status(&self, name: &str) -> Result<Status> {
        self.need(name, SERVICE_QUERY_STATUS)?.status()
    }

    pub fn create(&self, r: &Registration) -> Result<()> {
        let handle = unsafe {
            CreateServiceW(self.0, wide(&r.name).as_ptr(), wide(&r.display).as_ptr(), SERVICE_ALL_ACCESS,
                SERVICE_WIN32_OWN_PROCESS, start_type(r), SERVICE_ERROR_NORMAL,
                wide(&r.command).as_ptr(), null(), null_mut(), double_wide(&r.dependencies).as_ptr(),
                wide(&r.account).as_ptr(), null())
        };
        if handle.is_null() {
            return Err(failed(&format!("creating the service {}", r.name)));
        }
        let service = Service { handle, name: r.name.clone() };
        service.finish(r).inspect_err(|_| {
            unsafe { DeleteService(service.handle) };
        })
    }

    pub fn change(&self, r: &Registration) -> Result<()> {
        let service = self.need(&r.name, SERVICE_ALL_ACCESS)?;
        let changed = unsafe {
            ChangeServiceConfigW(service.handle, SERVICE_WIN32_OWN_PROCESS, start_type(r),
                SERVICE_ERROR_NORMAL, wide(&r.command).as_ptr(), null(), null_mut(),
                double_wide(&r.dependencies).as_ptr(), wide(&r.account).as_ptr(), null(),
                wide(&r.display).as_ptr())
        };
        if changed == 0 {
            return Err(failed(&format!("changing the service {}", r.name)));
        }
        service.finish(r)
    }

    /// Deletes a stopped service, and waits until its name is free.
    pub fn delete(&self, name: &str) -> Result<()> {
        let service = self.need(name, SERVICE_ALL_ACCESS)?;
        if unsafe { DeleteService(service.handle) } == 0 {
            return Err(failed(&format!("deleting the service {name}")));
        }
        drop(service);
        let deadline = Instant::now() + Duration::from_secs(20);
        while self.service(name, SERVICE_QUERY_STATUS)?.is_some() {
            if Instant::now() > deadline {
                return Err(format!("the service {name} is deleted once every program that has it open closes it; close services.msc and Task Manager"));
            }
            std::thread::sleep(POLL);
        }
        Ok(())
    }

    /// Stops a service, and before it each running one that needs it. Answers
    /// those it stopped, in the order they stopped.
    pub fn stop(&self, name: &str) -> Result<Vec<String>> {
        let service = self.need(name, SERVICE_STOP | SERVICE_QUERY_STATUS | SERVICE_ENUMERATE_DEPENDENTS | SERVICE_QUERY_CONFIG)?;
        let mut stopped = Vec::new();
        for dependent in service.running_dependents()? {
            let access = SERVICE_STOP | SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG;
            if self.need(&dependent, access)?.stop_alone()? {
                stopped.push(dependent);
            }
        }
        if service.stop_alone()? {
            stopped.push(name.into());
        }
        Ok(stopped)
    }

    /// Starts a service, and those it needs. Answers whether it was not running.
    pub fn begin(&self, name: &str, arguments: &[String]) -> Result<bool> {
        let service = self.need(name, SERVICE_START)?;
        // Windows puts the name of the service before them.
        let texts: Vec<Vec<u16>> = arguments.iter().map(|a| wide(a)).collect();
        let pointers: Vec<*const u16> = texts.iter().map(|t| t.as_ptr()).collect();
        if unsafe { StartServiceW(service.handle, pointers.len() as u32, pointers.as_ptr()) } != 0 {
            return Ok(true);
        }
        match error_code() {
            1056 => Ok(false),
            code => Err(describe(&format!("starting {name}"), code)),
        }
    }

    /// Starts a service and waits until it runs, or, where it `ends` once its
    /// work is done, until it has done it.
    pub fn start(&self, name: &str, ends: bool) -> Result<()> {
        self.begin(name, &[])?;
        let service = self.need(name, SERVICE_QUERY_STATUS)?;
        let status = service.wait_for(SERVICE_RUNNING)?;
        if status.state == SERVICE_RUNNING || ends && status.state == SERVICE_STOPPED && status.exit == 0 {
            return Ok(());
        }
        Err(format!("{name} is {}{}", status.word(), status.reason().map_or(String::new(), |r| format!(": {r}"))))
    }

    /// The program a service is registered with.
    pub fn command(&self, name: &str) -> Result<String> {
        let service = self.need(name, SERVICE_QUERY_CONFIG)?;
        let mut storage = vec![0u64; 1024];
        let mut needed = 0;
        let config = storage.as_mut_ptr() as *mut QUERY_SERVICE_CONFIGW;
        unsafe {
            if QueryServiceConfigW(service.handle, config, 8192, &mut needed) == 0 {
                return Err(failed(&format!("reading how {name} is registered")));
            }
            Ok(from_wide((*config).lpBinaryPathName))
        }
    }
}

impl Service {
    fn finish(&self, r: &Registration) -> Result<()> {
        unsafe {
            let mut text = wide(&r.description);
            let description = SERVICE_DESCRIPTIONW { lpDescription: text.as_mut_ptr() };
            // The service's own SID is in its token under every account, so that
            // its folders can be granted to it.
            let sid = SERVICE_SID_INFO { dwServiceSidType: SERVICE_SID_TYPE_UNRESTRICTED };
            let shutdown = SERVICE_PRESHUTDOWN_INFO { dwPreshutdownTimeout: r.stop_timeout.as_millis() as u32 + 10_000 };
            // These apply where the host itself crashed.
            let mut actions = [SC_ACTION { Type: SC_ACTION_RESTART, Delay: 5_000 }; 3];
            let recovery = SERVICE_FAILURE_ACTIONSW {
                dwResetPeriod: 3600, lpRebootMsg: null_mut(), lpCommand: null_mut(),
                cActions: 3, lpsaActions: actions.as_mut_ptr(),
            };
            for (level, info) in [
                (SERVICE_CONFIG_DESCRIPTION, &description as *const _ as *const _),
                (SERVICE_CONFIG_SERVICE_SID_INFO, &sid as *const _ as *const _),
                (SERVICE_CONFIG_PRESHUTDOWN_INFO, &shutdown as *const _ as *const _),
                (SERVICE_CONFIG_FAILURE_ACTIONS, &recovery as *const _ as *const _),
            ] {
                if ChangeServiceConfig2W(self.handle, level, info) == 0 {
                    return Err(failed(&format!("setting up the service {} (item {level})", self.name)));
                }
            }
        }
        set_marker(&self.name, &r.unit_file)
    }

    pub fn status(&self) -> Result<Status> {
        unsafe {
            let mut raw: SERVICE_STATUS_PROCESS = std::mem::zeroed();
            let mut needed = 0;
            if QueryServiceStatusEx(self.handle, SC_STATUS_PROCESS_INFO, &mut raw as *mut _ as _,
                size_of::<SERVICE_STATUS_PROCESS>() as u32, &mut needed) == 0
            {
                return Err(failed(&format!("asking how {} is", self.name)));
            }
            Ok(Status {
                state: raw.dwCurrentState, pid: raw.dwProcessId,
                exit: raw.dwWin32ExitCode, specific: raw.dwServiceSpecificExitCode,
                checkpoint: raw.dwCheckPoint,
            })
        }
    }

    /// Waits for a state, or for the service to come to rest in another, for as
    /// long as it gets on.
    fn wait_for(&self, wanted: u32) -> Result<Status> {
        let mut deadline = Instant::now() + STALLED;
        let mut seen = 0;
        loop {
            let status = self.status()?;
            let pending = matches!(status.state, SERVICE_START_PENDING | SERVICE_STOP_PENDING);
            if status.checkpoint != seen {
                seen = status.checkpoint;
                deadline = Instant::now() + STALLED;
            }
            if status.state == wanted || !pending || Instant::now() > deadline {
                return Ok(status);
            }
            std::thread::sleep(POLL);
        }
    }

    fn stop_timeout(&self) -> Duration {
        unsafe {
            let mut info = SERVICE_PRESHUTDOWN_INFO { dwPreshutdownTimeout: 60_000 };
            let mut needed = 0;
            QueryServiceConfig2W(self.handle, SERVICE_CONFIG_PRESHUTDOWN_INFO, &mut info as *mut _ as _,
                size_of::<SERVICE_PRESHUTDOWN_INFO>() as u32, &mut needed);
            Duration::from_millis(info.dwPreshutdownTimeout.max(30_000) as u64)
        }
    }

    /// Whether it was running.
    fn stop_alone(&self) -> Result<bool> {
        // The SCM passes nothing on to a service that is starting.
        if self.status()?.state == SERVICE_START_PENDING {
            self.wait_for(SERVICE_RUNNING)?;
        }
        if self.status()?.state == SERVICE_STOPPED {
            return Ok(false);
        }
        unsafe {
            let mut raw: SERVICE_STATUS = std::mem::zeroed();
            if ControlService(self.handle, SERVICE_CONTROL_STOP, &mut raw) == 0 {
                let code = error_code();
                // Stopped since, or stopping already.
                if code == 1062 {
                    return Ok(true);
                }
                if self.status()?.state != SERVICE_STOP_PENDING {
                    return Err(describe(&format!("stopping {}", self.name), code));
                }
            }
        }
        let deadline = Instant::now() + self.stop_timeout();
        while self.status()?.state != SERVICE_STOPPED {
            if Instant::now() > deadline {
                return Err(format!("{} did not stop in time", self.name));
            }
            std::thread::sleep(POLL);
        }
        Ok(true)
    }

    /// Those that need this one, however indirectly, in the order to stop them.
    fn running_dependents(&self) -> Result<Vec<String>> {
        unsafe {
            let (mut needed, mut count) = (0, 0);
            if EnumDependentServicesW(self.handle, SERVICE_ACTIVE, null_mut(), 0, &mut needed, &mut count) != 0 {
                return Ok(Vec::new());
            }
            if error_code() != 234 {
                return Err(failed(&format!("listing what needs {}", self.name)));
            }
            let mut storage = vec![0u64; (needed as usize).div_ceil(8)];
            let list = storage.as_mut_ptr() as *mut ENUM_SERVICE_STATUSW;
            if EnumDependentServicesW(self.handle, SERVICE_ACTIVE, list, needed, &mut needed, &mut count) == 0 {
                return Err(failed(&format!("listing what needs {}", self.name)));
            }
            Ok((0..count as usize).map(|i| from_wide((*list.add(i)).lpServiceName)).collect())
        }
    }
}

fn parameters(name: &str) -> String {
    format!(r"{SERVICES}\{name}\Parameters")
}

fn set_marker(name: &str, unit_file: &str) -> Result<()> {
    let value = wide(unit_file);
    unsafe {
        let mut key = null_mut();
        let code = RegCreateKeyExW(HKEY_LOCAL_MACHINE, wide(&parameters(name)).as_ptr(), 0, null(),
            REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, null(), &mut key, null_mut());
        if code != 0 {
            return Err(describe(&format!("marking the service {name}"), code));
        }
        let code = RegSetValueExW(key, wide(MARKER).as_ptr(), 0, REG_SZ, value.as_ptr() as _, value.len() as u32 * 2);
        RegCloseKey(key);
        if code != 0 {
            return Err(describe(&format!("marking the service {name}"), code));
        }
    }
    Ok(())
}

/// The unit file of a service that is ours.
pub fn marker(name: &str) -> Option<String> {
    let mut buffer = [0u16; 1024];
    let mut size = 2048;
    let code = unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, wide(&parameters(name)).as_ptr(), wide(MARKER).as_ptr(),
            RRF_RT_REG_SZ, null_mut(), buffer.as_mut_ptr() as _, &mut size)
    };
    (code == 0).then(|| unsafe { from_wide(buffer.as_ptr()) })
}

/// Our services by SCM name, with their unit files.
pub fn ours(scm: &Scm) -> Result<BTreeMap<String, String>> {
    let mut found = BTreeMap::new();
    unsafe {
        let mut key = null_mut();
        let code = RegOpenKeyExW(HKEY_LOCAL_MACHINE, wide(SERVICES).as_ptr(), 0, KEY_READ, &mut key);
        if code != 0 {
            return Err(describe("listing the services", code));
        }
        for index in 0.. {
            let mut name = [0u16; 256];
            let mut length = 256;
            if RegEnumKeyExW(key, index, name.as_mut_ptr(), &mut length, null(), null_mut(), null_mut(), null_mut()) != 0 {
                break;
            }
            let name = from_wide(name.as_ptr());
            if name.starts_with("nix-") {
                if let Some(unit) = marker(&name) {
                    found.insert(name, unit);
                }
            }
        }
        RegCloseKey(key);
    }
    let mut live = BTreeMap::new();
    for (name, unit) in found {
        if scm.service(&name, SERVICE_QUERY_STATUS)?.is_some() {
            live.insert(name, unit);
        }
    }
    Ok(live)
}
