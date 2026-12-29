//! A service's log: one JSON object a line, in files rotated by size.
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

pub const FILE: &str = "current.jsonl";
const MAX_BYTES: u64 = 10 * 1024 * 1024;
const KEPT: u32 = 5;
/// The longest line kept whole; a longer one is split.
const MAX_LINE: u64 = 64 * 1024;

#[derive(Debug, Serialize, Deserialize)]
pub struct Line {
    /// Milliseconds since 1970, UTC.
    pub ts: u64,
    /// `out`, `err`, or `host` for what systemw-host says.
    pub from: String,
    pub text: String,
}

struct Open {
    file: Option<File>,
    size: u64,
}

pub struct Log {
    dir: PathBuf,
    max: u64,
    open: Mutex<Open>,
}

impl Log {
    pub fn new(dir: &Path) -> Log {
        Log::with_limit(dir, MAX_BYTES)
    }

    fn with_limit(dir: &Path, max: u64) -> Log {
        Log { dir: dir.to_owned(), max, open: Mutex::new(Open { file: None, size: 0 }) }
    }

    /// Writes a line. A log that cannot be written does not stop the service.
    pub fn write(&self, from: &str, text: &str) {
        let ts = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
        let line = Line { ts, from: from.into(), text: text.into() };
        let mut bytes = serde_json::to_vec(&line).unwrap_or_default();
        bytes.push(b'\n');
        let mut open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        if open.size + bytes.len() as u64 > self.max && open.size > 0 {
            open.file = None;
            self.rotate();
        }
        if open.file.is_none() {
            open.file = OpenOptions::new().create(true).append(true).open(self.dir.join(FILE)).ok();
            open.size = open.file.as_ref().and_then(|f| f.metadata().ok()).map_or(0, |m| m.len());
        }
        if let Some(file) = &mut open.file {
            if file.write_all(&bytes).is_ok() {
                open.size += bytes.len() as u64;
            }
        }
    }

    fn rotate(&self) {
        let old = |n: u32| self.dir.join(format!("{n}.jsonl"));
        for n in (1..KEPT).rev() {
            let _ = std::fs::rename(old(n), old(n + 1));
        }
        let _ = std::fs::rename(self.dir.join(FILE), old(1));
    }

    /// Copies a program's output to the log until it ends.
    pub fn copy(&self, from: &str, output: impl Read) {
        let mut reader = BufReader::new(output);
        let mut line = Vec::new();
        loop {
            line.clear();
            match reader.by_ref().take(MAX_LINE).read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => return,
                Ok(_) => self.write(from, String::from_utf8_lossy(&line).trim_end_matches(['\r', '\n'])),
            }
        }
    }
}

/// The last `count` lines of the current file.
pub fn tail(dir: &Path, count: usize) -> std::io::Result<Vec<Line>> {
    let text = std::fs::read_to_string(dir.join(FILE))?;
    let mut lines: Vec<Line> =
        text.lines().rev().take(count).filter_map(|l| serde_json::from_str(l).ok()).collect();
    lines.reverse();
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_output_into_lines_and_rotates() {
        let dir = std::env::temp_dir().join(format!("systemw-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = Log::with_limit(&dir, 300);
        log.copy("out", &b"one\r\ntwo\nlast"[..]);
        let texts: Vec<_> = tail(&dir, 2).unwrap().into_iter().map(|l| l.text).collect();
        assert_eq!(texts, ["two", "last"]);
        for n in 0..40 {
            log.write("host", &format!("line {n}"));
        }
        assert!(dir.join("5.jsonl").exists() && !dir.join("6.jsonl").exists());
        assert!(std::fs::metadata(dir.join(FILE)).unwrap().len() <= 300);
        assert_eq!(tail(&dir, 1).unwrap()[0].text, "line 39");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
