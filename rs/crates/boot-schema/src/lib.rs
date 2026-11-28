//! cowork.db's boot schema (track R12): what core's start does to `UI_DATA_DIR/cowork.db` before it
//! serves anything, for the front to do once Node no longer starts first (the removal release calls
//! `noevia-server --ensure-schema`; nothing calls it before).
//!
//! In core's order (index.cjs): auth.cjs `createAuth` (the data directory, WAL and foreign keys, the
//! account tables and the v1/v2 migrations with v2's backfill; v3 `onboarded`; v4 `region`, `bucket`; v5
//! `insights_badge`, `insights_seen_at`; device-auth.cjs's tables and `replaced_by`;
//! `users.credential_epoch`; `passkeys.rp_id` and its backfill; the `instance_id`; the first-run setup
//! code for a database with no account; app-passwords.cjs's table), then tool-policy.cjs, dav-settings.cjs,
//! directory-mcp.cjs (with its three guarded column adds), rust-mcp-credentials.cjs, chatgpt-oauth.cjs and
//! diary-connectors.cjs. Every statement is core's own text ([`sql`]): SQLite keeps it in sqlite_master.
//! A second run changes nothing. Replayed on recorded Node boots (`tests/node_schema.rs`).
//!
//! Stricter than Node's start, which ran each statement on its own: everything after the pragmas is one
//! write transaction, so a run that fails leaves the database as it was; the first-run setup-code file
//! is written only after that commit (a run stopped before it leaves no file, and the next run makes a
//! new code), and one run at a time holds `boot-schema.lock`. A `directory_mcp_servers`
//! with `personal` but not `declared_json` (a Node start stopped between the pair) gets the missing
//! column, where Node's start would fail on it.

pub mod sql;

use rusqlite::{Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use std::path::Path;
use zeroize::Zeroizing;

/// The deployment values core's start reads.
#[derive(Debug, Clone, Default)]
pub struct Context {
    /// `PUBLIC_ORIGIN` ('' when unset).
    pub public_origin: String,
    /// `WEBAUTHN_RP_ID` ('' when unset).
    pub rp_id: String,
}

impl Context {
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Self {
        Context {
            public_origin: get("PUBLIC_ORIGIN").unwrap_or_default(),
            rp_id: get("WEBAUTHN_RP_ID").unwrap_or_default(),
        }
    }
}

/// What a boot did that its caller says aloud.
#[derive(Debug, Default)]
pub struct Booted {
    /// A new first-run setup code (core logs `FIRST-RUN SETUP CODE: <code>` and the file's path).
    pub setup_code: Option<Zeroizing<String>>,
}

#[derive(Debug)]
pub enum Error {
    /// The data directory could not be made, or the setup-code file could not be written.
    Io(std::io::Error),
    Sqlite(rusqlite::Error),
    /// An address core's `new URL()` refuses (core's start throws then).
    Origin,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(e) => write!(f, "cowork.db boot: {e}"),
            Error::Sqlite(e) => write!(f, "cowork.db boot: {e}"),
            Error::Origin => write!(f, "cowork.db boot: the public address is not a URL"),
        }
    }
}

impl std::error::Error for Error {}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Sqlite(e)
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

/// `db.prepare('PRAGMA table_info(<table>)').all().some((c) => c.name === <column>)`.
fn has_column(db: &Connection, table: &str, column: &str) -> Result<bool, Error> {
    let mut stmt = db.prepare(&format!("PRAGMA table_info({table})"))?;
    let names = stmt.query_map([], |row| row.get::<_, String>(1))?;
    for name in names {
        if name? == column {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `INSERT OR IGNORE INTO schema_migrations(version, applied_at) VALUES(<v>, unixepoch() * 1000)`.
fn version(db: &Connection, v: i64) -> Result<(), Error> {
    db.execute(
        &format!(
            "INSERT OR IGNORE INTO schema_migrations(version, applied_at) VALUES({v}, unixepoch() * 1000)"
        ),
        [],
    )?;
    Ok(())
}

/// auth.cjs `setting(key)`: the value, `None` for no row; `||` also skips ''.
fn setting(db: &Connection, key: &str) -> Result<Option<String>, Error> {
    Ok(db
        .query_row("SELECT value FROM settings WHERE key=?", [key], |r| {
            r.get::<_, String>(0)
        })
        .optional()?
        .filter(|v| !v.is_empty()))
}

/// auth.cjs `rpFor(origin)`: the address's host name, or `rpId` while the host is it or below it.
fn rp_for(origin: &str, rp_id: &str) -> Result<String, Error> {
    let host = if origin.is_empty() {
        "localhost".to_string()
    } else {
        url::Url::parse(origin)
            .map_err(|_| Error::Origin)?
            .host_str()
            .unwrap_or("")
            .to_string()
    };
    if !rp_id.is_empty() && (host == rp_id || host.ends_with(&format!(".{rp_id}"))) {
        Ok(rp_id.to_string())
    } else {
        Ok(host)
    }
}

/// `crypto.randomUUID()` from 16 random bytes.
fn uuid_v4(bytes: [u8; 16]) -> String {
    let mut out = String::with_capacity(36);
    for (i, b) in bytes.iter().enumerate() {
        let b = match i {
            6 => (b & 0x0f) | 0x40,
            8 => (b & 0x3f) | 0x80,
            _ => *b,
        };
        if matches!(i, 4 | 6 | 8 | 10) {
            out.push('-');
        }
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// `Buffer#toString('base64url')`.
fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |acc, (i, b)| acc | (u32::from(*b) << (16 - 8 * i)));
        for i in 0..=chunk.len() {
            let index = ((n >> (18 - 6 * i)) & 63) as usize;
            if let Some(c) = ALPHABET.get(index) {
                out.push(char::from(*c));
            }
        }
    }
    out
}

/// Every table the boot leaves in cowork.db (`tests/node_schema.rs` checks this list against what
/// [`ensure`] makes).
pub const TABLES: &[&str] = &[
    "schema_migrations",
    "settings",
    "users",
    "sessions",
    "passkeys",
    "challenges",
    "invitations",
    "recoveries",
    "audit_events",
    "storage_connections",
    "user_appearance",
    "user_features",
    "device_authorizations",
    "device_grants",
    "device_tokens",
    "app_passwords",
    "tool_policies",
    "dav_settings",
    "directory_mcp_servers",
    "mcp_oauth_clients",
    "mcp_oauth_tokens",
    "directory_mcp_user_keys",
    "chatgpt_oauth_tokens",
    "diary_connectors",
];

/// Whether `data_dir/cowork.db` holds a finished boot: every table in [`TABLES`], migration 5 and the
/// `instance_id` setting. [`ensure`] commits all of these in one transaction, so a database that has
/// them all is one a whole run left. Opened read-only: nothing is created or changed. A front started
/// without Node answers `/api/ready` from this (core's `processReady` meant its start-up, these steps
/// included, had run).
pub fn is_booted(data_dir: &Path) -> Result<bool, Error> {
    let path = data_dir.join("cowork.db");
    if !path.is_file() {
        return Ok(false);
    }
    match booted_in(&path, false) {
        // A WAL database closed cleanly has no -wal or -shm; a read-only open must then make the
        // -shm and fails where it cannot (a read-only folder or mount): "attempt to write a readonly
        // database", a false 503. With no -wal there is no writer (one holds its -wal open) and
        // nothing past the main file, so an immutable read is the same answer.
        Err(_) if !data_dir.join("cowork.db-wal").exists() => booted_in(&path, true),
        other => other,
    }
}

fn booted_in(path: &Path, immutable: bool) -> Result<bool, Error> {
    let flags =
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let db = if immutable {
        let mut uri = url::Url::from_file_path(std::path::absolute(path)?)
            .map_err(|()| Error::Io(std::io::Error::other("cowork.db's path is not a file URL")))?;
        uri.set_query(Some("immutable=1"));
        Connection::open_with_flags(uri.as_str(), flags | rusqlite::OpenFlags::SQLITE_OPEN_URI)?
    } else {
        Connection::open_with_flags(path, flags)?
    };
    db.busy_timeout(std::time::Duration::from_secs(2))?;
    for table in TABLES {
        let n: i64 = db.query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name=?",
            [table],
            |r| r.get(0),
        )?;
        if n != 1 {
            return Ok(false);
        }
    }
    let v5: i64 = db.query_row(
        "SELECT count(*) FROM schema_migrations WHERE version=5",
        [],
        |r| r.get(0),
    )?;
    Ok(v5 == 1 && setting(&db, "instance_id")?.is_some())
}

/// The whole boot, in core's order. `random` fills buffers from the caller's CSPRNG.
pub fn ensure(
    data_dir: &Path,
    ctx: &Context,
    random: &mut dyn FnMut(&mut [u8]),
) -> Result<Booted, Error> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(data_dir)?;
    // One boot at a time per data directory (two supervisors, or a restart racing a slow run): the
    // lock is held over the whole run, the setup-code file included, and released when `_lock` drops
    // (or the process dies). The file is never removed, so every run locks the same inode.
    let _lock = {
        use std::os::unix::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(data_dir.join(LOCK_FILE))?;
        file.lock()?;
        file
    };
    let mut conn = Connection::open(data_dir.join("cowork.db"))?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    conn.pragma_update_and_check(None, "journal_mode", "WAL", |_| Ok(()))?;
    conn.pragma_update(None, "foreign_keys", true)?;
    // Every step below in one write transaction: a run that fails anywhere leaves the database as it
    // was (SQLite's DDL is transactional; the statements' text, and so sqlite_master, is the same), so
    // no column pair is ever half added and the next run starts again from the same place.
    let db = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let setup_file = data_dir.join("first-run-setup-code");
    let booted = steps(&db, ctx, random, &setup_file)?;
    db.commit()?;
    // After the commit: the hash is saved, so the file's code is usable the moment it appears. A run
    // that fails here leaves a hash and no file; the next run (no account, no file) makes a new pair.
    if let Some(code) = &booted.setup_code {
        write_setup_file(data_dir, &setup_file, code)?;
    }
    Ok(booted)
}

/// The lock file [`ensure`] holds (in the data directory, never removed).
pub const LOCK_FILE: &str = "boot-schema.lock";

/// `first-run-setup-code`, whole or not at all: written to a temporary name, synced, then linked to
/// its name (a link never replaces an existing path, core's flag 'wx'), then the directory synced.
fn write_setup_file(data_dir: &Path, setup_file: &Path, code: &str) -> Result<(), Error> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let tmp = data_dir.join("first-run-setup-code.tmp");
    match std::fs::remove_file(&tmp) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let written = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(format!("{code}\n").as_bytes())?;
        file.sync_all()?;
        std::fs::hard_link(&tmp, setup_file)
    })();
    let _ = std::fs::remove_file(&tmp);
    written?;
    std::fs::File::open(data_dir)?.sync_all()?;
    Ok(())
}

/// The steps inside [`ensure`]'s transaction.
fn steps(
    db: &Connection,
    ctx: &Context,
    random: &mut dyn FnMut(&mut [u8]),
    setup_file: &Path,
) -> Result<Booted, Error> {
    db.execute_batch(sql::AUTH)?;
    // v3
    if !has_column(db, "user_features", "onboarded")? {
        db.execute_batch(sql::V3)?;
    }
    version(db, 3)?;
    // v4
    if !has_column(db, "storage_connections", "region")? {
        db.execute_batch(
            "ALTER TABLE storage_connections ADD COLUMN region TEXT NOT NULL DEFAULT 'us-east-1'",
        )?;
    }
    if !has_column(db, "storage_connections", "bucket")? {
        db.execute_batch(
            "ALTER TABLE storage_connections ADD COLUMN bucket TEXT NOT NULL DEFAULT ''",
        )?;
    }
    version(db, 4)?;
    // v5
    if !has_column(db, "user_features", "insights_badge")? {
        db.execute_batch(
            "ALTER TABLE user_features ADD COLUMN insights_badge INTEGER NOT NULL DEFAULT 0",
        )?;
    }
    if !has_column(db, "user_features", "insights_seen_at")? {
        db.execute_batch("ALTER TABLE user_features ADD COLUMN insights_seen_at INTEGER")?;
    }
    version(db, 5)?;
    // device-auth.cjs ensureDeviceSchema
    db.execute_batch(sql::DEVICE)?;
    if !has_column(db, "device_tokens", "replaced_by")? {
        db.execute_batch("ALTER TABLE device_tokens ADD COLUMN replaced_by TEXT")?;
    }
    if !has_column(db, "users", "credential_epoch")? {
        db.execute_batch(
            "ALTER TABLE users ADD COLUMN credential_epoch INTEGER NOT NULL DEFAULT 0",
        )?;
    }
    // The relying party a passkey made before rp_id was recorded belongs to.
    let origin = setting(db, "public_origin_admin")?
        .or_else(|| Some(ctx.public_origin.clone()).filter(|o| !o.is_empty()))
        .map_or_else(|| setting(db, "public_origin"), |o| Ok(Some(o)))?
        .unwrap_or_default();
    let relying_party = rp_for(&origin, &ctx.rp_id)?;
    if !has_column(db, "passkeys", "rp_id")? {
        db.execute_batch("ALTER TABLE passkeys ADD COLUMN rp_id TEXT")?;
    }
    let backfill = setting(db, "passkey_rp_id")?.unwrap_or(relying_party);
    db.execute(
        "UPDATE passkeys SET rp_id=? WHERE rp_id IS NULL",
        [backfill],
    )?;
    db.execute("DELETE FROM settings WHERE key='passkey_rp_id'", [])?;
    if setting(db, "instance_id")?.is_none() {
        let mut b = [0u8; 16];
        random(&mut b);
        db.execute(
            "INSERT OR IGNORE INTO settings(key,value) VALUES('instance_id',?)",
            [uuid_v4(b)],
        )?;
    }
    // The first-run setup code, for a database with no account yet.
    let mut booted = Booted::default();
    let users: i64 = db.query_row("SELECT count(*) AS n FROM users", [], |r| r.get(0))?;
    if users == 0 && !setup_file.exists() {
        let mut b = Zeroizing::new([0u8; 16]);
        random(b.as_mut_slice());
        let code = Zeroizing::new(base64url(b.as_slice()));
        // The file is written by [`ensure`] after the commit (write_setup_file), never before: a run
        // stopped between the two leaves no file, so the next run makes a new code and hash.
        db.execute(
            "INSERT OR REPLACE INTO settings(key,value) VALUES('setup_code_hash',?)",
            [format!("{:x}", Sha256::digest(code.as_bytes()))],
        )?;
        booted.setup_code = Some(code);
    }
    db.execute_batch(sql::APP_PASSWORDS)?;
    db.execute_batch(sql::TOOL_POLICIES)?;
    db.execute_batch(sql::DAV_SETTINGS)?;
    db.execute_batch(sql::DIRECTORY_MCP)?;
    let directory_column = |name: &str| -> Result<bool, Error> {
        Ok(db
            .query_row(
                "SELECT 1 FROM pragma_table_info('directory_mcp_servers') WHERE name=?",
                [name],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    };
    if !directory_column("headers_enc")? {
        db.execute_batch("ALTER TABLE directory_mcp_servers ADD COLUMN headers_enc TEXT")?;
    }
    if !directory_column("oauth")? {
        db.execute_batch(
            "ALTER TABLE directory_mcp_servers ADD COLUMN oauth INTEGER NOT NULL DEFAULT 0",
        )?;
    }
    if !directory_column("personal")? {
        db.execute_batch("ALTER TABLE directory_mcp_servers ADD COLUMN personal INTEGER NOT NULL DEFAULT 0; ALTER TABLE directory_mcp_servers ADD COLUMN declared_json TEXT NOT NULL DEFAULT '[]'")?;
    } else if !directory_column("declared_json")? {
        // The pair's second half, missing after a start that stopped between the two (Node's start
        // then fails on every read of the table): added with the same statement, so the same text.
        db.execute_batch(
            "ALTER TABLE directory_mcp_servers ADD COLUMN declared_json TEXT NOT NULL DEFAULT '[]'",
        )?;
    }
    db.execute_batch(sql::MCP_CREDENTIALS)?;
    db.execute_batch(sql::CHATGPT_OAUTH)?;
    db.execute_batch(sql::DIARY_CONNECTORS)?;
    Ok(booted)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_have_node_shapes() {
        assert_eq!(base64url(&[0xfb; 16]), "-_v7-_v7-_v7-_v7-_v7-w");
        assert_eq!(base64url(&[0u8; 16]).len(), 22);
        let id = uuid_v4([0xff; 16]);
        assert_eq!(id, "ffffffff-ffff-4fff-bfff-ffffffffffff");
        assert_eq!(rp_for("", "").unwrap(), "localhost");
        assert_eq!(rp_for("https://app.qa.test", "qa.test").unwrap(), "qa.test");
        assert_eq!(
            rp_for("https://app.qa.test", "other.test").unwrap(),
            "app.qa.test"
        );
        assert_eq!(rp_for("http://[::1]:3000", "").unwrap(), "[::1]");
        assert!(rp_for("not a url", "").is_err());
    }
}
