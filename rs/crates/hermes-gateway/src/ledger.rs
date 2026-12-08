//! Saved session, run and response ownership (spec section c, the gateway's own second layer).
//!
//! Rows are `(profile, kind, id)`; the profile is derived from the authenticated account, so a row
//! can only ever answer for the account that created it. The same id may exist for two profiles
//! (Hermes derives some chat-completion session ids from the message text), which is why the
//! profile is part of the key and every query names it.
//!
//! Its own SQLite file in the gateway's state directory: `cowork.db` stays read-only to the gateway.
//! It holds ids only, no keys and no content. Losing it fails closed (404 until the session list is
//! read again).

use crate::headers::valid_session_id;
use crate::identity::ProfileName;
use server_store::rusqlite::{self, Connection, OpenFlags};
use std::fs::OpenOptions;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// File name inside the gateway's state directory.
pub const LEDGER_FILE: &str = "ownership.db";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Session,
    Run,
    Response,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::Session => "session",
            Kind::Run => "run",
            Kind::Response => "response",
        }
    }
}

/// The ledger could not answer. Callers refuse; they never treat this as "owned".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerError(pub String);

pub trait OwnershipCheck {
    fn owns(&self, profile: &ProfileName, kind: Kind, id: &str) -> Result<bool, LedgerError>;
}

pub struct Ledger {
    conn: Mutex<Connection>,
}

fn sql(e: rusqlite::Error) -> LedgerError {
    LedgerError(e.to_string())
}

impl Ledger {
    /// Opens (creating 0600) `ownership.db` in an existing directory nobody else can write to.
    pub fn open(state_dir: &Path) -> Result<Ledger, LedgerError> {
        let meta = std::fs::metadata(state_dir)
            .map_err(|e| LedgerError(format!("state directory: {}", e.kind())))?;
        if !meta.is_dir() || meta.mode() & 0o022 != 0 {
            return Err(LedgerError(
                "state directory must be a directory without group or other write".into(),
            ));
        }
        let path = state_dir.join(LEDGER_FILE);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let found = std::fs::symlink_metadata(&path)
                    .map_err(|e| LedgerError(format!("ledger file: {}", e.kind())))?;
                if !found.is_file() || found.mode() & 0o022 != 0 {
                    return Err(LedgerError(
                        "ledger file is not a private regular file".into(),
                    ));
                }
            }
            Err(e) => return Err(LedgerError(format!("ledger file: {}", e.kind()))),
        }
        let conn = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(sql)?;
        Ledger::prepare(conn)
    }

    /// A ledger that lives with the process (tests).
    pub fn in_memory() -> Result<Ledger, LedgerError> {
        Ledger::prepare(Connection::open_in_memory().map_err(sql)?)
    }

    fn prepare(conn: Connection) -> Result<Ledger, LedgerError> {
        conn.busy_timeout(Duration::from_secs(5)).map_err(sql)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS hermes_owned(
               profile TEXT NOT NULL,
               kind TEXT NOT NULL CHECK(kind IN ('session','run','response')),
               id TEXT NOT NULL,
               created_at INTEGER NOT NULL,
               PRIMARY KEY(profile, kind, id)
             ) WITHOUT ROWID;",
        )
        .map_err(sql)?;
        Ok(Ledger {
            conn: Mutex::new(conn),
        })
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Connection>, LedgerError> {
        self.conn
            .lock()
            .map_err(|_| LedgerError("ledger lock poisoned".into()))
    }

    /// Records ids one account's own instance returned, all or none. An id whose shape no route
    /// accepts is skipped: it could never be asked for.
    pub fn record(&self, profile: &ProfileName, ids: &[(Kind, String)]) -> Result<(), LedgerError> {
        if ids.is_empty() {
            return Ok(());
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
            .unwrap_or(0);
        let mut conn = self.lock()?;
        let tx = conn.transaction().map_err(sql)?;
        for (kind, id) in ids.iter().filter(|(_, id)| valid_session_id(id)) {
            tx.execute(
                "INSERT OR IGNORE INTO hermes_owned(profile, kind, id, created_at) VALUES(?1,?2,?3,?4)",
                (profile.as_str(), kind.as_str(), id.as_str(), now),
            )
            .map_err(sql)?;
        }
        tx.commit().map_err(sql)
    }

    /// Drops one id after its instance confirmed the delete.
    pub fn forget(&self, profile: &ProfileName, kind: Kind, id: &str) -> Result<(), LedgerError> {
        self.lock()?
            .execute(
                "DELETE FROM hermes_owned WHERE profile=?1 AND kind=?2 AND id=?3",
                (profile.as_str(), kind.as_str(), id),
            )
            .map(|_| ())
            .map_err(sql)
    }
}

impl OwnershipCheck for Ledger {
    fn owns(&self, profile: &ProfileName, kind: Kind, id: &str) -> Result<bool, LedgerError> {
        self.lock()?
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM hermes_owned WHERE profile=?1 AND kind=?2 AND id=?3)",
                (profile.as_str(), kind.as_str(), id),
                |row| row.get::<_, bool>(0),
            )
            .map_err(sql)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::{derive_scope, AccountId, ScopeSecret};
    use std::os::unix::fs::PermissionsExt;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn profile(account: &str) -> Result<ProfileName, Box<dyn std::error::Error>> {
        let secret = ScopeSecret::new(vec![3; 32]).map_err(|e| format!("{e:?}"))?;
        let account = AccountId::new(account).map_err(|e| format!("{e:?}"))?;
        Ok(derive_scope(&secret, &account).profile)
    }

    fn owns(l: &Ledger, p: &ProfileName, k: Kind, id: &str) -> Result<bool, String> {
        l.owns(p, k, id).map_err(|e| e.0)
    }

    #[test]
    fn ownership_is_per_profile_and_per_kind_and_survives_reopening() -> R {
        let d = tempfile::tempdir()?;
        let (a, b) = (profile("a")?, profile("b")?);
        {
            let l = Ledger::open(d.path()).map_err(|e| e.0)?;
            l.record(
                &a,
                &[(Kind::Session, "s1".into()), (Kind::Run, "r1".into())],
            )
            .map_err(|e| e.0)?;
        }
        let l = Ledger::open(d.path()).map_err(|e| e.0)?;
        assert!(owns(&l, &a, Kind::Session, "s1")?);
        assert!(owns(&l, &a, Kind::Run, "r1")?);
        assert!(!owns(&l, &b, Kind::Session, "s1")?);
        assert!(!owns(&l, &b, Kind::Run, "r1")?);
        assert!(!owns(&l, &a, Kind::Run, "s1")?);
        assert!(!owns(&l, &a, Kind::Response, "s1")?);
        // The same id in a second profile is its own row; forgetting one leaves the other.
        l.record(&b, &[(Kind::Session, "s1".into())])
            .map_err(|e| e.0)?;
        l.forget(&b, Kind::Session, "s1").map_err(|e| e.0)?;
        assert!(owns(&l, &a, Kind::Session, "s1")?);
        assert!(!owns(&l, &b, Kind::Session, "s1")?);
        let mode = std::fs::metadata(d.path().join(LEDGER_FILE))?.mode();
        assert_eq!(mode & 0o077, 0);
        Ok(())
    }

    #[test]
    fn odd_ids_are_never_recorded() -> R {
        let l = Ledger::in_memory().map_err(|e| e.0)?;
        let a = profile("a")?;
        l.record(
            &a,
            &[(Kind::Session, "../x".into()), (Kind::Session, "".into())],
        )
        .map_err(|e| e.0)?;
        assert!(!owns(&l, &a, Kind::Session, "../x")?);
        assert!(!owns(&l, &a, Kind::Session, "")?);
        Ok(())
    }

    #[test]
    fn a_shared_state_directory_or_a_non_database_is_refused() -> R {
        let d = tempfile::tempdir()?;
        std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o777))?;
        assert!(Ledger::open(d.path()).is_err());
        std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o700))?;
        assert!(Ledger::open(&d.path().join("missing")).is_err());
        std::fs::write(
            d.path().join(LEDGER_FILE),
            b"not a database, synthetic bytes",
        )?;
        std::fs::set_permissions(
            d.path().join(LEDGER_FILE),
            std::fs::Permissions::from_mode(0o600),
        )?;
        assert!(Ledger::open(d.path()).is_err());
        Ok(())
    }
}
