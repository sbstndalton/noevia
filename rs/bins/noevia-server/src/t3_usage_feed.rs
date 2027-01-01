//! Sanitized QuotaHub -> `usage-snapshot.jsonl` atomic feed (H53).
//!
//! Feeds `noevia-t3-bridge` Settings `/t3/usage` under `network_mode: none` without exposing any
//! hub tokens, passwords, dollar costs, or private paths. Off by default unless
//! `NOEVIA_T3_USAGE_SNAPSHOT_PATH` is explicitly set to a validated absolute `.jsonl` path.
//!
//! Reuses `quota_hub_routes::Hub::fetch_sanitized` (which keeps the existing 30s cache/throttle
//! and strips every non-contract field), skips unknown/`null` `used_pct` values (unknown is never
//! zero), and atomically replaces the target file only via a sibling temp file with symlink
//! refusal and strict `0600` / `0640` permissions.

use crate::App;
use serde::Serialize;
use serde_json::Value;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::task::AbortHandle;

pub const SNAPSHOT_PATH_ENV: &str = "NOEVIA_T3_USAGE_SNAPSHOT_PATH";
pub const SNAPSHOT_MODE_ENV: &str = "NOEVIA_T3_USAGE_SNAPSHOT_MODE";
pub const SNAPSHOT_INTERVAL_SEC_ENV: &str = "NOEVIA_T3_USAGE_SNAPSHOT_INTERVAL_SEC";

pub const DEFAULT_SNAPSHOT_MODE: u32 = 0o600;
pub const GROUP_READ_SNAPSHOT_MODE: u32 = 0o640;
pub const DEFAULT_INTERVAL_SEC: u64 = 60;
pub const MIN_INTERVAL_SEC: u64 = 30;
pub const MAX_INTERVAL_SEC: u64 = 3600;

pub const MAX_SNAPSHOT_PATH_BYTES: usize = 256;
pub const MAX_IDENT_BYTES: usize = 64;
pub const MAX_SNAPSHOT_LINES: usize = 128;
pub const MAX_SNAPSHOT_BYTES: usize = 64 * 1024;
const MAX_WINDOW_MINUTES: u64 = 525_600;
const MAX_TIMESTAMP_BYTES: usize = 64;

const FORBIDDEN_PATH_NEEDLES: &[&str] = &[
    "diary",
    "diaryro",
    "noevia-diary",
    "notes to check",
    "novie",
    "opencloud",
    ".ssh",
    ".aws",
    ".gnupg",
    "secrets",
    "credentials",
    "auth_sessions",
];

const FORBIDDEN_IDENT_NEEDLES: &[&str] = &[
    "diary",
    "diaryro",
    "noevia-diary",
    "notes to check",
    "novie",
    "opencloud",
    ".ssh",
    ".aws",
    ".gnupg",
    "secret",
    "credential",
    "auth_session",
    "password",
    "token",
    "api_key",
    "apikey",
    "billing",
    "cost",
    "price",
    "usd",
];

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Validated, fail-closed configuration for the `usage-snapshot.jsonl` feed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub path: PathBuf,
    pub mode: u32,
    pub interval_sec: u64,
}

/// Abort-on-drop handle for the background refresh task stored on [`App`].
#[derive(Debug)]
pub struct FeedHandle(AbortHandle);

impl Drop for FeedHandle {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[derive(Serialize)]
struct UsageReadingLine<'a> {
    kind: &'static str,
    status: &'static str,
    scope: Option<&'static str>,
    provider: &'a str,
    window: &'a str,
    used_pct: f64,
    observed_at: &'a str,
    resets_at: Option<&'a str>,
    window_minutes: Option<u64>,
    source: &'static str,
}

impl Settings {
    /// Parse feed settings from environment lookup.
    ///
    /// Unset or empty `NOEVIA_T3_USAGE_SNAPSHOT_PATH` returns `Ok(None)` (feature OFF).
    /// Any invalid path, mode, or interval fails closed with `Err`.
    pub fn from_env(get: impl Fn(&str) -> Option<String>) -> Result<Option<Self>, String> {
        let Some(raw_path) = get(SNAPSHOT_PATH_ENV).filter(|v| !v.is_empty()) else {
            return Ok(None);
        };
        let path = validate_snapshot_path(&raw_path)?;
        let mode = parse_snapshot_mode(get(SNAPSHOT_MODE_ENV).as_deref())?;
        let interval_sec = parse_interval_sec(get(SNAPSHOT_INTERVAL_SEC_ENV).as_deref())?;
        Ok(Some(Self {
            path,
            mode,
            interval_sec,
        }))
    }
}

/// Parse `NOEVIA_T3_USAGE_SNAPSHOT_MODE`, allowing only `"0600"` (default) or `"0640"`.
pub fn parse_snapshot_mode(raw: Option<&str>) -> Result<u32, String> {
    match raw {
        None | Some("") | Some("0600") => Ok(DEFAULT_SNAPSHOT_MODE),
        Some("0640") => Ok(GROUP_READ_SNAPSHOT_MODE),
        Some(_) => Err(format!(
            "{SNAPSHOT_MODE_ENV}: must be \"0600\" or \"0640\""
        )),
    }
}

/// Parse `NOEVIA_T3_USAGE_SNAPSHOT_INTERVAL_SEC`, bounded to `30..=3600` (default `60`).
pub fn parse_interval_sec(raw: Option<&str>) -> Result<u64, String> {
    let Some(s) = raw.filter(|v| !v.is_empty()) else {
        return Ok(DEFAULT_INTERVAL_SEC);
    };
    if !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!(
            "{SNAPSHOT_INTERVAL_SEC_ENV}: must be an integer in {MIN_INTERVAL_SEC}..={MAX_INTERVAL_SEC}"
        ));
    }
    let secs = s.parse::<u64>().map_err(|_| {
        format!(
            "{SNAPSHOT_INTERVAL_SEC_ENV}: must be an integer in {MIN_INTERVAL_SEC}..={MAX_INTERVAL_SEC}"
        )
    })?;
    if !(MIN_INTERVAL_SEC..=MAX_INTERVAL_SEC).contains(&secs) {
        return Err(format!(
            "{SNAPSHOT_INTERVAL_SEC_ENV}: must be in {MIN_INTERVAL_SEC}..={MAX_INTERVAL_SEC}"
        ));
    }
    Ok(secs)
}

/// Strictly validate the target snapshot path before any filesystem operation.
pub fn validate_snapshot_path(raw: &str) -> Result<PathBuf, String> {
    if raw.is_empty() || raw.len() > MAX_SNAPSHOT_PATH_BYTES {
        return Err(format!(
            "{SNAPSHOT_PATH_ENV}: must be 1..={MAX_SNAPSHOT_PATH_BYTES} bytes"
        ));
    }
    if !raw.starts_with('/') {
        return Err(format!("{SNAPSHOT_PATH_ENV}: must be an absolute path"));
    }
    if !raw.ends_with(".jsonl") {
        return Err(format!("{SNAPSHOT_PATH_ENV}: must end with .jsonl"));
    }
    if raw.contains("..") {
        return Err(format!("{SNAPSHOT_PATH_ENV}: must not contain '..'"));
    }
    if raw.contains('%') {
        return Err(format!("{SNAPSHOT_PATH_ENV}: must not contain '%'"));
    }
    if raw.contains('\\') {
        return Err(format!("{SNAPSHOT_PATH_ENV}: must not contain '\\'"));
    }
    if raw
        .chars()
        .any(|c| c == '\0' || c.is_control() || c.is_whitespace())
    {
        return Err(format!(
            "{SNAPSHOT_PATH_ENV}: must not contain control characters, nul, or whitespace"
        ));
    }
    let lower = raw.to_ascii_lowercase();
    if FORBIDDEN_PATH_NEEDLES.iter().any(|needle| lower.contains(needle)) {
        return Err(format!(
            "{SNAPSHOT_PATH_ENV}: forbidden private or secret path segment"
        ));
    }
    let path = PathBuf::from(raw);
    let has_parent = path
        .parent()
        .is_some_and(|p| !p.as_os_str().is_empty());
    let has_name = path
        .file_name()
        .is_some_and(|n| !n.as_os_str().is_empty() && n != ".jsonl");
    if !has_parent || !has_name {
        return Err(format!(
            "{SNAPSHOT_PATH_ENV}: must name a .jsonl file inside a directory"
        ));
    }
    Ok(path)
}

fn sanitize_ident(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.len() > MAX_IDENT_BYTES {
        return None;
    }
    let lower = raw.to_ascii_lowercase();
    let chars_ok = lower
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-' || b == b'.');
    if !chars_ok {
        return None;
    }
    if FORBIDDEN_IDENT_NEEDLES
        .iter()
        .any(|needle| lower.contains(needle))
    {
        return None;
    }
    Some(lower)
}

fn is_global_scope(meter: &Value) -> bool {
    match meter.get("scope") {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "" | "all" | "overall" | "global" | "default" | "account"
        ),
        Some(_) => false,
    }
}

fn window_from_minutes(mins: u64) -> String {
    if mins.is_multiple_of(1_440) {
        format!("{}d", mins / 1_440)
    } else if mins.is_multiple_of(60) {
        format!("{}h", mins / 60)
    } else {
        format!("{mins}m")
    }
}

fn resolve_window(meter: &Value) -> Option<(String, Option<u64>)> {
    if let Some(mins) = meter.get("window_minutes").and_then(Value::as_u64) {
        if (1..=MAX_WINDOW_MINUTES).contains(&mins) {
            let label = window_from_minutes(mins);
            return sanitize_ident(&label).map(|w| (w, Some(mins)));
        }
    }
    if let Some(raw_window) = meter.get("window").and_then(Value::as_str) {
        return sanitize_ident(raw_window).map(|w| (w, None));
    }
    None
}

fn normalize_used_pct(raw: Option<&Value>) -> Option<f64> {
    let pct = raw.and_then(Value::as_f64)?;
    if !pct.is_finite() || !(0.0..=100.0).contains(&pct) {
        return None;
    }
    let rounded = (pct * 1_000_000.0).round() / 1_000_000.0;
    if rounded == 0.0 {
        Some(0.0)
    } else {
        Some(rounded)
    }
}

fn sanitize_rfc3339(raw: Option<&Value>) -> Option<&str> {
    let s = raw.and_then(Value::as_str)?;
    if s.is_empty() || s.len() > MAX_TIMESTAMP_BYTES || !s.is_ascii() {
        return None;
    }
    if s.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return None;
    }
    autorouter::usage_router::parse_rfc3339_epoch_s(s).map(|_| s)
}

/// Emit deterministic, sanitized JSONL lines matching both
/// `autorouter::usage_router::parse_usage_jsonl_scope_null` and T3 `parseUsageMacJsonl`.
///
/// Returns `None` when `available != true` or when no valid finite readings exist, so callers
/// never overwrite a good snapshot with fabricated zeros or empty data.
pub fn render_usage_jsonl_from_quota_hub(snapshot: &Value, observed_at: &str) -> Option<String> {
    if observed_at.is_empty()
        || observed_at.len() > MAX_TIMESTAMP_BYTES
        || !observed_at.is_ascii()
        || autorouter::usage_router::parse_rfc3339_epoch_s(observed_at).is_none()
    {
        return None;
    }
    if snapshot.get("available") != Some(&Value::Bool(true)) {
        return None;
    }
    let providers = snapshot.get("providers")?.as_array()?;

    let mut out = String::new();
    let mut lines: usize = 0;

    'outer: for provider in providers {
        let Some(raw_provider) = provider.get("provider").and_then(Value::as_str) else {
            continue;
        };
        let Some(provider_name) = sanitize_ident(raw_provider) else {
            continue;
        };
        let Some(meters) = provider.get("meters").and_then(Value::as_array) else {
            continue;
        };
        for meter in meters {
            if lines >= MAX_SNAPSHOT_LINES {
                break 'outer;
            }
            if !is_global_scope(meter) {
                continue;
            }
            let Some(used_pct) = normalize_used_pct(meter.get("used_pct")) else {
                continue;
            };
            let Some((window_name, window_minutes)) = resolve_window(meter) else {
                continue;
            };
            let resets_at = sanitize_rfc3339(meter.get("resets_at"));
            let entry = UsageReadingLine {
                kind: "reading",
                status: "ok",
                scope: None,
                provider: &provider_name,
                window: &window_name,
                used_pct,
                observed_at,
                resets_at,
                window_minutes,
                source: "quota-hub",
            };
            let Ok(encoded) = serde_json::to_string(&entry) else {
                continue;
            };
            let next_len = out.len().saturating_add(encoded.len()).saturating_add(1);
            if next_len > MAX_SNAPSHOT_BYTES {
                break 'outer;
            }
            out.push_str(&encoded);
            out.push('\n');
            lines = lines.saturating_add(1);
        }
    }

    (lines > 0).then_some(out)
}

fn verify_parent_and_target(path: &Path) -> Result<PathBuf, String> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| "snapshot path has no parent directory".to_owned())?;
    let parent_meta = fs::symlink_metadata(parent)
        .map_err(|_| "snapshot parent directory is unavailable".to_owned())?;
    if parent_meta.file_type().is_symlink() || !parent_meta.file_type().is_dir() {
        return Err("snapshot parent directory must be a real directory, not a symlink".to_owned());
    }
    match fs::symlink_metadata(path) {
        Ok(target_meta) => {
            if target_meta.file_type().is_symlink() {
                return Err("snapshot target must not be a symlink".to_owned());
            }
            if !target_meta.file_type().is_file() {
                return Err("snapshot target must be a regular file".to_owned());
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(_) => return Err("snapshot target metadata check failed".to_owned()),
    }
    Ok(parent.to_path_buf())
}

/// Atomically write `content` to `path` via a unique sibling temp file, refusing symlinks on
/// both parent directory and target path, and refusing non-regular existing targets.
pub fn write_snapshot_atomic(path: &Path, content: &str, mode: u32) -> Result<(), String> {
    if mode != DEFAULT_SNAPSHOT_MODE && mode != GROUP_READ_SNAPSHOT_MODE {
        return Err("snapshot mode must be 0600 or 0640".to_owned());
    }
    if content.len() > MAX_SNAPSHOT_BYTES {
        return Err("snapshot exceeds maximum size".to_owned());
    }
    let parent = verify_parent_and_target(path)?;
    let base_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "snapshot file name must be valid UTF-8".to_owned())?;

    let mut tmp_path: Option<PathBuf> = None;
    let mut created_file = None;
    let pid = std::process::id();
    for _ in 0..8 {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".{base_name}.{pid}.{seq}.tmp"));
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(mode);
        }
        match opts.open(&candidate) {
            Ok(file) => {
                tmp_path = Some(candidate);
                created_file = Some(file);
                break;
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err("failed to create snapshot temp file".to_owned()),
        }
    }

    let (Some(tmp_path), Some(mut file)) = (tmp_path, created_file) else {
        return Err("failed to allocate unique snapshot temp file".to_owned());
    };

    let write_res: Result<(), String> = (|| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(mode))
                .map_err(|_| "failed to set snapshot temp file permissions".to_owned())?;
        }
        file.write_all(content.as_bytes())
            .map_err(|_| "failed to write snapshot temp file".to_owned())?;
        file.sync_all()
            .map_err(|_| "failed to sync snapshot temp file".to_owned())?;
        drop(file);
        verify_parent_and_target(path)?;
        fs::rename(&tmp_path, path)
            .map_err(|_| "failed to atomically replace snapshot file".to_owned())?;
        Ok(())
    })();

    if write_res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    write_res
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    let month = u32::try_from(m).unwrap_or(1);
    let day = u32::try_from(d).unwrap_or(1);
    (y, month, day)
}

fn format_rfc3339_utc(unix_s: u64) -> String {
    let days = i64::try_from(unix_s / 86_400).unwrap_or(0);
    let secs_of_day = unix_s % 86_400;
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

fn now_rfc3339_utc() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    format_rfc3339_utc(secs)
}

async fn refresh_once(hub: &crate::quota_hub_routes::Hub, settings: &Settings) {
    let snapshot = hub.fetch_sanitized().await;
    let observed_at = now_rfc3339_utc();
    let Some(jsonl) = render_usage_jsonl_from_quota_hub(&snapshot, &observed_at) else {
        return;
    };
    let path = settings.path.clone();
    let mode = settings.mode;
    let result = tokio::task::spawn_blocking(move || write_snapshot_atomic(&path, &jsonl, mode)).await;
    match result {
        Ok(Ok(())) => {}
        Ok(Err(reason)) => eprintln!("t3 usage feed: write skipped ({reason})"),
        Err(_) => eprintln!("t3 usage feed: write task failed"),
    }
}

/// Start the background refresh loop when both `config.t3_usage_feed` and `config.quota_hub` are set.
///
/// Uses `crate::egress::spawn_for_app` so the task stays inside the egress chokepoint and stores
/// an abort-on-drop handle on [`App`]. Clean no-op when disabled.
pub fn start(app: &Arc<App>) -> bool {
    let (Some(settings), Some(hub)) = (
        app.config.t3_usage_feed.clone(),
        app.config.quota_hub.clone(),
    ) else {
        return false;
    };
    let interval = Duration::from_secs(settings.interval_sec);
    let task = crate::egress::spawn_for_app(app, async move {
        let mut ticker = tokio::time::interval(interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            ticker.tick().await;
            refresh_once(&hub, &settings).await;
        }
    });
    let handle = FeedHandle(task.abort_handle());
    if let Ok(mut slot) = app.t3_usage_feed_task.lock() {
        *slot = Some(handle);
    }
    true
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashMap;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    fn env_from<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        let map: HashMap<&str, &str> = pairs.iter().copied().collect();
        move |key| map.get(key).map(|v| (*v).to_owned())
    }

    #[test]
    fn config_is_off_by_default_and_parses_valid_settings() {
        assert_eq!(Settings::from_env(env_from(&[])).unwrap(), None);
        assert_eq!(
            Settings::from_env(env_from(&[(SNAPSHOT_PATH_ENV, "")])).unwrap(),
            None
        );

        let default_cfg = Settings::from_env(env_from(&[(
            SNAPSHOT_PATH_ENV,
            "/run/noevia/usage-snapshot.jsonl",
        )]))
        .unwrap()
        .unwrap();
        assert_eq!(
            default_cfg.path,
            PathBuf::from("/run/noevia/usage-snapshot.jsonl")
        );
        assert_eq!(default_cfg.mode, 0o600);
        assert_eq!(default_cfg.interval_sec, 60);

        let custom_cfg = Settings::from_env(env_from(&[
            (SNAPSHOT_PATH_ENV, "/run/noevia/usage-snapshot.jsonl"),
            (SNAPSHOT_MODE_ENV, "0640"),
            (SNAPSHOT_INTERVAL_SEC_ENV, "120"),
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(custom_cfg.mode, 0o640);
        assert_eq!(custom_cfg.interval_sec, 120);
    }

    #[test]
    fn config_rejects_invalid_paths_modes_and_intervals() {
        for bad_path in [
            "usage-snapshot.jsonl",
            "/run/noevia/usage-snapshot.json",
            "/run/noevia/../usage-snapshot.jsonl",
            "/run/noevia/%2e%2e/usage-snapshot.jsonl",
            "/run/noevia/bad\\usage-snapshot.jsonl",
            "/run/noevia/usage snapshot.jsonl",
            "/run/noevia/usage\nsnapshot.jsonl",
            "/var/lib/noevia-diary/usage-snapshot.jsonl",
            "/var/lib/diaryro/usage-snapshot.jsonl",
            "/mnt/docker/appdata/cowork/state/diary/usage-snapshot.jsonl",
            "/tmp/Notes to check/usage-snapshot.jsonl",
            "/tmp/novie/usage-snapshot.jsonl",
            "/tmp/OpenCloud-Drive/usage-snapshot.jsonl",
            "/tmp/.ssh/usage-snapshot.jsonl",
            "/tmp/.aws/usage-snapshot.jsonl",
            "/tmp/.gnupg/usage-snapshot.jsonl",
            "/run/secrets/usage-snapshot.jsonl",
            "/run/credentials/usage-snapshot.jsonl",
            "/run/auth_sessions/usage-snapshot.jsonl",
            "/.jsonl",
        ] {
            assert!(
                validate_snapshot_path(bad_path).is_err(),
                "expected rejection for {bad_path:?}"
            );
        }
        let too_long = format!("/{}/usage-snapshot.jsonl", "a".repeat(260));
        assert!(validate_snapshot_path(&too_long).is_err());

        for bad_mode in ["0777", "0644", "600", "640", "0600 ", "rw"] {
            assert!(
                Settings::from_env(env_from(&[
                    (SNAPSHOT_PATH_ENV, "/run/noevia/usage-snapshot.jsonl"),
                    (SNAPSHOT_MODE_ENV, bad_mode),
                ]))
                .is_err(),
                "expected mode rejection for {bad_mode:?}"
            );
        }

        for bad_interval in ["0", "29", "3601", "-5", "60s", "+60", "abc"] {
            assert!(
                Settings::from_env(env_from(&[
                    (SNAPSHOT_PATH_ENV, "/run/noevia/usage-snapshot.jsonl"),
                    (SNAPSHOT_INTERVAL_SEC_ENV, bad_interval),
                ]))
                .is_err(),
                "expected interval rejection for {bad_interval:?}"
            );
        }
    }

    #[test]
    fn render_emits_valid_autorouter_jsonl_and_skips_unknown_or_bad_entries() {
        let observed = "2027-01-01T12:00:00Z";
        let hub_view = json!({
            "available": true,
            "at": "2027-01-01T11:59:55Z",
            "mode": "enforce",
            "providers": [
                {
                    "provider": "Provider_A",
                    "state": "OK",
                    "token": "should-never-appear",
                    "meters": [
                        {
                            "window_minutes": 300,
                            "scope": null,
                            "used_pct": 25.5,
                            "resets_at": "2027-01-01T17:00:00Z"
                        },
                        {
                            "window_minutes": 10080,
                            "scope": "overall",
                            "used_pct": null,
                            "resets_at": "2027-01-08T00:00:00Z"
                        },
                        {
                            "window_minutes": 10080,
                            "scope": null,
                            "used_pct": -1.0,
                            "resets_at": "2027-01-08T00:00:00Z"
                        },
                        {
                            "window_minutes": 10080,
                            "scope": null,
                            "used_pct": 101.0,
                            "resets_at": "2027-01-08T00:00:00Z"
                        },
                        {
                            "window_minutes": 10080,
                            "scope": "scope:deadbeef",
                            "used_pct": 99.0,
                            "resets_at": "2027-01-08T00:00:00Z"
                        },
                        {
                            "window_minutes": 1440,
                            "scope": null,
                            "used_pct": 0.0,
                            "resets_at": "not-a-timestamp"
                        }
                    ]
                },
                {
                    "provider": "bad provider/name",
                    "meters": [{"window_minutes": 300, "used_pct": 10.0}]
                },
                {
                    "provider": "diary-secret",
                    "meters": [{"window_minutes": 300, "used_pct": 10.0}]
                }
            ]
        });

        let jsonl = render_usage_jsonl_from_quota_hub(&hub_view, observed).unwrap();
        assert!(!jsonl.contains("should-never-appear"));
        assert!(!jsonl.contains("diary"));
        assert!(!jsonl.contains("deadbeef"));
        assert!(!jsonl.contains("not-a-timestamp"));

        let lines: Vec<&str> = jsonl.lines().collect();
        assert_eq!(lines.len(), 2, "{jsonl}");
        assert_eq!(
            lines[0],
            r#"{"kind":"reading","status":"ok","scope":null,"provider":"provider_a","window":"5h","used_pct":25.5,"observed_at":"2027-01-01T12:00:00Z","resets_at":"2027-01-01T17:00:00Z","window_minutes":300,"source":"quota-hub"}"#
        );
        assert_eq!(
            lines[1],
            r#"{"kind":"reading","status":"ok","scope":null,"provider":"provider_a","window":"1d","used_pct":0.0,"observed_at":"2027-01-01T12:00:00Z","resets_at":null,"window_minutes":1440,"source":"quota-hub"}"#
        );

        let parsed = autorouter::usage_router::parse_usage_jsonl_scope_null(&jsonl);
        assert_eq!(parsed.len(), 2);
        assert!(parsed.iter().any(|u| u.provider == "provider_a" && u.window_name == "5h" && u.used_pct == 25.5));
        assert!(parsed.iter().any(|u| u.provider == "provider_a" && u.window_name == "1d" && u.used_pct == 0.0));
    }

    #[test]
    fn render_returns_none_when_unavailable_or_all_used_pct_null() {
        let observed = "2027-01-01T12:00:00Z";
        assert!(render_usage_jsonl_from_quota_hub(
            &json!({"available": false, "providers": [{"provider": "p", "meters": [{"window_minutes": 300, "used_pct": 12.0}]}]}),
            observed
        )
        .is_none());
        assert!(render_usage_jsonl_from_quota_hub(
            &json!({"available": true, "providers": [{"provider": "p", "meters": [{"window_minutes": 300, "used_pct": null}]}]}),
            observed
        )
        .is_none());
    }

    #[test]
    fn render_caps_at_128_lines_and_64_kib() {
        let observed = "2027-01-01T12:00:00Z";
        let meters: Vec<Value> = (1..=200)
            .map(|i| json!({"window_minutes": i, "used_pct": 10.0}))
            .collect();
        let view = json!({"available": true, "providers": [{"provider": "prov_cap", "meters": meters}]});
        let jsonl = render_usage_jsonl_from_quota_hub(&view, observed).unwrap();
        assert_eq!(jsonl.lines().count(), MAX_SNAPSHOT_LINES);
        assert!(jsonl.len() <= MAX_SNAPSHOT_BYTES);
    }

    #[test]
    fn format_rfc3339_utc_matches_known_dates() {
        assert_eq!(format_rfc3339_utc(0), "1970-01-01T00:00:00Z");
        let parsed = autorouter::usage_router::parse_rfc3339_epoch_s("2027-01-01T12:34:56Z").unwrap();
        assert_eq!(
            format_rfc3339_utc(u64::try_from(parsed).unwrap()),
            "2027-01-01T12:34:56Z"
        );
    }

    #[cfg(unix)]
    #[test]
    fn write_snapshot_atomic_writes_mode_0600_overwrites_and_refuses_symlinks_and_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("usage-snapshot.jsonl");

        let first = "{\"kind\":\"reading\"}\n";
        write_snapshot_atomic(&target, first, 0o600).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), first);
        let mode = fs::symlink_metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        let second = "{\"kind\":\"reading\",\"v\":2}\n";
        write_snapshot_atomic(&target, second, 0o640).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), second);
        let mode2 = fs::symlink_metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode2, 0o640);

        // No stray temp files left behind.
        let entries: Vec<_> = fs::read_dir(tmp.path())
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert_eq!(entries.len(), 1);

        // Refuse symlink target.
        let real_other = tmp.path().join("real.jsonl");
        fs::write(&real_other, "keep").unwrap();
        let sym_target = tmp.path().join("sym.jsonl");
        std::os::unix::fs::symlink(&real_other, &sym_target).unwrap();
        assert!(write_snapshot_atomic(&sym_target, "overwrite", 0o600).is_err());
        assert_eq!(fs::read_to_string(&real_other).unwrap(), "keep");

        // Refuse symlink parent directory.
        let real_dir = tmp.path().join("real-dir");
        fs::create_dir(&real_dir).unwrap();
        let sym_dir = tmp.path().join("sym-dir");
        std::os::unix::fs::symlink(&real_dir, &sym_dir).unwrap();
        assert!(write_snapshot_atomic(&sym_dir.join("out.jsonl"), "x", 0o600).is_err());
        assert!(!real_dir.join("out.jsonl").exists());

        // Refuse directory target.
        let dir_target = tmp.path().join("dir.jsonl");
        fs::create_dir(&dir_target).unwrap();
        assert!(write_snapshot_atomic(&dir_target, "x", 0o600).is_err());
    }
}
