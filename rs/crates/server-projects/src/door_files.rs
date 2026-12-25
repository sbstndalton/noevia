//! What Novie's door into Noevia keeps in the account's folder (noevia-server `novie_door.rs`): his switch, the numbers
//! already used in the last minutes, and what she did last. No title, no text. The callers hold the door's file lock.

use crate::store::StoreError;
use crate::transcript::write_atomic;
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;

const SWITCH: &str = "novie-door.json";
const USED: &str = "novie-door-used.json";
const LOG: &str = "novie-door-log.jsonl";
/// A number is kept longer than its request is valid, so that a clock set back a little opens nothing.
const KEEP_USED_S: i64 = 600;
/// Past this size the log is cut to its newest [`KEEP_ROWS`].
const LOG_BYTES: u64 = 256 * 1024;
const KEEP_ROWS: usize = 500;
const SHOWN: usize = 100;
/// The same thing again within this time is one row for him.
const TOGETHER_S: i64 = 300;

fn read(dir: &Path, name: &str) -> std::io::Result<Option<Vec<u8>>> {
    match std::fs::read(dir.join(name)) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Whether the switch is on, and since when it is as it is (seconds). Missing or unreadable: off.
pub fn switch(dir: &Path) -> (bool, Option<i64>) {
    let Ok(Some(bytes)) = read(dir, SWITCH) else {
        return (false, None);
    };
    let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
        return (false, None);
    };
    (
        v.get("version") == Some(&json!(1)) && v.get("on") == Some(&json!(true)),
        v.get("changedAt").and_then(Value::as_i64),
    )
}

pub fn set_switch(dir: &Path, on: bool, now_s: i64) -> Result<(), StoreError> {
    let v = json!({"version": 1, "on": on, "changedAt": now_s});
    write_atomic(&dir.join(SWITCH), &v.to_string())
}

/// Takes a number once, on disk before the request is answered, so a restart forgets none. `Ok(false)`: used before.
/// A list that can't be read or written is an error, and the request is refused.
pub fn take_number(dir: &Path, number: &str, at_s: i64, now_s: i64) -> Result<bool, StoreError> {
    let used: Vec<(String, i64)> = match read(dir, USED).map_err(StoreError::Io)? {
        Some(bytes) => serde_json::from_slice(&bytes).map_err(|_| StoreError::Corrupt)?,
        None => Vec::new(),
    };
    if used.iter().any(|(n, _)| n == number) {
        return Ok(false);
    }
    let mut kept: Vec<&(String, i64)> = used
        .iter()
        .filter(|(_, at)| at.saturating_add(KEEP_USED_S) >= now_s)
        .collect();
    let this = (number.to_owned(), at_s);
    kept.push(&this);
    write_atomic(&dir.join(USED), &json!(kept).to_string())?;
    Ok(true)
}

/// One request of hers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub at: i64,
    pub kind: String,
    pub project: Option<String>,
    /// A chat that used the Diary.
    pub diary: bool,
    pub result: String,
}

impl Row {
    fn of(line: &str) -> Option<Row> {
        let v: Value = serde_json::from_str(line).ok()?;
        let word = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        Some(Row {
            at: v.get("at")?.as_i64()?,
            kind: word("kind")?,
            project: word("project"),
            diary: v.get("diary") == Some(&json!(true)),
            result: word("result")?,
        })
    }

    fn line(&self) -> String {
        let v = json!({"at": self.at, "kind": self.kind, "project": self.project, "diary": self.diary, "result": self.result});
        format!("{v}\n")
    }

    fn same(&self, other: &Row) -> bool {
        (&self.kind, &self.project, self.diary, &self.result)
            == (&other.kind, &other.project, other.diary, &other.result)
    }
}

fn rows(dir: &Path) -> std::io::Result<Vec<Row>> {
    let bytes = read(dir, LOG)?.unwrap_or_default();
    Ok(String::from_utf8_lossy(&bytes)
        .lines()
        .filter_map(Row::of)
        .collect())
}

pub fn note(dir: &Path, row: &Row) -> Result<(), StoreError> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(dir.join(LOG))
        .map_err(StoreError::Io)?;
    file.write_all(row.line().as_bytes())
        .and_then(|()| file.sync_data())
        .map_err(StoreError::Io)?;
    if file.metadata().map_err(StoreError::Io)?.len() > LOG_BYTES {
        let all = rows(dir).map_err(StoreError::Io)?;
        let newest = all
            .get(all.len().saturating_sub(KEEP_ROWS)..)
            .unwrap_or(&[]);
        write_atomic(
            &dir.join(LOG),
            &newest.iter().map(Row::line).collect::<String>(),
        )?;
    }
    Ok(())
}

/// What she did last, newest first; the same thing several times in a row is one row with how often.
pub fn last(dir: &Path) -> Result<Vec<(Row, u32)>, StoreError> {
    let mut out: Vec<(Row, u32)> = Vec::new();
    let mut oldest = 0;
    for row in rows(dir).map_err(StoreError::Io)?.into_iter().rev() {
        let full = out.len() >= SHOWN;
        match out.last_mut() {
            Some((shown, times)) if shown.same(&row) && oldest - row.at <= TOGETHER_S => {
                *times = times.saturating_add(1);
                oldest = row.at;
            }
            _ if full => break,
            _ => {
                oldest = row.at;
                out.push((row, 1));
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_is_off_unless_the_file_says_on() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(switch(d.path()), (false, None));
        set_switch(d.path(), true, 5).unwrap();
        assert_eq!(switch(d.path()), (true, Some(5)));
        for bad in [
            "",
            "{",
            "[]",
            r#"{"on":true}"#,
            r#"{"version":1,"on":"true"}"#,
            r#"{"version":2,"on":true}"#,
        ] {
            std::fs::write(d.path().join(SWITCH), bad).unwrap();
            assert!(!switch(d.path()).0, "{bad}");
        }
        assert!(set_switch(&d.path().join("gone"), true, 5).is_err());
    }

    #[test]
    fn a_number_is_taken_once_and_a_broken_list_refuses() {
        let d = tempfile::tempdir().unwrap();
        assert!(take_number(d.path(), "a", 1000, 1000).unwrap());
        assert!(!take_number(d.path(), "a", 1000, 1000).unwrap());
        assert!(!take_number(d.path(), "a", 1000, 1060).unwrap());
        assert!(take_number(d.path(), "b", 1700, 1700).unwrap());
        let text = std::fs::read_to_string(d.path().join(USED)).unwrap();
        assert_eq!(text, r#"[["b",1700]]"#);
        std::fs::write(d.path().join(USED), "{").unwrap();
        assert!(take_number(d.path(), "c", 1700, 1700).is_err());
    }

    #[test]
    fn the_log_merges_repeats_and_stays_short() {
        let d = tempfile::tempdir().unwrap();
        let row = |at, kind: &str| Row {
            at,
            kind: kind.into(),
            project: Some("p".into()),
            diary: false,
            result: "ok".into(),
        };
        for r in [
            row(1, "chat"),
            row(2, "chat"),
            row(3, "goal"),
            row(4, "chat"),
            row(900, "chat"),
        ] {
            note(d.path(), &r).unwrap();
        }
        let seen: Vec<(i64, u32)> = last(d.path())
            .unwrap()
            .iter()
            .map(|(r, n)| (r.at, *n))
            .collect();
        assert_eq!(seen, [(900, 1), (4, 1), (3, 1), (2, 2)]);
        for i in 0..4000 {
            note(d.path(), &row(1000 + i * 1000, "document")).unwrap();
        }
        let len = std::fs::metadata(d.path().join(LOG)).unwrap().len();
        assert!(len <= LOG_BYTES + 200, "{len}");
        assert_eq!(last(d.path()).unwrap().len(), SHOWN);
    }
}
