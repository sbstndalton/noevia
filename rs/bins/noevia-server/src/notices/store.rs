//! Persistent storage for push subscriptions inside the existing `UI_DATA_DIR/cowork.db`.
//!
//! Rollback safety:
//! - Does NOT bump `schema_migrations.version` (older releases still open `cowork.db` cleanly).
//! - Declares NO foreign key constraints targeting `sessions` or `users`, so an older release's
//!   `server_store::Writer` authorizer never hits `SQLITE_AUTH` on a cascade when deleting a
//!   session or account.
//! - Instead, dead subscriptions are deleted eagerly on every session-end hook AND swept whenever
//!   subscriptions are listed, checked, or sent (`JOIN sessions JOIN users`).
//! - Stores NO notice history.

use super::{Kind, ALARMS};
use rand_core::{OsRng, RngCore};
use server_auth::identity::IDLE_MS;
use server_store::rusqlite::{
    self, params, Connection, OpenFlags, OptionalExtension, TransactionBehavior,
};
use std::path::{Path, PathBuf};

/// Maximum number of push devices per account.
pub const MAX_DEVICES_PER_ACCOUNT: usize = 10;
/// Minimum interval between `/test` pushes for the same device (ms).
pub const TEST_COOLDOWN_MS: i64 = 30_000;

const SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS push_subscriptions(
  id TEXT PRIMARY KEY,
  user_id TEXT NOT NULL,
  session_hash TEXT NOT NULL,
  endpoint TEXT NOT NULL,
  p256dh TEXT NOT NULL,
  auth TEXT NOT NULL,
  name TEXT NOT NULL,
  kinds TEXT NOT NULL,
  vapid_fp TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  state TEXT NOT NULL DEFAULT 'ok',
  failing_since INTEGER,
  last_test_at INTEGER,
  UNIQUE(user_id, endpoint)
);
CREATE TABLE IF NOT EXISTS notice_counts(
  user_id TEXT PRIMARY KEY,
  counts TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS notice_owed(
  device_id TEXT NOT NULL,
  kind TEXT NOT NULL,
  count INTEGER NOT NULL,
  PRIMARY KEY(device_id, kind)
);
CREATE INDEX IF NOT EXISTS push_subscriptions_user_idx ON push_subscriptions(user_id);
CREATE INDEX IF NOT EXISTS push_subscriptions_session_idx ON push_subscriptions(session_hash);
";

#[derive(Debug, Clone)]
pub struct Device {
    pub id: String,
    pub user_id: String,
    pub session_hash: String,
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
    pub name: String,
    pub kinds: Vec<String>,
    pub created_at: i64,
    pub state: DeviceState,
}

/// An alarm that a device hasn't got yet. `count` is the number it was told for: another one is another alarm.
#[derive(Debug, Clone)]
pub struct Owed {
    pub device: Device,
    pub kind: Kind,
    pub count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceState {
    Ok,
    Failing { since_ms: i64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreErr {
    TooMany,
    NotFound,
    RateLimited { retry_after_s: u64 },
    Unavailable,
}

impl From<rusqlite::Error> for StoreErr {
    fn from(_: rusqlite::Error) -> Self {
        StoreErr::Unavailable
    }
}

#[derive(Clone)]
pub struct Store {
    db_path: PathBuf,
    vapid_fp: String,
}

impl Store {
    pub fn new(data_dir: &Path, vapid_fp: String) -> Self {
        Store {
            db_path: server_store::db_path(data_dir),
            vapid_fp,
        }
    }

    /// Create `push_subscriptions` if missing and drop any subscriptions bound to an older VAPID
    /// key pair.
    pub fn ensure(&self) -> Result<(), StoreErr> {
        let conn = self.open()?;
        conn.execute_batch(SCHEMA_SQL)?;
        conn.execute(
            "DELETE FROM push_subscriptions WHERE vapid_fp <> ?1",
            [&self.vapid_fp],
        )?;
        Ok(())
    }

    /// Open the EXISTING `cowork.db` read/write (never `SQLITE_OPEN_CREATE`: only
    /// `--ensure-schema`/Node may create `cowork.db`).
    fn open(&self) -> Result<Connection, StoreErr> {
        let conn = Connection::open_with_flags(&self.db_path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        conn.busy_timeout(server_store::BUSY_TIMEOUT)?;
        Ok(conn)
    }

    fn has_table(conn: &Connection) -> Result<bool, StoreErr> {
        let exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='push_subscriptions')",
            [],
            |r| r.get(0),
        )?;
        Ok(exists)
    }

    /// Delete subscriptions whose VAPID key no longer matches or whose session/user is gone,
    /// expired, idle, disabled, or no longer an admin.
    fn sweep_dead(conn: &Connection, now_ms: i64, vapid_fp: &str) -> Result<usize, StoreErr> {
        let n = conn.execute(
            "DELETE FROM push_subscriptions
             WHERE vapid_fp <> ?1
                OR NOT EXISTS (
                    SELECT 1 FROM sessions s
                    JOIN users u ON u.id = s.user_id
                    WHERE s.id_hash = push_subscriptions.session_hash
                      AND s.user_id = push_subscriptions.user_id
                      AND (u.disabled_at IS NULL OR u.disabled_at = 0)
                      AND u.role = 'admin'
                      AND s.expires_at > ?2
                      AND (s.last_seen_at + ?3) > ?2
                )",
            params![vapid_fp, now_ms, IDLE_MS as i64],
        )?;
        Ok(n)
    }

    pub fn list_devices(&self, user_id: &str, now_ms: i64) -> Result<Vec<Device>, StoreErr> {
        let conn = self.open()?;
        if !Self::has_table(&conn)? {
            return Ok(Vec::new());
        }
        self.live(&conn, user_id, now_ms)
    }

    fn live(&self, conn: &Connection, user_id: &str, now_ms: i64) -> Result<Vec<Device>, StoreErr> {
        let _ = Self::sweep_dead(conn, now_ms, &self.vapid_fp)?;
        let mut stmt = conn.prepare(
            "SELECT p.id, p.user_id, p.session_hash, p.endpoint, p.p256dh, p.auth, p.name, p.kinds, p.created_at, p.state, p.failing_since
             FROM push_subscriptions p
             JOIN sessions s ON s.id_hash = p.session_hash AND s.user_id = p.user_id
             JOIN users u ON u.id = p.user_id
             WHERE p.user_id = ?1
               AND p.vapid_fp = ?2
               AND (u.disabled_at IS NULL OR u.disabled_at = 0)
               AND u.role = 'admin'
               AND s.expires_at > ?3
               AND (s.last_seen_at + ?4) > ?3
             ORDER BY p.created_at ASC, p.id ASC",
        )?;
        let rows = stmt.query_map(
            params![user_id, &self.vapid_fp, now_ms, IDLE_MS as i64],
            row_to_device,
        )?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_device(
        &self,
        user_id: &str,
        session_hash: &str,
        endpoint: &str,
        p256dh: &str,
        auth: &str,
        name: &str,
        kinds: &[String],
        now_ms: i64,
    ) -> Result<String, StoreErr> {
        let kinds_json = serde_json::to_string(kinds).map_err(|_| StoreErr::Unavailable)?;
        let mut conn = self.open()?;
        if !Self::has_table(&conn)? {
            conn.execute_batch(SCHEMA_SQL)?;
        }
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let _ = Self::sweep_dead(&tx, now_ms, &self.vapid_fp)?;
        let existing: Option<String> = tx
            .query_row(
                "SELECT id FROM push_subscriptions WHERE user_id = ?1 AND endpoint = ?2",
                params![user_id, endpoint],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(id) = existing {
            tx.execute(
                "UPDATE push_subscriptions
                 SET session_hash = ?1, p256dh = ?2, auth = ?3, name = ?4, kinds = ?5,
                     vapid_fp = ?6, updated_at = ?7, state = 'ok', failing_since = NULL
                 WHERE id = ?8 AND user_id = ?9",
                params![
                    session_hash,
                    p256dh,
                    auth,
                    name,
                    &kinds_json,
                    &self.vapid_fp,
                    now_ms,
                    &id,
                    user_id,
                ],
            )?;
            tx.commit()?;
            return Ok(id);
        }
        let count: i64 = tx.query_row(
            "SELECT count(*) FROM push_subscriptions WHERE user_id = ?1",
            [user_id],
            |r| r.get(0),
        )?;
        if count >= MAX_DEVICES_PER_ACCOUNT as i64 {
            return Err(StoreErr::TooMany);
        }
        let id = new_device_id();
        tx.execute(
            "INSERT INTO push_subscriptions
               (id, user_id, session_hash, endpoint, p256dh, auth, name, kinds, vapid_fp, created_at, updated_at, state, failing_since, last_test_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10, 'ok', NULL, NULL)",
            params![
                &id,
                user_id,
                session_hash,
                endpoint,
                p256dh,
                auth,
                name,
                &kinds_json,
                &self.vapid_fp,
                now_ms,
            ],
        )?;
        tx.commit()?;
        Ok(id)
    }

    pub fn delete_device(&self, user_id: &str, device_id: &str) -> Result<bool, StoreErr> {
        let conn = self.open()?;
        if !Self::has_table(&conn)? {
            return Ok(false);
        }
        let n = conn.execute(
            "DELETE FROM push_subscriptions WHERE id = ?1 AND user_id = ?2",
            params![device_id, user_id],
        )?;
        Ok(n > 0)
    }

    pub fn delete_by_id(&self, device_id: &str) -> Result<bool, StoreErr> {
        let conn = self.open()?;
        if !Self::has_table(&conn)? {
            return Ok(false);
        }
        let n = conn.execute("DELETE FROM push_subscriptions WHERE id = ?1", [device_id])?;
        Ok(n > 0)
    }

    pub fn claim_test_send(
        &self,
        user_id: &str,
        device_id: &str,
        now_ms: i64,
    ) -> Result<Device, StoreErr> {
        let mut conn = self.open()?;
        if !Self::has_table(&conn)? {
            return Err(StoreErr::NotFound);
        }
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let _ = Self::sweep_dead(&tx, now_ms, &self.vapid_fp)?;
        let row: Option<(Device, Option<i64>)> = tx
            .query_row(
                "SELECT p.id, p.user_id, p.session_hash, p.endpoint, p.p256dh, p.auth, p.name, p.kinds, p.created_at, p.state, p.failing_since, p.last_test_at
                 FROM push_subscriptions p
                 JOIN sessions s ON s.id_hash = p.session_hash AND s.user_id = p.user_id
                 JOIN users u ON u.id = p.user_id
                 WHERE p.id = ?1
                   AND p.user_id = ?2
                   AND p.vapid_fp = ?3
                   AND (u.disabled_at IS NULL OR u.disabled_at = 0)
                   AND u.role = 'admin'
                   AND s.expires_at > ?4
                   AND (s.last_seen_at + ?5) > ?4",
                params![device_id, user_id, &self.vapid_fp, now_ms, IDLE_MS as i64],
                |r| {
                    let dev = row_to_device(r)?;
                    let last_test: Option<i64> = r.get(11)?;
                    Ok((dev, last_test))
                },
            )
            .optional()?;
        let Some((device, last_test)) = row else {
            return Err(StoreErr::NotFound);
        };
        if let Some(last) = last_test {
            let elapsed = now_ms.saturating_sub(last);
            if elapsed < TEST_COOLDOWN_MS {
                let remaining_ms = TEST_COOLDOWN_MS - elapsed;
                let retry_after_s = ((remaining_ms + 999) / 1000).max(1) as u64;
                return Err(StoreErr::RateLimited { retry_after_s });
            }
        }
        tx.execute(
            "UPDATE push_subscriptions SET last_test_at = ?1 WHERE id = ?2 AND user_id = ?3",
            params![now_ms, device_id, user_id],
        )?;
        tx.commit()?;
        Ok(device)
    }

    pub fn active_for_kind(
        &self,
        user_id: &str,
        kind: &str,
        now_ms: i64,
    ) -> Result<Vec<Device>, StoreErr> {
        let all = self.list_devices(user_id, now_ms)?;
        Ok(all
            .into_iter()
            .filter(|d| d.kinds.iter().any(|k| k == kind))
            .collect())
    }

    pub fn has_any_for_kind(
        &self,
        user_id: &str,
        kind: &str,
        now_ms: i64,
    ) -> Result<bool, StoreErr> {
        Ok(!self.active_for_kind(user_id, kind, now_ms)?.is_empty())
    }

    /// Whether a live device wants any notice at all.
    pub fn has_any(&self, user_id: &str, now_ms: i64) -> Result<bool, StoreErr> {
        Ok(self
            .list_devices(user_id, now_ms)?
            .iter()
            .any(|d| !d.kinds.is_empty()))
    }

    /// Keeps the bare counts her door says, and in the same step what is owed to every device that wants it: neither is there without the
    /// other. A count that is left out says nothing; any other one above 0 is an alarm, also a lower one, because then her door counts anew.
    /// The very first answer only sets them. Whether anything is owed now.
    pub fn count(
        &self,
        user_id: &str,
        counts: [Option<u32>; 3],
        now_ms: i64,
    ) -> Result<bool, StoreErr> {
        let mut conn = self.open()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let before: Option<String> = tx
            .query_row(
                "SELECT counts FROM notice_counts WHERE user_id = ?1",
                [user_id],
                |r| r.get(0),
            )
            .optional()?;
        let before = before.and_then(|t| serde_json::from_str::<[u32; 3]>(&t).ok());
        let was = before.unwrap_or_default();
        let mut now = was;
        for (now, said) in now.iter_mut().zip(counts) {
            *now = said.unwrap_or(*now);
        }
        let mut owes = false;
        if before != Some(now) {
            let text = serde_json::to_string(&now).map_err(|_| StoreErr::Unavailable)?;
            tx.execute(
                "INSERT INTO notice_counts (user_id, counts) VALUES (?1, ?2)
                 ON CONFLICT(user_id) DO UPDATE SET counts = excluded.counts",
                params![user_id, text],
            )?;
        }
        if before.is_some() {
            let devices = self.live(&tx, user_id, now_ms)?;
            for ((kind, was), now) in ALARMS.into_iter().zip(was).zip(now) {
                if now == was || now == 0 {
                    continue;
                }
                for d in &devices {
                    if d.kinds.iter().any(|k| k == kind.as_str()) {
                        tx.execute(
                            "INSERT OR REPLACE INTO notice_owed (device_id, kind, count) VALUES (?1, ?2, ?3)",
                            params![&d.id, kind.as_str(), now],
                        )?;
                        owes = true;
                    }
                }
            }
        }
        tx.commit()?;
        Ok(owes)
    }

    /// Everything that is owed to a device that is still there; the rest is forgotten with its device.
    pub fn owed(&self, now_ms: i64) -> Result<Vec<Owed>, StoreErr> {
        let conn = self.open()?;
        if !Self::has_table(&conn)? {
            return Ok(Vec::new());
        }
        let _ = Self::sweep_dead(&conn, now_ms, &self.vapid_fp)?;
        conn.execute(
            "DELETE FROM notice_owed WHERE device_id NOT IN (SELECT id FROM push_subscriptions)",
            [],
        )?;
        let mut stmt = conn.prepare(
            "SELECT p.id, p.user_id, p.session_hash, p.endpoint, p.p256dh, p.auth, p.name, p.kinds, p.created_at, p.state, p.failing_since, o.kind, o.count
             FROM notice_owed o JOIN push_subscriptions p ON p.id = o.device_id
             ORDER BY p.created_at ASC, p.id ASC, o.kind ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                row_to_device(r)?,
                r.get::<_, String>(11)?,
                r.get::<_, u32>(12)?,
            ))
        })?;
        let mut all = Vec::new();
        for row in rows {
            let (device, kind, count) = row?;
            if let Some(kind) = Kind::from_subscribable(&kind) {
                all.push(Owed {
                    device,
                    kind,
                    count,
                });
            }
        }
        Ok(all)
    }

    /// The device has got it. A newer one of the same kind stays owed.
    pub fn settle(&self, device_id: &str, kind: &str, count: u32) -> Result<(), StoreErr> {
        self.open()?.execute(
            "DELETE FROM notice_owed WHERE device_id = ?1 AND kind = ?2 AND count = ?3",
            params![device_id, kind, count],
        )?;
        Ok(())
    }

    /// Nobody is told any more: what happens until somebody is again isn't news then.
    pub fn forget_counts(&self, user_id: &str) -> Result<(), StoreErr> {
        self.open()?
            .execute("DELETE FROM notice_counts WHERE user_id = ?1", [user_id])?;
        Ok(())
    }

    pub fn mark_ok(&self, device_id: &str) -> Result<(), StoreErr> {
        let conn = self.open()?;
        if !Self::has_table(&conn)? {
            return Ok(());
        }
        conn.execute(
            "UPDATE push_subscriptions SET state = 'ok', failing_since = NULL WHERE id = ?1",
            [device_id],
        )?;
        Ok(())
    }

    pub fn mark_failing(&self, device_id: &str, now_ms: i64) -> Result<(), StoreErr> {
        let conn = self.open()?;
        if !Self::has_table(&conn)? {
            return Ok(());
        }
        conn.execute(
            "UPDATE push_subscriptions SET state = 'failing', failing_since = COALESCE(failing_since, ?2) WHERE id = ?1",
            params![device_id, now_ms],
        )?;
        Ok(())
    }

    pub fn delete_by_session(&self, session_hash: &str) -> Result<usize, StoreErr> {
        let conn = self.open()?;
        if !Self::has_table(&conn)? {
            return Ok(0);
        }
        let n = conn.execute(
            "DELETE FROM push_subscriptions WHERE session_hash = ?1",
            [session_hash],
        )?;
        Ok(n)
    }

    pub fn delete_by_user(&self, user_id: &str) -> Result<usize, StoreErr> {
        let conn = self.open()?;
        if !Self::has_table(&conn)? {
            return Ok(0);
        }
        let n = conn.execute(
            "DELETE FROM push_subscriptions WHERE user_id = ?1",
            [user_id],
        )?;
        Ok(n)
    }

    pub fn sweep(&self, now_ms: i64) -> Result<usize, StoreErr> {
        let conn = self.open()?;
        if !Self::has_table(&conn)? {
            return Ok(0);
        }
        Self::sweep_dead(&conn, now_ms, &self.vapid_fp)
    }
}

fn row_to_device(r: &rusqlite::Row<'_>) -> rusqlite::Result<Device> {
    let kinds_raw: String = r.get(7)?;
    let kinds: Vec<String> = serde_json::from_str(&kinds_raw).unwrap_or_default();
    let state_str: String = r.get(9)?;
    let failing_since: Option<i64> = r.get(10)?;
    let state = if state_str == "failing" {
        DeviceState::Failing {
            since_ms: failing_since.unwrap_or(0),
        }
    } else {
        DeviceState::Ok
    };
    Ok(Device {
        id: r.get(0)?,
        user_id: r.get(1)?,
        session_hash: r.get(2)?,
        endpoint: r.get(3)?,
        p256dh: r.get(4)?,
        auth: r.get(5)?,
        name: r.get(6)?,
        kinds,
        created_at: r.get(8)?,
        state,
    })
}

fn new_device_id() -> String {
    let mut b = [0u8; 12];
    OsRng.fill_bytes(&mut b);
    let mut id = String::with_capacity(3 + 24);
    id.push_str("nd_");
    for byte in b {
        use std::fmt::Write;
        let _ = write!(&mut id, "{byte:02x}");
    }
    id
}
