//! Reads the logs of the services.
use systemw::logfile::{self, Line};
use systemw::win::{local_time, now_ms};
use systemw::{paths, when, Result};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

const USAGE: &str = "usage: journalctl [-u NAME]... [-f] [-n COUNT] [-r] [-S TIME] [-U TIME] [-o short|json|cat]
  -u, --unit NAME      the log of a service; systemw-manager is the manager's
  -f, --follow         go on with new lines
  -n, --lines COUNT    the last lines
  -r, --reverse        the newest line first
  -S, --since TIME     from then on: '2026-12-29 10:00', 10:00, today, yesterday, '1 hour ago', -1h
  -U, --until TIME     up to then
  -o, --output FORMAT  json is an object on each line, and cat the text alone
  every service's log where no NAME is given; run it as administrator";

#[derive(Clone, Copy, PartialEq)]
enum Format {
    Short,
    Json,
    Cat,
}

struct Options {
    units: Vec<String>,
    follow: bool,
    reverse: bool,
    count: Option<usize>,
    since: u64,
    until: u64,
    format: Format,
}

/// The folder of a unit's log, by the name a user gives.
fn log_name(name: &str) -> String {
    let name = name.strip_suffix(".service").unwrap_or(name);
    if name == paths::MANAGER { paths::MANAGER_LOG.into() } else { name.into() }
}

fn options(args: impl Iterator<Item = String>) -> Result<Options> {
    let mut o = Options { units: vec![], follow: false, reverse: false, count: None, since: 0, until: u64::MAX, format: Format::Short };
    let mut args = args;
    let now = now_ms();
    while let Some(arg) = args.next() {
        // --name=value is --name value.
        let (name, mut given) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name.to_owned(), Some(value.to_owned())),
            _ => (arg, None),
        };
        let mut value = || given.take().or_else(|| args.next()).ok_or(format!("{name} takes a value\n{USAGE}"));
        match name.as_str() {
            "-u" | "--unit" => o.units.push(log_name(&value()?)),
            "-n" | "--lines" => {
                let count = value()?;
                o.count = Some(count.parse().map_err(|_| format!("'{count}' is not a number of lines"))?);
            }
            "-S" | "--since" => o.since = when::parse(&value()?, now)?,
            "-U" | "--until" => o.until = when::parse(&value()?, now)?,
            "-o" | "--output" => {
                o.format = match value()?.as_str() {
                    "short" => Format::Short,
                    "json" => Format::Json,
                    "cat" => Format::Cat,
                    other => return Err(format!("there is no output format '{other}', only short, json and cat")),
                }
            }
            "-f" | "--follow" => o.follow = true,
            "-r" | "--reverse" => o.reverse = true,
            // It never starts a pager.
            "--no-pager" => {}
            _ => return Err(format!("there is no option {name}\n{USAGE}")),
        }
        if let Some(value) = given {
            return Err(format!("{name} takes no value, and was given '{value}'"));
        }
    }
    if o.follow && (o.reverse || o.until != u64::MAX) {
        return Err("--follow goes with neither --reverse nor --until".into());
    }
    Ok(o)
}

fn show(unit: &str, line: &Line, format: Format) {
    let who = if unit == paths::MANAGER_LOG { paths::MANAGER } else { unit };
    match format {
        Format::Json => println!("{}", serde_json::json!({ "unit": who, "ts": line.ts, "from": line.from, "text": line.text })),
        Format::Cat => println!("{}", line.text),
        Format::Short => {
            let t = local_time(line.ts);
            let mark = match line.from.as_str() { "out" => "", "err" => " !", _ => " *" };
            println!("{}-{:02}-{:02} {:02}:{:02}:{:02} {who}{mark}: {}", t.year, t.month, t.day, t.hour, t.minute, t.second, line.text);
        }
    }
}

/// The files of a log, oldest first.
fn files(dir: &Path) -> Vec<PathBuf> {
    (1..=9).rev().map(|n| dir.join(format!("{n}.jsonl"))).chain([dir.join(logfile::FILE)]).filter(|f| f.exists()).collect()
}

fn run() -> Result<()> {
    let mut o = options(std::env::args().skip(1))?;
    if o.units.is_empty() {
        let logs = std::fs::read_dir(paths::data().join("log")).map_err(|e| format!("reading the logs: {e}"))?;
        o.units = logs.flatten().filter_map(|e| e.file_name().into_string().ok()).collect();
    }
    let mut lines: Vec<(String, Line)> = Vec::new();
    let mut places: BTreeMap<String, u64> = BTreeMap::new();
    for unit in &o.units {
        let dir = paths::log(unit);
        std::fs::read_dir(&dir).map_err(|e| format!("reading the log of {unit}: {e}"))?;
        for file in files(&dir) {
            let bytes = std::fs::read(&file).map_err(|e| format!("reading {}: {e}", file.display()))?;
            if file.ends_with(logfile::FILE) {
                places.insert(unit.clone(), bytes.len() as u64);
            }
            let parsed = bytes.split(|b| *b == b'\n').filter_map(|l| serde_json::from_slice::<Line>(l).ok());
            lines.extend(parsed.filter(|l| (o.since..=o.until).contains(&l.ts)).map(|l| (unit.clone(), l)));
        }
    }
    lines.sort_by_key(|(_, l)| l.ts);
    // Following begins with the last lines, as journalctl -f does.
    let count = o.count.unwrap_or(if o.follow { 10 } else { usize::MAX });
    lines.drain(..lines.len().saturating_sub(count));
    if o.reverse {
        lines.reverse();
    }
    for (unit, line) in &lines {
        show(unit, line, o.format);
    }
    while o.follow {
        std::thread::sleep(Duration::from_millis(250));
        for unit in &o.units {
            let place = places.entry(unit.clone()).or_default();
            let Ok(mut file) = std::fs::File::open(paths::log(unit).join(logfile::FILE)) else { continue };
            // A file that is shorter than before is a new one.
            if file.metadata().is_ok_and(|m| m.len() < *place) {
                *place = 0;
            }
            if file.seek(SeekFrom::Start(*place)).is_err() {
                continue;
            }
            let mut reader = BufReader::new(file.by_ref());
            let mut text = Vec::new();
            // A line that is not whole yet is read again.
            while reader.read_until(b'\n', &mut text).is_ok_and(|n| n > 0) && text.ends_with(b"\n") {
                *place += text.len() as u64;
                if let Ok(line) = serde_json::from_slice::<Line>(&text) {
                    show(unit, &line, o.format);
                }
                text.clear();
            }
        }
    }
    Ok(())
}

fn main() {
    if let Err(why) = run() {
        eprintln!("journalctl: {why}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<Options> {
        options(text.split_whitespace().map(str::to_owned))
    }

    #[test]
    fn options_are_journalctls() {
        let o = read("-u web.service --unit=systemw-manager -n 5 -r --output=json --no-pager").unwrap();
        assert_eq!(o.units, ["web", paths::MANAGER_LOG]);
        assert!(o.count == Some(5) && o.reverse && !o.follow && o.format == Format::Json);
        for bad in ["-u", "-n many", "--lines", "--json", "-f -r", "--follow=yes", "-o yaml", "web"] {
            assert!(read(bad).is_err(), "{bad}");
        }
    }
}
