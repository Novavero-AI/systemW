//! Windows services declared in Nix. The Service Control Manager (SCM) owns the
//! processes; `systemw-host` runs one service's program, `systemw-activate` brings the
//! SCM to what a generation says.
pub mod calendar;
pub mod child;
pub mod edit;
pub mod elevate;
pub mod logfile;
pub mod novanix;
pub mod paths;
pub mod plan;
pub mod scm;
pub mod svc;
pub mod timers;
pub mod tools;
pub mod unit;
pub mod when;
pub mod win;

pub type Result<T> = std::result::Result<T, String>;
