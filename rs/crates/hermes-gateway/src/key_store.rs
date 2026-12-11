//! Saved phone-app keys: `app-keys.db` in the gateway's state directory (`cowork.db` stays
//! read-only to the gateway).
//!
//! A row holds the key's public id and its peppered hash ([`crate::api_keys::KeyHasher`]), never
//! the key. The pepper is a separate secret file, so the database or a copy of it cannot even
//! confirm a guess. Restoring an old copy of this file brings revoked keys back: revoke again, or
//! replace the pepper (which ends every key).

use crate::api_keys::{AppKey, KeyHash, KeyHasher, KeyId, KeyRecord, PresentedKey};
use crate::identity::AccountId;
use crate::ledger::{open_private, LedgerError};
use rand_core::{OsRng, RngCore};
use server_store::rusqlite::{self, Connection, OptionalExtension};
use std::path::Path;
use std::sync::Mutex;
use zeroize::Zeroizing;

pub const KEY_FILE: &str = "app-keys.db";
/// Active keys one account may hold.
pub const MAX_ACTIVE_KEYS: i64 = 5;
/// A key ends this long after it was made.
pub const KEY_LIFETIME_MS: i64 = 90 * 24 * 60 * 60 * 1000;
/// Longest label, in characters.
pub const MAX_LABEL_CHARS: usize = 64;
/// `last_used_at` moves at most this often.
const TOUCH_EVERY_MS: i64 = 60 * 1000;

/// What may be shown about a key: never the key or its hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyInfo {
    pub id: String,
    pub label: String,
    pub credential_epoch: i64,
    pub created_at_ms: i64,
    pub expires_at_ms: i64,
    pub revoked_at_ms: Option<i64>,
    pub last_used_at_ms: Option<i64>,
}

/// A presented key that matched an active row. The caller still checks the account itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Matched {
    pub account: AccountId,
    pub key_id: String,
    /// The account's `credential_epoch` when the key was made.
    pub credential_epoch: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IssueError {
    /// Already [`MAX_ACTIVE_KEYS`] active keys.
    TooMany,
    /// No randomness or no database.
    Unavailable,
}

pub struct KeyStore {
    conn: Mutex<Connection>,
}

fn sql(e: rusqlite::Error) -> LedgerError {
    LedgerError(e.to_string())
}

impl KeyStore {
    pub fn open(state_dir: &Path) -> Result<KeyStore, LedgerError> {
        let conn = open_private(state_dir, KEY_FILE)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS hermes_app_keys(
               key_id TEXT PRIMARY KEY,
               account TEXT NOT NULL,
               hash TEXT NOT NULL,
               label TEXT NOT NULL,
               credential_epoch INTEGER NOT NULL,
               created_at INTEGER NOT NULL,
               expires_at INTEGER NOT NULL,
               revoked_at INTEGER,
               last_used_at INTEGER
             );",
        )
        .map_err(sql)?;
        Ok(KeyStore {
            conn: Mutex::new(conn),
        })
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Connection>, LedgerError> {
        self.conn
            .lock()
            .map_err(|_| LedgerError("key store lock poisoned".into()))
    }

    /// Makes one key. The returned [`AppKey`] is the only copy of it.
    pub fn issue(
        &self,
        hasher: &KeyHasher,
        account: &AccountId,
        credential_epoch: i64,
        label: &str,
        now_ms: i64,
    ) -> Result<(AppKey, KeyInfo), IssueError> {
        let mut entropy = Zeroizing::new([0u8; 32]);
        OsRng
            .try_fill_bytes(entropy.as_mut_slice())
            .map_err(|_| IssueError::Unavailable)?;
        let key = AppKey::from_entropy(&entropy);
        let info = KeyInfo {
            id: key.key_id().as_str().to_string(),
            label: label.to_string(),
            credential_epoch,
            created_at_ms: now_ms,
            expires_at_ms: now_ms.saturating_add(KEY_LIFETIME_MS),
            revoked_at_ms: None,
            last_used_at_ms: None,
        };
        let unavailable = |_| IssueError::Unavailable;
        let mut conn = self.lock().map_err(|_| IssueError::Unavailable)?;
        let tx = conn.transaction().map_err(unavailable)?;
        // Keys ended by a password change do not count against the limit.
        let active: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM hermes_app_keys
                 WHERE account=?1 AND revoked_at IS NULL AND expires_at>?2 AND credential_epoch=?3",
                (account.as_str(), now_ms, credential_epoch),
                |row| row.get(0),
            )
            .map_err(unavailable)?;
        if active >= MAX_ACTIVE_KEYS {
            return Err(IssueError::TooMany);
        }
        tx.execute(
            "INSERT INTO hermes_app_keys(key_id,account,hash,label,credential_epoch,created_at,expires_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7)",
            (
                info.id.as_str(),
                account.as_str(),
                hasher.hash_new(&key).as_str(),
                label,
                credential_epoch,
                info.created_at_ms,
                info.expires_at_ms,
            ),
        )
        .map_err(unavailable)?;
        tx.commit().map_err(unavailable)?;
        Ok((key, info))
    }

    /// The account's keys, newest first.
    pub fn list(&self, account: &AccountId) -> Result<Vec<KeyInfo>, LedgerError> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(
                "SELECT key_id,label,credential_epoch,created_at,expires_at,revoked_at,last_used_at
                 FROM hermes_app_keys WHERE account=?1 ORDER BY created_at DESC, key_id LIMIT 100",
            )
            .map_err(sql)?;
        let rows = stmt
            .query_map([account.as_str()], |row| {
                Ok(KeyInfo {
                    id: row.get(0)?,
                    label: row.get(1)?,
                    credential_epoch: row.get(2)?,
                    created_at_ms: row.get(3)?,
                    expires_at_ms: row.get(4)?,
                    revoked_at_ms: row.get(5)?,
                    last_used_at_ms: row.get(6)?,
                })
            })
            .map_err(sql)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sql)?;
        Ok(rows)
    }

    /// Ends one of the account's own keys at once. `false`: the account has no such key.
    pub fn revoke(
        &self,
        account: &AccountId,
        key_id: &str,
        now_ms: i64,
    ) -> Result<bool, LedgerError> {
        self.lock()?
            .execute(
                "UPDATE hermes_app_keys SET revoked_at=COALESCE(revoked_at,?3)
                 WHERE account=?1 AND key_id=?2",
                (account.as_str(), key_id, now_ms),
            )
            .map(|changed| changed > 0)
            .map_err(sql)
    }

    /// The row the presented key belongs to, if its hash matches and it is neither revoked nor
    /// expired.
    pub fn authenticate(
        &self,
        hasher: &KeyHasher,
        presented: &PresentedKey,
        now_ms: i64,
    ) -> Result<Option<Matched>, LedgerError> {
        let id: KeyId = presented.key_id();
        let conn = self.lock()?;
        let row = conn
            .query_row(
                "SELECT account,hash,label,credential_epoch,created_at,expires_at,revoked_at,last_used_at
                 FROM hermes_app_keys WHERE key_id=?1",
                [id.as_str()],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, i64>(3)?,
                        row.get::<_, i64>(4)?,
                        row.get::<_, i64>(5)?,
                        row.get::<_, Option<i64>>(6)?,
                        row.get::<_, Option<i64>>(7)?,
                    ))
                },
            )
            .optional()
            .map_err(sql)?;
        let Some((account, hash, label, epoch, created, expires, revoked, used)) = row else {
            return Ok(None);
        };
        let (Ok(account), Some(hash)) = (AccountId::new(&account), KeyHash::from_stored(&hash))
        else {
            return Ok(None);
        };
        let record = KeyRecord {
            key_id: id.clone(),
            hash,
            account,
            label,
            web_default: false,
            created_at_ms: created,
            expires_at_ms: Some(expires),
            revoked_at_ms: revoked,
        };
        let Some(account) = record.authenticate(hasher, presented, now_ms) else {
            return Ok(None);
        };
        if used.is_none_or(|at| now_ms.saturating_sub(at) >= TOUCH_EVERY_MS) {
            conn.execute(
                "UPDATE hermes_app_keys SET last_used_at=?2 WHERE key_id=?1",
                (id.as_str(), now_ms),
            )
            .map_err(sql)?;
        }
        Ok(Some(Matched {
            account: account.clone(),
            key_id: id.as_str().to_string(),
            credential_epoch: epoch,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn account(id: &str) -> Result<AccountId, String> {
        AccountId::new(id).map_err(|e| format!("{e:?}"))
    }

    fn present(key: &AppKey) -> Result<PresentedKey, &'static str> {
        PresentedKey::parse(key.expose_once()).ok_or("shape")
    }

    #[test]
    fn issue_authenticate_revoke_and_expire() -> R {
        let d = tempfile::tempdir()?;
        let store = KeyStore::open(d.path()).map_err(|e| e.0)?;
        let hasher = KeyHasher::new(vec![7; 32]).map_err(|e| format!("{e:?}"))?;
        let (a, b) = (account("qa-a")?, account("qa-b")?);
        let (key, info) = store
            .issue(&hasher, &a, 3, "phone", 1_000)
            .map_err(|e| format!("{e:?}"))?;
        let matched = store
            .authenticate(&hasher, &present(&key)?, 2_000)
            .map_err(|e| e.0)?;
        assert_eq!(
            matched.map(|m| (m.account, m.credential_epoch)),
            Some((a.clone(), 3))
        );
        // The file holds a hash, never the key.
        let file = std::fs::read(d.path().join(KEY_FILE))?;
        let body = key.expose_once().get(12..).ok_or("short")?.as_bytes();
        assert!(!file.windows(body.len()).any(|w| w == body));
        // Another pepper cannot use the same database.
        let other = KeyHasher::new(vec![8; 32]).map_err(|e| format!("{e:?}"))?;
        assert_eq!(
            store
                .authenticate(&other, &present(&key)?, 2_000)
                .map_err(|e| e.0)?,
            None
        );
        // Another account cannot revoke it.
        assert!(!store.revoke(&b, &info.id, 2_000).map_err(|e| e.0)?);
        assert!(store.list(&b).map_err(|e| e.0)?.is_empty());
        assert!(store
            .authenticate(&hasher, &present(&key)?, info.expires_at_ms)
            .map_err(|e| e.0)?
            .is_none());
        assert!(store.revoke(&a, &info.id, 3_000).map_err(|e| e.0)?);
        assert!(store
            .authenticate(&hasher, &present(&key)?, 3_000)
            .map_err(|e| e.0)?
            .is_none());
        Ok(())
    }

    #[test]
    fn at_most_five_active_keys() -> R {
        let d = tempfile::tempdir()?;
        let store = KeyStore::open(d.path()).map_err(|e| e.0)?;
        let hasher = KeyHasher::new(vec![7; 32]).map_err(|e| format!("{e:?}"))?;
        let a = account("qa-a")?;
        let mut first = None;
        for n in 0..MAX_ACTIVE_KEYS {
            let (_, info) = store
                .issue(&hasher, &a, 0, "p", n)
                .map_err(|e| format!("{e:?}"))?;
            first.get_or_insert(info.id);
        }
        assert_eq!(
            store.issue(&hasher, &a, 0, "p", 10).map(|_| ()),
            Err(IssueError::TooMany)
        );
        store
            .revoke(&a, &first.ok_or("none")?, 11)
            .map_err(|e| e.0)?;
        assert!(store.issue(&hasher, &a, 0, "p", 12).is_ok());
        Ok(())
    }
}
