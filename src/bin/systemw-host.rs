//! The process the SCM starts for a service: it runs the service's program and
//! tells the SCM how it is.
//!
//!   systemw-host --unit FILE
use systemw::child::{self, Event, Started};
use systemw::logfile::Log;
use systemw::svc::{self, Stop};
use systemw::unit::{Kind, Ready, Restart, Unit};
use systemw::win::wide;
use systemw::{paths, Result};
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows_sys::Win32::System::Console::AllocConsole;
use windows_sys::Win32::System::Pipes::WaitNamedPipeW;

/// The exit code where the service failed for a reason other than its program's.
const FAILED: u32 = 1;
/// A program that ends this often within this time is not started again.
const RESTARTS: usize = 5;
const RESTART_WINDOW: Duration = Duration::from_secs(60);
const READY_POLL: Duration = Duration::from_millis(250);
/// The longest that one run of ready.exec may take.
const READY_EXEC: Duration = Duration::from_secs(10);

struct Host {
    unit: Unit,
    log: Log,
    environment: BTreeMap<String, String>,
    directory: PathBuf,
}

/// How one run of the program ended.
enum Ran {
    Exited(u32),
    /// The service was asked to stop.
    Stopped,
    /// It was not ready, or a oneshot not done, in time.
    TooSlow,
}

impl Host {
    fn say(&self, text: &str) {
        self.log.write("host", text);
    }

    fn is_ready(&self, program: &Started, ready: &Ready) -> bool {
        match ready {
            Ready::Tcp(port) => program.listens_on(*port),
            // One whose every instance is taken is there too: a timeout.
            Ready::Pipe(name) => unsafe {
                WaitNamedPipeW(wide(name).as_ptr(), 1) != 0 || systemw::win::error_code() == 121
            },
            Ready::Exec(argv) => {
                let never = Stop::new();
                match (never, child::start(argv, &self.environment, &self.directory, false)) {
                    (Ok(never), Ok(check)) => check.wait(&never, Some(READY_EXEC)) == Event::Exited(0),
                    (_, Err(why)) | (Err(why), _) => {
                        self.say(&format!("ready.exec: {why}"));
                        false
                    }
                }
            }
        }
    }

    fn stop(&self, program: &Started) -> Ran {
        let longest = Duration::from_secs(self.unit.timeout_stop_sec as u64);
        if program.ask_to_stop(longest, svc::stopping) {
            self.say("the program stopped when asked to");
        } else {
            self.say(&format!("the program did not stop within {} s and is ended", longest.as_secs()));
        }
        Ran::Stopped
    }

    /// Waits until the program is ready, saying meanwhile that it is starting.
    fn wait_ready(&self, program: &Started, ready: &Ready, stop: &Stop, first: bool) -> Option<Ran> {
        let deadline = Instant::now() + Duration::from_secs(self.unit.timeout_start_sec as u64);
        while !self.is_ready(program, ready) {
            if first {
                svc::starting();
            }
            match program.wait(stop, Some(READY_POLL)) {
                Event::Exited(code) => return Some(Ran::Exited(code)),
                Event::StopAsked => return Some(self.stop(program)),
                Event::TimedOut if Instant::now() > deadline => {
                    self.say(&format!("the program was not ready within {} s", self.unit.timeout_start_sec));
                    return Some(Ran::TooSlow);
                }
                Event::TimedOut => {}
            }
        }
        self.say("ready");
        None
    }

    fn wait_done(&self, program: &Started, stop: &Stop) -> Ran {
        let deadline = Instant::now() + Duration::from_secs(self.unit.timeout_start_sec as u64);
        loop {
            svc::starting();
            match program.wait(stop, Some(Duration::from_secs(1))) {
                Event::Exited(code) => return Ran::Exited(code),
                Event::StopAsked => return self.stop(program),
                Event::TimedOut if Instant::now() > deadline => {
                    self.say(&format!("the program was not done within {} s", self.unit.timeout_start_sec));
                    return Ran::TooSlow;
                }
                Event::TimedOut => {}
            }
        }
    }

    /// Runs the program once. `running` is set once the SCM was told it runs.
    fn run_once(&self, stop: &Stop, running: &mut bool) -> Result<Ran> {
        let mut program = child::start(&self.unit.argv, &self.environment, &self.directory, true)?;
        self.say(&format!("started {} as process {}", self.unit.argv[0], program.pid));
        let (out, err) = program.take_output().ok_or("no output")?;
        Ok(std::thread::scope(|scope| {
            scope.spawn(|| self.log.copy("out", out));
            scope.spawn(|| self.log.copy("err", err));
            let ran = if self.unit.kind == Kind::Oneshot {
                self.wait_done(&program, stop)
            } else {
                let early = self.unit.ready.as_ref().and_then(|r| self.wait_ready(&program, r, stop, !*running));
                early.unwrap_or_else(|| {
                    if !*running {
                        svc::running();
                        *running = true;
                    }
                    match program.wait(stop, None) {
                        Event::Exited(code) => Ran::Exited(code),
                        _ => self.stop(&program),
                    }
                })
            };
            // This closes the pipes too, and so ends the two threads.
            program.end();
            ran
        }))
    }

    /// The service's exit code.
    fn run(&self, stop: &Stop) -> u32 {
        // Ctrl-Break reaches the program through a console the two share, and a
        // service has none.
        unsafe { AllocConsole() };
        let mut running = false;
        let mut starts: VecDeque<Instant> = VecDeque::new();
        loop {
            starts.push_back(Instant::now());
            let failure = match self.run_once(stop, &mut running) {
                Ok(Ran::Stopped) => return 0,
                Ok(Ran::Exited(code)) => {
                    self.say(&format!("the program ended with exit code {code}"));
                    code
                }
                Ok(Ran::TooSlow) => FAILED,
                Err(why) => {
                    self.say(&why);
                    FAILED
                }
            };
            if self.unit.kind == Kind::Oneshot {
                if failure == 0 && self.unit.remain_after_exit {
                    svc::running();
                    stop.wait(u32::MAX);
                }
                return failure;
            }
            // One that never ran is a start that failed, which whoever started
            // it hears about at once.
            let again = running && match self.unit.restart {
                Restart::No => false,
                Restart::OnFailure => failure != 0,
                Restart::Always => true,
            };
            if !again {
                return failure;
            }
            while starts.front().is_some_and(|s| s.elapsed() > RESTART_WINDOW) {
                starts.pop_front();
            }
            if starts.len() >= RESTARTS {
                self.say(&format!("it ended {RESTARTS} times within {} s and is not started again", RESTART_WINDOW.as_secs()));
                return failure.max(FAILED);
            }
            self.say(&format!("starting it again in {} s", self.unit.restart_sec));
            if stop.wait(self.unit.restart_sec * 1000) {
                return 0;
            }
        }
    }
}

fn prepare() -> Result<Host> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let file = match args.as_slice() {
        [flag, file] if flag == "--unit" => file,
        _ => return Err("usage: systemw-host --unit FILE".into()),
    };
    let text = std::fs::read_to_string(file).map_err(|e| format!("reading {file}: {e}"))?;
    let unit: Unit = serde_json::from_str(&text).map_err(|e| format!("{file}: {e}"))?;
    unit.check()?;
    let directory = paths::state(&unit.name);
    let mut environment = unit.environment.clone();
    environment.insert("STATE_DIRECTORY".into(), directory.display().to_string());
    Ok(Host { log: Log::new(&paths::log(&unit.name)), unit, environment, directory })
}

fn main() {
    let done = prepare().and_then(|host| svc::run(true, move |_, stop| host.run(stop)));
    if let Err(why) = done {
        eprintln!("systemw-host: {why}");
        std::process::exit(2);
    }
}
