//! The model folder sync in the front (crates/model-folder-sync, core `server/model-folder-sync.cjs` and its
//! wiring in `server/index.cjs`), behind `NOEVIA_RUST_FOLDER_SYNC`, off by default:
//!
//! - unset (or any other value): nothing here runs; Core scans the folder as before;
//! - `rust` (and `MODEL_LOADER_URL` set): the front scans it, 20 s after start and then 15 minutes after
//!   each scan ends, with the never-retry list in the same `model-folder-sync.json` Core keeps. Core must
//!   then not start its own sync (the core half reads the same switch); the release assembly pairs the
//!   two before the switch may be set.
//!
//! Host steps, as index.cjs wires them:
//! - `listUnregistered`: `GET {MODEL_LOADER_URL}/api/v1/models`, its `unregistered` array (strings only);
//!   an answer that is not 2xx fails the scan with the manager's `error` or `model manager HTTP {status}`
//!   (`unreachable` without an answer);
//! - `register`: `POST /api/v1/sections/{stem}/safe-defaults` with `{}`, failing the same way, with the
//!   status that decides "never retry";
//! - `writePresets`: [`Maint::preset_hold`] (409 = refused, the scan is deferred), the registrations, the
//!   router's reload inside the same hold when one was set up, the release; a lease lost under the reload
//!   fails the scan, as Node's rethrown `coverageLost`;
//! - `reloadPresets` (an engine without a preset file): `Maint::reload_presets(false)`;
//! - `busy` (Core's `tuningActive()`): this process's own maintenance job, a front-run auto-tune that is
//!   starting or running, or the inference gate's maintenance hold (a gate that does not answer counts as
//!   held, so a gate outage defers the scan).
//!
//! Each scan runs on a blocking thread and drives one async step at a time (`Handle::block_on`), the
//! model-writes idle-unload pattern, so no step is entered from inside another.
//!
//! Named differences from Core: the manager is asked with this front's model scan client (no redirects,
//! no proxy, 8 MiB answer cap; a redirect or an oversized answer reads as no answer); Core's own
//! calibrator, when Core runs it, is not seen by `busy` (pair the switch with the front's calibration and
//! auto-tune, or the held batch's hold is the only fence).
use crate::model_maint::{reload::lease_lost, Maint};
use crate::App;
use js_json::JValue;
use model_folder_sync::{Fault, FolderSync, HoldFault, Host};
use axum::http::Method;
use std::sync::Arc;
use std::time::Duration;
use tokio::runtime::Handle;

/// The switch.
pub const SWITCH: &str = "NOEVIA_RUST_FOLDER_SYNC";
/// index.cjs `managerFetch`'s 120 s.
const MANAGER_WAIT: Duration = Duration::from_secs(120);

/// Whether this front runs the folder sync: the switch is `rust` and a model loader is configured.
pub fn enabled(get: impl Fn(&str) -> Option<String>) -> bool {
    get(SWITCH).as_deref() == Some("rust") && get("MODEL_LOADER_URL").is_some_and(|v| !v.is_empty())
}

/// The front's host for one scan.
pub struct FrontHost {
    app: Arc<App>,
    rt: Handle,
}

impl FrontHost {
    pub fn new(app: Arc<App>, rt: Handle) -> FrontHost {
        FrontHost { app, rt }
    }

    fn maint(&self) -> &Arc<Maint> {
        &self.app.config.maint
    }

    /// index.cjs's `if (!r?.ok) throw Error(r?.body?.error || \`model manager HTTP ${r?.status || 'unreachable'}\`)`.
    fn manager(
        &self,
        method: Method,
        rest: &str,
        body: Option<&'static str>,
    ) -> Result<Option<JValue>, Fault> {
        let loader = &self.app.config.model_manager_scan;
        let path = format!("/api/v1/{rest}");
        let answer = self
            .rt
            .block_on(loader.send_with(method, &path, "", MANAGER_WAIT, body));
        match answer {
            Some((status, body)) if status.is_success() => Ok(body),
            Some((status, body)) => {
                let error = body
                    .as_ref()
                    .and_then(|b| b.get("error").as_str().map(str::to_owned))
                    .filter(|e| !e.is_empty());
                Err(Fault::new(
                    Some(status.as_u16()),
                    error.unwrap_or_else(|| format!("model manager HTTP {}", status.as_u16())),
                ))
            }
            None => Err(Fault::new(None, "model manager HTTP unreachable")),
        }
    }
}

/// The `error` of a refusal's JSON text (`Error` when it has none, as Node prints a bare Error).
fn refusal_text(body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_owned))
        .filter(|e| !e.is_empty())
        .unwrap_or_else(|| "Error".to_owned())
}

impl Host for FrontHost {
    fn list_unregistered(&self) -> Result<Vec<String>, Fault> {
        let body = self.manager(Method::GET, "models", None)?;
        Ok(match body.as_ref().map(|b| b.get("unregistered")) {
            Some(JValue::Arr(items)) => items
                .iter()
                .filter_map(|s| s.as_str().map(str::to_owned))
                .collect(),
            _ => Vec::new(),
        })
    }

    fn register(&self, stem: &str) -> Result<(), Fault> {
        let rest = format!(
            "sections/{}/safe-defaults",
            crate::model_manager_scan::encode_component(stem)
        );
        self.manager(Method::POST, &rest, Some("{}")).map(|_| ())
    }

    fn reload_presets(&self) -> Option<bool> {
        Some(self.rt.block_on(self.maint().reload_presets(false)).status == 200)
    }

    fn held_writes(&self) -> bool {
        self.maint().router.is_some()
    }

    fn write_presets<T>(
        &self,
        write: impl FnOnce() -> T,
        reload_if: impl FnOnce(&T) -> bool,
    ) -> Result<(T, Option<bool>), HoldFault> {
        let maint = self.maint();
        let hold = match self.rt.block_on(maint.preset_hold()) {
            Ok(hold) => hold,
            Err(o) if o.status == 409 => return Err(HoldFault::Refused),
            Err(o) => return Err(HoldFault::Failed(refusal_text(&o.body))),
        };
        let written = write();
        if !reload_if(&written) {
            self.rt.block_on(hold.release());
            return Ok((written, None));
        }
        let outcome = self.rt.block_on(maint.reload_held(&hold));
        self.rt.block_on(hold.release());
        if lease_lost(&outcome) {
            return Err(HoldFault::Failed(refusal_text(&outcome.body)));
        }
        Ok((written, Some(outcome.status == 200)))
    }

    fn busy(&self) -> bool {
        let maint = self.maint();
        if maint.local_held() {
            return true;
        }
        if let Some(native) = self.app.config.autotune.as_ref() {
            let job = native.runner.job_record();
            if native.runner.starting() || job.get("status").as_str() == Some("running") {
                return true;
            }
        }
        match maint.gate.as_ref() {
            // A gate that does not answer cannot say it is free: busy (Node's isBusy catch).
            Some(gate) => self.rt.block_on(gate.held()) != Some(false),
            None => false,
        }
    }

    fn now(&self) -> u64 {
        server_projects::wall_ms().max(0) as u64
    }

    fn log(&self, line: &str) {
        println!("{line}");
    }
}

/// index.cjs's `folderSync?.start()`: with the switch, the first scan [`model_folder_sync::FIRST_DELAY`]
/// after start, then [`model_folder_sync::INTERVAL`] after each scan ends, until `stop` turns true.
pub fn spawn(
    app: &Arc<App>,
    get: impl Fn(&str) -> Option<String>,
    mut stop: tokio::sync::watch::Receiver<bool>,
) -> Option<tokio::task::JoinHandle<()>> {
    if !enabled(get) {
        return None;
    }
    let state_file = app
        .config
        .data_dir
        .as_ref()
        .map(|d| d.join(model_folder_sync::STATE_FILE));
    let sync = Arc::new(FolderSync::new(state_file));
    let app = Arc::clone(app);
    println!("noevia-server: {SWITCH}=rust: the front scans the models folder");
    Some(tokio::spawn(async move {
        let mut wait = model_folder_sync::FIRST_DELAY;
        loop {
            tokio::select! { biased; _ = stop.wait_for(|s| *s) => break, _ = tokio::time::sleep(wait) => {} }
            let (job, host) = (
                Arc::clone(&sync),
                FrontHost::new(Arc::clone(&app), Handle::current()),
            );
            let _ = tokio::task::spawn_blocking(move || job.run(&host)).await;
            if sync.stopped() {
                break;
            }
            wait = model_folder_sync::INTERVAL;
        }
        sync.stop();
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sync_stays_cores_unless_the_switch_says_rust_and_a_loader_is_set() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                pairs
                    .iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| (*v).to_owned())
            }
        };
        assert!(!enabled(env(&[])));
        assert!(!enabled(env(&[("MODEL_LOADER_URL", "http://qa.invalid")])));
        assert!(!enabled(env(&[(SWITCH, "rust")])));
        assert!(!enabled(env(&[(SWITCH, "rust"), ("MODEL_LOADER_URL", "")])));
        assert!(!enabled(env(&[
            (SWITCH, "1"),
            ("MODEL_LOADER_URL", "http://qa.invalid")
        ])));
        assert!(!enabled(env(&[
            (SWITCH, "RUST"),
            ("MODEL_LOADER_URL", "http://qa.invalid")
        ])));
        assert!(enabled(env(&[
            (SWITCH, "rust"),
            ("MODEL_LOADER_URL", "http://qa.invalid")
        ])));
    }

    #[test]
    fn a_refusal_reads_as_its_error() {
        assert_eq!(
            refusal_text(r#"{"error":"busy","code":"maintenance_held","retryable":true}"#),
            "busy"
        );
        assert_eq!(refusal_text(r#"{"code":"x"}"#), "Error");
        assert_eq!(refusal_text("not json"), "Error");
        assert_eq!(refusal_text(r#"{"error":""}"#), "Error");
    }
}
