//! A service as its Nix module gives it, and a generation's list of them.
use crate::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// A console program, which systemw-host runs.
    Simple,
    /// A program that speaks the SCM's protocol itself.
    Native,
    /// A program that does its work and ends.
    Oneshot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Account {
    Virtual,
    LocalService,
    NetworkService,
    System,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Restart {
    No,
    OnFailure,
    Always,
}

/// What shows that a program is ready for those that require it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Ready {
    /// One of the service's processes listens on this port.
    Tcp(u16),
    /// This named pipe is there: `\\.\pipe\NAME`.
    Pipe(String),
    /// This program ends with exit code 0.
    Exec(Vec<String>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Timer {
    /// Whether a time that passed while the PC was off is made up for.
    pub persistent: bool,
    pub randomized_delay_sec: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Unit {
    pub name: String,
    pub description: String,
    pub argv: Vec<String>,
    pub environment: BTreeMap<String, String>,
    #[serde(rename = "type")]
    pub kind: Kind,
    pub account: Account,
    /// Our services by name, and Windows' own as `windows:NAME`.
    pub requires: Vec<String>,
    /// Like `requires`, and it stops when one of these does.
    pub binds_to: Vec<String>,
    /// Started along, and not needed.
    pub wants: Vec<String>,
    /// Started before this one where they are started too.
    pub after: Vec<String>,
    pub ready: Option<Ready>,
    pub remain_after_exit: bool,
    pub restart: Restart,
    pub restart_sec: u32,
    pub timeout_start_sec: u32,
    pub timeout_stop_sec: u32,
    /// When a timer starts it, as systemd's OnCalendar says it.
    pub start_at: Option<String>,
    pub timer: Timer,
    /// TCP ports it takes for itself, so that a switch is refused where another
    /// program has one. Left out where empty, for the systemw of older generations.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub listens: Vec<u16>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// Names the unit's content: another hash is a changed service.
    pub hash: String,
    pub unit: Unit,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fetched {
    pub path: String,
    pub sha256: String,
}

/// A release of nova-nix.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NovaNix {
    pub version: String,
    pub archive: Fetched,
    /// Format 1 had one, which nothing reads any more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installer: Option<Fetched>,
}

/// A generation. Its text is in the format it was read in, since the programs of
/// an older generation read what this one writes for them after a rollback.
#[derive(Clone, Debug, Default)]
pub struct Manifest {
    pub format: u32,
    /// The store path of the systemw this generation is run by.
    pub package: String,
    /// The nova-nix the PC is to have, where the configuration names one.
    pub nix: Option<NovaNix>,
    pub services: BTreeMap<String, Entry>,
}

/// The format this systemw's configurations give.
pub const FORMAT: u32 = 2;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Format1 {
    format: u32,
    package: String,
    #[serde(default)]
    nix: Option<NovaNix>,
    services: BTreeMap<String, Entry>,
}

/// Each kind of thing a generation holds is a section.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Format2 {
    format: u32,
    package: String,
    sections: BTreeMap<String, serde_json::Value>,
}

pub fn scm_name(name: &str) -> String {
    format!("nix-{name}")
}

fn plain_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    (1..=60).contains(&bytes.len())
        && bytes[0].is_ascii_alphanumeric()
        && bytes.iter().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

impl Unit {
    /// Those the SCM starts first, by SCM name.
    pub fn dependencies(&self) -> Vec<String> {
        self.requires.iter().chain(&self.binds_to)
            .map(|r| r.strip_prefix("windows:").map(str::to_owned).unwrap_or_else(|| scm_name(r)))
            .collect()
    }

    /// Our services that start before this one.
    pub fn before_it(&self) -> impl Iterator<Item = &String> {
        let all = self.requires.iter().chain(&self.binds_to).chain(&self.wants).chain(&self.after);
        all.filter(|n| !n.starts_with("windows:"))
    }

    pub fn check(&self) -> Result<()> {
        let name = &self.name;
        if !plain_name(name) {
            return Err(format!("'{name}' is not a service name: use a-z, 0-9 and -"));
        }
        if name == crate::paths::MANAGER {
            return Err(format!("{name} is the name of systemw's own service"));
        }
        let program = self.argv.first().ok_or(format!("{name}: argv is empty"))?;
        let lower = program.to_ascii_lowercase();
        if !std::path::Path::new(program).is_absolute() || !lower.ends_with(".exe") {
            return Err(format!("{name}: argv starts with '{program}', which is not the full path of an .exe"));
        }
        let texts = self.argv.iter().chain(self.environment.keys()).chain(self.environment.values());
        if texts.chain([&self.description]).any(|t| t.contains('\0')) {
            return Err(format!("{name}: a value holds a NUL"));
        }
        if let Some(bad) = self.environment.keys().find(|k| k.is_empty() || k.contains('=')) {
            return Err(format!("{name}: '{bad}' is not an environment variable's name"));
        }
        match (self.kind, &self.ready) {
            (Kind::Simple, _) | (_, None) => {}
            _ => return Err(format!("{name}: ready is for a service of type simple")),
        }
        if let Some(Ready::Exec(argv)) = &self.ready {
            if !argv.first().is_some_and(|p| std::path::Path::new(p).is_absolute() && p.to_ascii_lowercase().ends_with(".exe")) {
                return Err(format!("{name}: ready.exec does not start with the full path of an .exe"));
            }
        }
        if let Some(when) = &self.start_at {
            crate::calendar::Calendar::parse(when).map_err(|e| format!("{name}: {e}"))?;
        }
        Ok(())
    }
}

impl Manifest {
    /// Whether Windows starts a service at boot. The SCM knows no order without a
    /// requirement, and no timers, so the manager starts the others. One that
    /// requires such a service is the manager's too, since Windows would start
    /// what it requires along with it, out of order.
    pub fn starts_at_boot(&self, name: &str) -> bool {
        self.services.get(name).is_some_and(|e| e.unit.start_at.is_none()) && self.ordered_by_scm(name)
    }

    fn ordered_by_scm(&self, name: &str) -> bool {
        let Some(unit) = self.services.get(name).map(|e| &e.unit) else { return true };
        unit.wants.is_empty() && unit.after.is_empty()
            && unit.requires.iter().chain(&unit.binds_to).all(|n| self.ordered_by_scm(n))
    }

    pub fn read(path: &std::path::Path) -> Result<Manifest> {
        let shown = path.display();
        let text = std::fs::read_to_string(path).map_err(|e| format!("reading {shown}: {e}"))?;
        Manifest::parse(&text).map_err(|e| format!("{shown}: {e}"))
    }

    pub fn parse(text: &str) -> Result<Manifest> {
        let say = |e: serde_json::Error| e.to_string();
        let value: serde_json::Value = serde_json::from_str(text).map_err(say)?;
        let manifest = match value.get("format").and_then(|f| f.as_u64()) {
            Some(1) => {
                let Format1 { format, package, nix, services } = serde_json::from_value(value).map_err(say)?;
                Manifest { format, package, nix, services }
            }
            Some(2) => {
                let Format2 { format, package, sections } = serde_json::from_value(value).map_err(say)?;
                let mut manifest = Manifest { format, package, ..Default::default() };
                for (name, section) in sections {
                    let within = |e: serde_json::Error| format!("the section {name}: {e}");
                    match name.as_str() {
                        "services" => manifest.services = serde_json::from_value(section).map_err(within)?,
                        "novaNix" => manifest.nix = Some(serde_json::from_value(section).map_err(within)?),
                        _ => return Err(format!("the generation has the section '{name}', which this systemw does not know")),
                    }
                }
                manifest
            }
            _ => return Err(format!("the generation has format {}, and this systemw reads 1 and 2", value["format"])),
        };
        manifest.check()?;
        Ok(manifest)
    }

    pub fn text(&self) -> Result<String> {
        let (format, package) = (self.format, self.package.clone());
        if format == 1 {
            let old = Format1 { format, package, nix: self.nix.clone(), services: self.services.clone() };
            return serde_json::to_string_pretty(&old).map_err(|e| e.to_string());
        }
        let mut sections = BTreeMap::new();
        sections.insert("services".to_owned(), serde_json::to_value(&self.services).map_err(|e| e.to_string())?);
        if let Some(nix) = &self.nix {
            sections.insert("novaNix".to_owned(), serde_json::to_value(nix).map_err(|e| e.to_string())?);
        }
        serde_json::to_string_pretty(&Format2 { format, package, sections }).map_err(|e| e.to_string())
    }

    pub fn check(&self) -> Result<()> {
        for (name, entry) in &self.services {
            if *name != entry.unit.name {
                return Err(format!("the service {name} is named {} in its unit", entry.unit.name));
            }
            if entry.hash.len() < 16 || !entry.hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(format!("{name}: its hash is malformed"));
            }
            entry.unit.check()?;
            for needed in entry.unit.requires.iter().chain(&entry.unit.binds_to).filter(|r| !r.starts_with("windows:")) {
                let Some(other) = self.services.get(needed) else {
                    return Err(format!("{name} requires {needed}, which is not an enabled service"));
                };
                if other.unit.kind == Kind::Oneshot && !other.unit.remain_after_exit {
                    return Err(format!("{name} requires {needed}, which ends once its work is done; set its remainAfterExit"));
                }
            }
        }
        crate::plan::start_order(self).map(|_| ())
    }
}

#[cfg(test)]
impl Unit {
    pub fn example(name: &str, requires: &[&str]) -> Unit {
        Unit {
            name: name.into(), description: String::new(), argv: vec![r"C:\x\a.exe".into()],
            environment: BTreeMap::new(), kind: Kind::Simple, account: Account::Virtual,
            requires: requires.iter().map(|r| r.to_string()).collect(),
            binds_to: vec![], wants: vec![], after: vec![], ready: None, remain_after_exit: false,
            restart: Restart::OnFailure, restart_sec: 5, timeout_start_sec: 90, timeout_stop_sec: 30,
            start_at: None, timer: Timer { persistent: true, randomized_delay_sec: 0 },
            listens: vec![],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(format: u32) -> Manifest {
        let entry = Entry { hash: "0123456789abcdef".into(), unit: Unit::example("a", &[]) };
        Manifest { format, package: "p".into(), services: [("a".to_owned(), entry)].into(), ..Default::default() }
    }

    #[test]
    fn each_format_is_written_as_it_was_read() {
        for format in [1, 2] {
            let text = manifest(format).text().unwrap();
            assert_eq!(text.contains("sections"), format == 2);
            // What an older systemw would refuse as unknown.
            assert!(!text.contains("listens"));
            assert_eq!(Manifest::parse(&text).unwrap().text().unwrap(), text);
        }
    }

    #[test]
    fn what_is_not_known_is_refused_by_name() {
        let refused = |text: &str| Manifest::parse(text).unwrap_err();
        assert!(refused(r#"{"format":2,"package":"p","sections":{"services":{},"firewall":{}}}"#).contains("'firewall'"));
        assert!(refused(r#"{"format":3}"#).contains("format 3"));
    }
}
