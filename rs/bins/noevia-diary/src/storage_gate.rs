//! Shared credential authority with Python storage_backoff. SQLite serializes the same
//! gate's check, record and explicit reset across incarnations. Only hashes are persisted.
use diary_backup_run::R;
use diary_storage_backoff::{
    parse_retry_after_with_local_date, Blocked, GateKind, StorageGate, DEFAULT_RETRY_AFTER_S,
};
use rusqlite::{params, OptionalExtension};
use sha2::{Digest, Sha256};
use std::path::PathBuf;

#[derive(Clone)]
pub struct Gate {
    path: PathBuf,
    key: String,
}

impl Gate {
    pub fn new(path: PathBuf, base: &str, username: &str, secret: &str) -> Self {
        Self::for_parts(path, &["webdav", base, username, secret])
    }

    /// Matches Python `storage_backoff.gate_for(*credential_parts)`.
    pub fn for_parts(path: PathBuf, parts: &[&str]) -> Self {
        let mut owned: Vec<String> = parts.iter().map(|s| (*s).to_owned()).collect();
        if owned.first().map(String::as_str) == Some("webdav") {
            if let Some(base) = owned.get_mut(1) {
                *base = format!("{}/", base.trim_end_matches('/'));
            }
        }
        let joined = owned.join("\0");
        let key = format!("{:x}", Sha256::digest(joined.as_bytes()));
        Self { path, key }
    }

    fn update<T>(&self, action: impl FnOnce(&mut StorageGate, f64) -> R<T>) -> R<T> {
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut db = rusqlite::Connection::open(&self.path)?;
        db.busy_timeout(std::time::Duration::from_secs(1))?;
        db.execute_batch("PRAGMA synchronous=FULL; CREATE TABLE IF NOT EXISTS storage_gates (key TEXT PRIMARY KEY, until REAL NOT NULL, kind TEXT NOT NULL, last_reset REAL NOT NULL)")?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let row: Option<(f64, String, f64)> = tx
            .query_row(
                "SELECT until,kind,last_reset FROM storage_gates WHERE key=?",
                [&self.key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let mut gate = if let Some((until, kind, reset)) = row {
            let kind = match kind.as_str() {
                "" => None,
                "login" => Some(GateKind::Login),
                "throttle" => Some(GateKind::Throttle),
                _ => return Err("gate state".into()),
            };
            StorageGate::restore(until, kind, reset)?
        } else {
            StorageGate::new()
        };
        let result = action(&mut gate, crate::write::now_epoch())?;
        let (until, kind, reset) = gate.snapshot();
        tx.execute(
            "INSERT OR REPLACE INTO storage_gates VALUES (?,?,?,?)",
            params![self.key, until, kind.map_or("", GateKind::as_str), reset],
        )?;
        tx.commit()?;
        Ok(result)
    }

    pub fn check(&self) -> R<()> {
        if self.check_blocked()?.is_some() {
            Err("cooldown".into())
        } else {
            Ok(())
        }
    }

    pub fn check_blocked(&self) -> R<Option<Blocked>> {
        self.update(|gate, now| Ok(gate.check(now)?))
    }

    pub fn record(&self, code: u16, retry_after: Option<&str>) -> R<()> {
        self.record_status(code, retry_after, false)
    }

    pub fn record_status(&self, code: u16, retry_after: Option<&str>, root: bool) -> R<()> {
        self.update(|gate, now| {
            gate.record_with_local_date(now, now, code, retry_after, root, |date| {
                use chrono::TimeZone;
                chrono::Local
                    .from_local_datetime(&date)
                    .earliest()
                    .map(|d| d.timestamp() as f64)
            })?;
            Ok(())
        })
    }

    pub fn reset_login(&self) -> R<bool> {
        self.update(|gate, now| Ok(gate.reset_login(now)?))
    }

    /// Best-effort Retry-After seconds from either an explicit header or active throttle gate.
    pub fn retry_after_secs(&self, header: Option<&str>) -> u64 {
        let now = crate::write::now_epoch();
        if let Some(raw) = header {
            let parsed =
                parse_retry_after_with_local_date(Some(raw), DEFAULT_RETRY_AFTER_S, now, |date| {
                    use chrono::TimeZone;
                    chrono::Local
                        .from_local_datetime(&date)
                        .earliest()
                        .map(|d| d.timestamp() as f64)
                });
            return ((parsed.seconds + 0.999).trunc() as u64).max(1);
        }
        if let Ok(Some(blocked)) = self.check_blocked() {
            return blocked.retry_after.max(1);
        }
        DEFAULT_RETRY_AFTER_S as u64
    }
}
