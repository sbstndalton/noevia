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

use crate::approvals::{Answer, Prompt};
use crate::headers::valid_session_id;
use crate::identity::ProfileName;
use server_store::rusqlite::{self, Connection, OpenFlags, OptionalExtension};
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

/// What became of an attempt to answer a prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Claim {
    /// This is the one answer; send it.
    Granted,
    /// The gateway never showed this account such a prompt on this run.
    Unseen,
    /// Already answered.
    Answered,
    /// Too late.
    Expired,
    /// The prompt belongs to another execution of the run.
    Stale,
    /// A session grant the instance did not offer.
    NotOffered,
}

/// Rows this long past their deadline are dropped.
const KEEP_PROMPTS_MS: i64 = 7 * 24 * 60 * 60 * 1000;

fn sql(e: rusqlite::Error) -> LedgerError {
    LedgerError(e.to_string())
}

/// Opens (creating 0600) a database in an existing directory nobody else can write to.
pub(crate) fn open_private(state_dir: &Path, name: &str) -> Result<Connection, LedgerError> {
    let meta = std::fs::metadata(state_dir)
        .map_err(|e| LedgerError(format!("state directory: {}", e.kind())))?;
    if !meta.is_dir() || meta.mode() & 0o022 != 0 {
        return Err(LedgerError(
            "state directory must be a directory without group or other write".into(),
        ));
    }
    let path = state_dir.join(name);
    match OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
    {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let found = std::fs::symlink_metadata(&path)
                .map_err(|e| LedgerError(format!("{name}: {}", e.kind())))?;
            if !found.is_file() || found.mode() & 0o022 != 0 {
                return Err(LedgerError(format!("{name} is not a private regular file")));
            }
        }
        Err(e) => return Err(LedgerError(format!("{name}: {}", e.kind()))),
    }
    let conn = Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(sql)?;
    conn.busy_timeout(Duration::from_secs(5)).map_err(sql)?;
    Ok(conn)
}

impl Ledger {
    /// Opens (creating 0600) `ownership.db` in an existing directory nobody else can write to.
    pub fn open(state_dir: &Path) -> Result<Ledger, LedgerError> {
        Ledger::prepare(open_private(state_dir, LEDGER_FILE)?)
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
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS hermes_prompts(
               profile TEXT NOT NULL,
               run_id TEXT NOT NULL,
               request_id TEXT NOT NULL,
               generation INTEGER NOT NULL,
               session_offered INTEGER NOT NULL,
               expires_at INTEGER NOT NULL,
               answered_at INTEGER,
               PRIMARY KEY(profile, run_id, request_id)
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

    /// Saves prompts one account's own instance raised, and the runs they belong to. A prompt
    /// seen again keeps its first deadline and its answered mark, so a replay changes nothing.
    pub fn saw(
        &self,
        profile: &ProfileName,
        prompts: &[Prompt],
        now_ms: i64,
    ) -> Result<(), LedgerError> {
        if prompts.is_empty() {
            return Ok(());
        }
        let runs: Vec<(Kind, String)> = prompts
            .iter()
            .map(|p| (Kind::Run, p.run_id.clone()))
            .collect();
        self.record(profile, &runs)?;
        let mut conn = self.lock()?;
        let tx = conn.transaction().map_err(sql)?;
        tx.execute(
            "DELETE FROM hermes_prompts WHERE expires_at<?1",
            [now_ms.saturating_sub(KEEP_PROMPTS_MS)],
        )
        .map_err(sql)?;
        for p in prompts {
            let ttl_ms = i64::try_from(p.ttl_s.saturating_mul(1000)).unwrap_or(0);
            tx.execute(
                "INSERT OR IGNORE INTO hermes_prompts(profile,run_id,request_id,generation,session_offered,expires_at)
                 VALUES(?1,?2,?3,?4,?5,?6)",
                (
                    profile.as_str(),
                    p.run_id.as_str(),
                    p.request_id.as_str(),
                    p.generation,
                    p.session_offered,
                    now_ms.saturating_add(ttl_ms),
                ),
            )
            .map_err(sql)?;
        }
        tx.commit().map_err(sql)
    }

    /// Takes the one answer a prompt has. Only [`Claim::Granted`] may be sent to the instance.
    pub fn claim(
        &self,
        profile: &ProfileName,
        run_id: &str,
        answer: &Answer,
        now_ms: i64,
    ) -> Result<Claim, LedgerError> {
        let mut conn = self.lock()?;
        let tx = conn.transaction().map_err(sql)?;
        let key = (profile.as_str(), run_id, answer.request_id.as_str());
        let row = tx
            .query_row(
                "SELECT generation,session_offered,expires_at,answered_at FROM hermes_prompts
                 WHERE profile=?1 AND run_id=?2 AND request_id=?3",
                key,
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, bool>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, Option<i64>>(3)?,
                    ))
                },
            )
            .optional()
            .map_err(sql)?;
        let Some((generation, session_offered, expires_at, answered_at)) = row else {
            return Ok(Claim::Unseen);
        };
        if answered_at.is_some() {
            return Ok(Claim::Answered);
        }
        if expires_at <= now_ms {
            return Ok(Claim::Expired);
        }
        if generation != answer.generation {
            return Ok(Claim::Stale);
        }
        if answer.choice == "session" && !session_offered {
            return Ok(Claim::NotOffered);
        }
        let changed = tx
            .execute(
                "UPDATE hermes_prompts SET answered_at=?4
                 WHERE profile=?1 AND run_id=?2 AND request_id=?3 AND answered_at IS NULL",
                (key.0, key.1, key.2, now_ms),
            )
            .map_err(sql)?;
        tx.commit().map_err(sql)?;
        Ok(if changed == 1 {
            Claim::Granted
        } else {
            Claim::Answered
        })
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
    fn a_prompt_is_answered_once_in_time_by_its_own_profile() -> R {
        let l = Ledger::in_memory().map_err(|e| e.0)?;
        let (a, b) = (profile("a")?, profile("b")?);
        let prompt = |id: &str| Prompt {
            run_id: "run_1".into(),
            request_id: id.into(),
            generation: 4,
            session_offered: false,
            ttl_s: 10,
        };
        let answer = |id: &str, generation, choice| Answer {
            request_id: id.into(),
            generation,
            choice,
        };
        let claim =
            |p: &ProfileName, run: &str, x: Answer, at| l.claim(p, run, &x, at).map_err(|e| e.0);
        l.saw(&a, &[prompt("q1"), prompt("q2")], 1_000)
            .map_err(|e| e.0)?;
        assert!(owns(&l, &a, Kind::Run, "run_1")?);
        assert_eq!(
            claim(&b, "run_1", answer("q1", 4, "once"), 2_000)?,
            Claim::Unseen
        );
        assert_eq!(
            claim(&a, "run_2", answer("q1", 4, "once"), 2_000)?,
            Claim::Unseen
        );
        assert_eq!(
            claim(&a, "run_1", answer("nope", 4, "once"), 2_000)?,
            Claim::Unseen
        );
        assert_eq!(
            claim(&a, "run_1", answer("q1", 3, "once"), 2_000)?,
            Claim::Stale
        );
        assert_eq!(
            claim(&a, "run_1", answer("q1", 4, "session"), 2_000)?,
            Claim::NotOffered
        );
        assert_eq!(
            claim(&a, "run_1", answer("q1", 4, "once"), 2_000)?,
            Claim::Granted
        );
        assert_eq!(
            claim(&a, "run_1", answer("q1", 4, "deny"), 2_001)?,
            Claim::Answered
        );
        // Seeing it again (a stream replay) neither reopens nor extends it.
        l.saw(&a, &[prompt("q1"), prompt("q2")], 9_000)
            .map_err(|e| e.0)?;
        assert_eq!(
            claim(&a, "run_1", answer("q1", 4, "once"), 9_001)?,
            Claim::Answered
        );
        assert_eq!(
            claim(&a, "run_1", answer("q2", 4, "once"), 11_000)?,
            Claim::Expired
        );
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
