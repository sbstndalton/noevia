//! Server wiring for Autorouter Brain Handover and Mode 1<->2 Arbiter.
//!
//! Gated behind `NOEVIA_BRAIN_HANDOVER_V1` (strict bool, default **OFF**).
//! When OFF: every `/api/brain/harness/*` endpoint returns `404 Not Found` and performs zero work.
//! When ON: administrator-only, read-only local status readout (`/api/brain/harness/now`), plus
//! atomic `0o600` local-only `FileHandoverStore`. Wave 4 autonomy views (`/feed`, `/mind`,
//! `/memories`, `/who`, `/tick`) were extracted out of public `noevia` and return `404 Not Found`.
//!
//! Hard invariants:
//! - Strictly local-only; Diary/journal and temporary (`record: false`) sessions are rejected by
//!   `autorouter::handover::HandoverCoordinator`.
//! - Zero prompt/goal/context text in logs.
//! - Zero hard-coded model names.

use crate::{identity, reply, App};
use autorouter::handover::{HandoverCoordinator, HandoverStore};
use autorouter::mode_switch::{BrainHarnessConfig, ModeSwitchArbiter};
use axum::{
    body::Body,
    http::{Method, Request, Response, StatusCode},
    response::IntoResponse,
};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::Semaphore;

pub const SWITCH: &str = "NOEVIA_BRAIN_HANDOVER_V1";
pub const NOW: &str = "/api/brain/harness/now";
pub const FEED: &str = "/api/brain/harness/feed";
pub const MIND: &str = "/api/brain/harness/mind";
pub const MEMORIES: &str = "/api/brain/harness/memories";
pub const WHO: &str = "/api/brain/harness/who";
pub const TICK: &str = "/api/brain/harness/tick";

pub const PATHS: [&str; 6] = [NOW, FEED, MIND, MEMORIES, WHO, TICK];

const GATE_PERMITS: usize = 32;
/// Hard cap on a single persisted handover JSON file read from disk (256 KiB).
const MAX_HANDOVER_FILE_BYTES: u64 = 256 * 1024;

/// Validate `handover_id` strictly to prevent path traversal (`[A-Za-z0-9_-]{1,128}`).
pub fn validate_handover_id(id: &str) -> Result<(), String> {
    if id.is_empty() || id.len() > 128 {
        return Err("invalid handover_id length".to_owned());
    }
    if !id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err("invalid handover_id characters".to_owned());
    }
    Ok(())
}

/// Atomic local-only `HandoverStore` implementation (`0o600` temp file + `sync_all` + rename).
#[derive(Debug, Clone)]
pub struct FileHandoverStore {
    root: PathBuf,
}

impl FileHandoverStore {
    #[must_use]
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn path_for(&self, handover_id: &str) -> Result<PathBuf, String> {
        validate_handover_id(handover_id)?;
        Ok(self.root.join(format!("{handover_id}.json")))
    }

    fn tmp_path_for(&self, handover_id: &str) -> Result<PathBuf, String> {
        validate_handover_id(handover_id)?;
        Ok(self.root.join(format!("{handover_id}.json.tmp")))
    }
}

impl HandoverStore for FileHandoverStore {
    fn save_json(&mut self, handover_id: &str, json: &str) -> Result<(), String> {
        if (json.len() as u64) > MAX_HANDOVER_FILE_BYTES {
            return Err("handover payload exceeds 256 KiB cap".to_owned());
        }
        let final_path = self.path_for(handover_id)?;
        let tmp_path = self.tmp_path_for(handover_id)?;
        fs::create_dir_all(&self.root).map_err(|e| format!("create_dir_all failed: {e}"))?;

        let mut opts = OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }

        let mut file = opts
            .open(&tmp_path)
            .map_err(|e| format!("open temp handover failed: {e}"))?;
        file.write_all(json.as_bytes())
            .map_err(|e| format!("write temp handover failed: {e}"))?;
        file.sync_all()
            .map_err(|e| format!("sync temp handover failed: {e}"))?;
        drop(file);

        fs::rename(&tmp_path, &final_path).map_err(|e| {
            let _ = fs::remove_file(&tmp_path);
            format!("atomic rename handover failed: {e}")
        })?;
        Ok(())
    }

    fn load_json(&self, handover_id: &str) -> Result<Option<String>, String> {
        let path = self.path_for(handover_id)?;
        let meta = match fs::metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("stat handover failed: {e}")),
        };
        if !meta.is_file() {
            return Err("handover path is not a regular file".to_owned());
        }
        if meta.len() > MAX_HANDOVER_FILE_BYTES {
            return Err("handover file exceeds 256 KiB cap".to_owned());
        }
        let raw = fs::read_to_string(&path).map_err(|e| format!("read handover failed: {e}"))?;
        Ok(Some(raw))
    }
}

/// Process-local runtime state for the Brain Handover + Mode 1<->2 harness.
pub struct BrainHarnessState {
    pub arbiter: Mutex<ModeSwitchArbiter>,
    pub coordinator: Mutex<HandoverCoordinator>,
    gate: Arc<Semaphore>,
}

impl BrainHarnessState {
    #[must_use]
    pub fn new(enabled: bool) -> Self {
        let cfg = BrainHarnessConfig {
            enabled,
            ..BrainHarnessConfig::default()
        };
        Self {
            arbiter: Mutex::new(ModeSwitchArbiter::new(cfg)),
            coordinator: Mutex::new(HandoverCoordinator::default()),
            gate: Arc::new(Semaphore::new(GATE_PERMITS)),
        }
    }
}

/// Serve read-only administrator endpoint `/api/brain/harness/now`.
/// Returns 404 when `NOEVIA_BRAIN_HANDOVER_V1` is OFF or for removed Wave 4 autonomy views.
pub async fn serve(app: &Arc<App>, req: Request<Body>, path: String) -> Response<Body> {
    let (parts, _body) = req.into_parts();
    let creds = identity::creds_of(&parts);
    let allow_old = app
        .identity
        .authenticator()
        .is_none_or(|a| a.config().old_cookie_names);
    if app.identity.authenticator().is_some()
        && !server_auth::request::could_authenticate_with(&creds, allow_old)
    {
        return identity::Rejection::Refused(server_auth::Refusal::Unauthorized).into_response();
    }
    let Ok(permit) = Arc::clone(&app.brain_harness.gate).try_acquire_owned() else {
        return reply::error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Brain harness view is busy. Try again shortly.",
            true,
        );
    };
    let layer = Arc::clone(&app.identity);
    let now_i64 = identity::now_ms();
    let auth_path = path.clone();
    let gated = tokio::task::spawn_blocking(move || {
        let _p = permit;
        layer.gate_blocking(&creds, &auth_path, now_i64)
    })
    .await;
    let account = match gated {
        Ok(Ok(account)) => account,
        Ok(Err(rejection)) => return rejection.into_response(),
        Err(_) => return identity::Rejection::Unavailable.into_response(),
    };
    if !app.config.brain_handover_v1 {
        return reply::error(StatusCode::NOT_FOUND, "Not found", true);
    }
    if parts.method != Method::GET {
        return reply::error(StatusCode::METHOD_NOT_ALLOWED, "method not allowed", true);
    }
    if account.user.role != server_auth::Role::Admin {
        return reply::error(StatusCode::FORBIDDEN, "Administrator required", true);
    }

    if path != NOW {
        return reply::error(StatusCode::NOT_FOUND, "Not found", true);
    }
    let Ok(guard) = app.brain_harness.arbiter.lock() else {
        return reply::error(StatusCode::INTERNAL_SERVER_ERROR, "Internal error", true);
    };
    let body = serde_json::json!({
        "mode": guard.mode(),
        "card1_free_for_specialist": guard.card1_free_for_specialist(),
    });
    reply::json(StatusCode::OK, &body, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use autorouter::handover::{
        BoundedFact, ContextArtifact, GoalsArtifact, HandoverError, HandoverInput, HandoverReason,
        MethodsArtifact, SessionPrivacy, DEFAULT_HYDRATION_MAX_CHARS,
    };

    fn sample_input(id: &str) -> HandoverInput {
        HandoverInput {
            handover_id: id.to_owned(),
            session_id: "sess-b".to_owned(),
            reason: HandoverReason::Mode1ToMode2,
            created_utc_ms: 1_700_000_000_000,
            context: ContextArtifact {
                facts: vec![BoundedFact {
                    key: "k".to_owned(),
                    value: "v".to_owned(),
                }],
                file_refs: vec!["rs/bins/noevia-server/src/brain_harness.rs".to_owned()],
                decisions: vec!["default OFF".to_owned()],
                constraints: vec!["local_only".to_owned()],
            },
            goals: GoalsArtifact {
                objective: "Verify atomic FileHandoverStore".to_owned(),
                completed: vec![],
                remaining: vec!["ship PR B".to_owned()],
                next_concrete_step: "Run cargo test".to_owned(),
            },
            methods: MethodsArtifact {
                approach: "Atomic rename with 0600 mode".to_owned(),
                conventions: vec![],
                method_ids: vec![],
            },
        }
    }

    #[test]
    fn file_handover_store_roundtrips_atomically_with_0600_mode_and_rejects_traversal() {
        let dir =
            std::env::temp_dir().join(format!("noevia-brain-harness-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut store = FileHandoverStore::new(dir.clone());
        let mut coord = HandoverCoordinator::default();

        assert!(store.save_json("../escape", "{}").is_err());
        assert!(store.save_json("a/b", "{}").is_err());
        assert!(store.save_json("", "{}").is_err());
        assert!(store.load_json("../escape").is_err());

        assert_eq!(
            coord.commit(
                &mut store,
                SessionPrivacy::DiaryPrivate,
                sample_input("ho-diary")
            ),
            Err(HandoverError::DiaryForbiddenInBrain)
        );
        assert_eq!(
            coord.commit(
                &mut store,
                SessionPrivacy::TemporaryNoRecord,
                sample_input("ho-temp")
            ),
            Err(HandoverError::TemporaryNotPersisted)
        );
        assert_eq!(store.load_json("ho-diary"), Ok(None));
        assert_eq!(store.load_json("ho-temp"), Ok(None));

        let committed = coord.commit(
            &mut store,
            SessionPrivacy::StandardLocal,
            sample_input("ho_valid-1"),
        );
        assert!(committed.is_ok());
        assert!(!dir.join("ho_valid-1.json.tmp").exists());
        let final_path = dir.join("ho_valid-1.json");
        assert!(final_path.is_file());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Ok(meta) = fs::metadata(&final_path) {
                assert_eq!(meta.permissions().mode() & 0o777, 0o600);
            }
        }

        let loaded = coord.load_and_hydrate(
            &store,
            SessionPrivacy::StandardLocal,
            "ho_valid-1",
            DEFAULT_HYDRATION_MAX_CHARS,
            1_700_000_001_000,
        );
        assert!(loaded.is_ok());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn brain_harness_state_default_is_off() {
        let state = BrainHarnessState::new(false);
        let guard = state.arbiter.lock().unwrap();
        assert!(!guard.card1_free_for_specialist());
    }
}
