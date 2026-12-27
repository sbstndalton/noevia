//! On-disk storage for Novie's ask-bigger state, counters, sealed entries and audit events.
//!
//! Files live under `<data_dir>/users/<account>/`:
//! - `novie-ask.json`: switches (off by default), selected model, pause/switch-off state, today's refused count.
//! - `novie-ask-count.json`: rolling 24-hour start times. Deleting the list never touches this file.
//! - `novie-asks/<id>`: each question and answer, sealed with `secret-envelope` bound to the account and ask id.

use super::types::{
    is_ask_id, truncate_chars, AskProviderId, DAY_S, HOUR_S, LIST_TEXT_CHARS, MAX_ASK_AGE_S,
    MAX_STORED_ASKS,
};
use crate::identity;
use rand_core::RngCore as _;
use secret_envelope::{Binding, Owner};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use server_auth::secrets::SecretKeys;
use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};

/// Atomically writes `data` with mode 0600 (temp file, fsync, rename, parent dir fsync).
fn write_atomic_0600(path: &Path, data: &str) -> Result<(), ()> {
    use std::os::unix::fs::OpenOptionsExt as _;
    let parent = path.parent().ok_or(())?;
    let name = path.file_name().and_then(|n| n.to_str()).ok_or(())?;
    let mut rnd = [0u8; 8];
    rand_core::OsRng.try_fill_bytes(&mut rnd).map_err(|_| ())?;
    let suffix: String = rnd.iter().map(|b| format!("{b:02x}")).collect();
    let tmp = parent.join(format!(".{name}.{suffix}.tmp"));
    let written = (|| -> std::io::Result<()> {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(data.as_bytes())?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)?;
        if let Ok(d) = std::fs::File::open(parent) {
            let _ = d.sync_all();
        }
        Ok(())
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return Err(());
    }
    Ok(())
}

const SETTINGS_FILE: &str = "novie-ask.json";
const COUNT_FILE: &str = "novie-ask-count.json";
const ASKS_DIR: &str = "novie-asks";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProviderConfig {
    pub on: bool,
    /// First version: always `"signin"`.
    pub way: String,
    pub model: Option<String>,
    /// Why it was switched off automatically: `"refused"`, `"signed_out"`, or `""`.
    pub why: String,
    pub switched_off_at: Option<i64>,
    pub paused_until: Option<i64>,
    /// `"limit"` or `"failures"` when paused, else `""`.
    #[serde(default)]
    pub pause_why: String,
    #[serde(default)]
    pub consecutive_failures: u32,
}

impl Default for ProviderConfig {
    fn default() -> Self {
        Self {
            on: false,
            way: "signin".to_owned(),
            model: None,
            why: String::new(),
            switched_off_at: None,
            paused_until: None,
            pause_why: String::new(),
            consecutive_failures: 0,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RefusedToday {
    /// UTC day number (`unix_s / 86400`).
    pub day: i64,
    pub count: u64,
    pub last: String,
    pub at: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AskSettings {
    pub version: u32,
    pub providers: BTreeMap<String, ProviderConfig>,
    #[serde(default)]
    pub refused_today: RefusedToday,
}

impl Default for AskSettings {
    fn default() -> Self {
        let mut providers = BTreeMap::new();
        for p in AskProviderId::ALL {
            providers.insert(p.as_str().to_owned(), ProviderConfig::default());
        }
        Self {
            version: 1,
            providers,
            refused_today: RefusedToday::default(),
        }
    }
}

impl AskSettings {
    pub fn provider(&self, id: AskProviderId) -> ProviderConfig {
        self.providers
            .get(id.as_str())
            .cloned()
            .unwrap_or_default()
    }

    pub fn provider_mut(&mut self, id: AskProviderId) -> &mut ProviderConfig {
        self.providers.entry(id.as_str().to_owned()).or_default()
    }

    pub fn note_refusal(&mut self, code: &str, now_s: i64) {
        let day = now_s.div_euclid(DAY_S);
        if self.refused_today.day != day {
            self.refused_today = RefusedToday {
                day,
                count: 0,
                last: String::new(),
                at: None,
            };
        }
        self.refused_today.count = self.refused_today.count.saturating_add(1);
        self.refused_today.last = code.to_owned();
        self.refused_today.at = Some(now_s);
    }

    pub fn refused_today_json(&self, now_s: i64) -> Value {
        let day = now_s.div_euclid(DAY_S);
        if self.refused_today.day != day || self.refused_today.count == 0 {
            json!({"count": 0, "last": "", "at": null})
        } else {
            json!({"count": self.refused_today.count, "last": self.refused_today.last, "at": self.refused_today.at})
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AskCounts {
    pub version: u32,
    pub started_at: Vec<i64>,
}

impl Default for AskCounts {
    fn default() -> Self {
        Self {
            version: 1,
            started_at: Vec::new(),
        }
    }
}

impl AskCounts {
    pub fn prune(&mut self, now_s: i64) {
        let cutoff = now_s.saturating_sub(DAY_S);
        self.started_at.retain(|&t| t > cutoff);
    }

    pub fn used_json(&self, now_s: i64) -> Value {
        let hour_cutoff = now_s.saturating_sub(HOUR_S);
        let day_cutoff = now_s.saturating_sub(DAY_S);
        let mut hour_count: usize = 0;
        let mut day_count: usize = 0;
        let mut oldest_hour: Option<i64> = None;
        let mut oldest_day: Option<i64> = None;
        for &t in &self.started_at {
            if t > day_cutoff {
                day_count += 1;
                oldest_day = Some(oldest_day.map_or(t, |o| o.min(t)));
            }
            if t > hour_cutoff {
                hour_count += 1;
                oldest_hour = Some(oldest_hour.map_or(t, |o| o.min(t)));
            }
        }
        json!({
            "hour": hour_count,
            "day": day_count,
            "monthCents": 0,
            "reservedCents": 0,
            "resets": {
                "hour": oldest_hour.map(|t| t.saturating_add(HOUR_S)),
                "day": oldest_day.map(|t| t.saturating_add(DAY_S)),
                "month": null,
            }
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoredAsk {
    pub id: String,
    pub at: i64,
    pub provider: String,
    pub model: String,
    pub way: String,
    /// `running`, `done`, `gave_way`, `paused`, `refused`, `failed`, `too_long`, `stopped`.
    pub state: String,
    pub question: String,
    pub answer: String,
    pub cut: bool,
    /// Error code for `GET /api/novie/v1/ask/{id}` when `state` is terminal failure.
    pub error: Option<String>,
    pub say: Option<String>,
    pub until: Option<i64>,
    pub seconds: Option<f64>,
    pub cents: Option<u64>,
}

impl StoredAsk {
    pub fn to_admin_json(&self, truncate: bool) -> Value {
        let (question, q_cut) = if truncate {
            truncate_chars(&self.question, LIST_TEXT_CHARS)
        } else {
            (self.question.clone(), false)
        };
        let (answer, a_cut) = if truncate {
            truncate_chars(&self.answer, LIST_TEXT_CHARS)
        } else {
            (self.answer.clone(), false)
        };
        json!({
            "id": self.id,
            "at": self.at,
            "provider": self.provider,
            "model": self.model,
            "way": self.way,
            "state": self.state,
            "question": question,
            "questionCut": q_cut,
            "answer": answer,
            "answerCut": a_cut,
            "seconds": self.seconds,
            "cents": self.cents,
        })
    }
}

fn read_opt(path: &Path) -> Result<Option<Vec<u8>>, ()> {
    match std::fs::read(path) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(()),
    }
}

/// Loads `novie-ask.json`. Missing file means default (all off); corrupt/unreadable is `Err(())`.
pub fn load_settings(user_dir: &Path) -> Result<AskSettings, ()> {
    let Some(bytes) = read_opt(&user_dir.join(SETTINGS_FILE))? else {
        return Ok(AskSettings::default());
    };
    let s: AskSettings = serde_json::from_slice(&bytes).map_err(|_| ())?;
    if s.version != 1 {
        return Err(());
    }
    Ok(s)
}

pub fn save_settings(user_dir: &Path, settings: &AskSettings) -> Result<(), ()> {
    let text = serde_json::to_string(settings).map_err(|_| ())?;
    write_atomic_0600(&user_dir.join(SETTINGS_FILE), &text)
}

/// Loads `novie-ask-count.json`.
/// `allow_missing`: `true` only on first read before the file has ever been created (switch-on creates it).
/// After first use, a missing, corrupt, or unreadable counter file fails closed (`Err(())`).
pub fn load_counts(user_dir: &Path, allow_missing: bool) -> Result<AskCounts, ()> {
    let Some(bytes) = read_opt(&user_dir.join(COUNT_FILE))? else {
        return if allow_missing {
            Ok(AskCounts::default())
        } else {
            Err(())
        };
    };
    let c: AskCounts = serde_json::from_slice(&bytes).map_err(|_| ())?;
    if c.version != 1 {
        return Err(());
    }
    Ok(c)
}

pub fn save_counts(user_dir: &Path, counts: &AskCounts) -> Result<(), ()> {
    let text = serde_json::to_string(counts).map_err(|_| ())?;
    write_atomic_0600(&user_dir.join(COUNT_FILE), &text)
}

/// Ensures `novie-ask-count.json` exists on disk (called when switching a provider on).
pub fn ensure_counts_file(user_dir: &Path) -> Result<(), ()> {
    let path = user_dir.join(COUNT_FILE);
    if path.exists() {
        let _ = load_counts(user_dir, false)?;
        return Ok(());
    }
    save_counts(user_dir, &AskCounts::default())
}

/// Records one start time on disk BEFORE a question starts. Fails closed if the file is missing
/// (when `counts_expected` is true), corrupt, or unwritable.
pub fn record_start(user_dir: &Path, now_s: i64, allow_missing: bool) -> Result<AskCounts, ()> {
    let mut counts = load_counts(user_dir, allow_missing)?;
    counts.prune(now_s);
    counts.started_at.push(now_s);
    save_counts(user_dir, &counts)?;
    Ok(counts)
}

/// Generates a random 32-char lower-hex ask id.
pub fn new_ask_id() -> Result<String, ()> {
    let mut bytes = [0u8; 16];
    rand_core::OsRng
        .try_fill_bytes(&mut bytes)
        .map_err(|_| ())?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn asks_dir(user_dir: &Path) -> PathBuf {
    user_dir.join(ASKS_DIR)
}

fn ask_path(user_dir: &Path, id: &str) -> Result<PathBuf, ()> {
    if !is_ask_id(id) {
        return Err(());
    }
    Ok(asks_dir(user_dir).join(id))
}

/// Writes one sealed ask entry to `novie-asks/<id>` using `Binding::novie_ask`.
pub fn save_ask(
    user_dir: &Path,
    account: &str,
    keys: &SecretKeys,
    ask: &StoredAsk,
) -> Result<(), ()> {
    let path = ask_path(user_dir, &ask.id)?;
    let dir = asks_dir(user_dir);
    std::fs::create_dir_all(&dir).map_err(|_| ())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    let binding = Binding::novie_ask(Owner::Account(account), &ask.id).map_err(|_| ())?;
    let plain = serde_json::to_string(ask).map_err(|_| ())?;
    let mut nonce = [0u8; secret_envelope::NONCE_BYTES];
    rand_core::OsRng
        .try_fill_bytes(&mut nonce)
        .map_err(|_| ())?;
    let sealed = keys.seal_bound(&plain, &binding, &nonce).map_err(|_| ())?;
    write_atomic_0600(&path, &sealed)
}

/// Opens one sealed ask entry from `novie-asks/<id>`. Fails closed if copied across accounts/ids or corrupt.
pub fn load_ask(
    user_dir: &Path,
    account: &str,
    keys: &SecretKeys,
    id: &str,
) -> Result<Option<StoredAsk>, ()> {
    let path = ask_path(user_dir, id)?;
    let Some(bytes) = read_opt(&path)? else {
        return Ok(None);
    };
    let sealed = String::from_utf8(bytes).map_err(|_| ())?;
    let binding = Binding::novie_ask(Owner::Account(account), id).map_err(|_| ())?;
    let (plain, _) = keys.open_bound(&sealed, Some(&binding)).map_err(|_| ())?;
    let ask: StoredAsk = serde_json::from_str(&plain).map_err(|_| ())?;
    if ask.id != id {
        return Err(());
    }
    Ok(Some(ask))
}

/// Deletes one ask entry file (leaves `novie-ask-count.json` untouched).
pub fn delete_ask(user_dir: &Path, id: &str) -> Result<bool, ()> {
    let path = ask_path(user_dir, id)?;
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(()),
    }
}

/// Deletes all ask entry files (leaves `novie-ask-count.json` untouched).
pub fn delete_all_asks(user_dir: &Path) -> Result<(), ()> {
    let dir = asks_dir(user_dir);
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(()),
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if let Some(s) = name.to_str().filter(|s| is_ask_id(s)) {
            let _ = std::fs::remove_file(dir.join(s));
        }
    }
    Ok(())
}

/// Lists all valid sealed ask entries, newest first (`(at DESC, id DESC)`).
pub fn list_asks(user_dir: &Path, account: &str, keys: &SecretKeys) -> Result<Vec<StoredAsk>, ()> {
    let dir = asks_dir(user_dir);
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(()),
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(id) = name.to_str().filter(|s| is_ask_id(s)) else {
            continue;
        };
        if let Ok(Some(ask)) = load_ask(user_dir, account, keys, id) {
            out.push(ask);
        }
    }
    out.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| b.id.cmp(&a.id)));
    Ok(out)
}

/// Removes entries older than 30 days or past the 500-entry cap (never removes `keep_id`).
pub fn prune_asks(user_dir: &Path, account: &str, keys: &SecretKeys, now_s: i64, keep_id: &str) {
    let Ok(all) = list_asks(user_dir, account, keys) else {
        return;
    };
    let cutoff = now_s.saturating_sub(MAX_ASK_AGE_S);
    let mut kept = 0usize;
    for ask in all {
        if ask.id == keep_id {
            kept += 1;
            continue;
        }
        if ask.at < cutoff || kept >= MAX_STORED_ASKS {
            let _ = delete_ask(user_dir, &ask.id);
        } else {
            kept += 1;
        }
    }
}

/// Marks any leftover `running` entries as `stopped` after a server restart.
pub fn recover_running(user_dir: &Path, account: &str, keys: &SecretKeys) {
    let Ok(all) = list_asks(user_dir, account, keys) else {
        return;
    };
    for mut ask in all {
        if ask.state == "running" {
            ask.state = "stopped".to_owned();
            ask.error = Some("ask_stopped".to_owned());
            ask.say = Some(super::types::AskEndError::Stopped.say().to_owned());
            let _ = save_ask(user_dir, account, keys, &ask);
        }
    }
}

/// Records an audit event for switch/pause changes. Never contains question or answer text.
pub fn audit_event(
    writer: &server_store::Writer,
    actor: &str,
    action: &str,
    detail: &Value,
) -> Result<(), ()> {
    let now_ms = identity::now_ms();
    let detail_s = detail.to_string();
    let actor = actor.to_owned();
    let action = action.to_owned();
    writer
        .write(move |tx| {
            tx.execute(
                "INSERT INTO audit_events(actor_user_id,target_user_id,action,detail,created_at) VALUES(?1,?1,?2,?3,?4)",
                server_store::rusqlite::params![actor, action, detail_s, now_ms],
            )?;
            Ok(())
        })
        .map_err(|_| ())
}
