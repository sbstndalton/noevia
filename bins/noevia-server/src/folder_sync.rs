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
//!   status that decides "never retry" (a 404 only when its `detail` is the manager's own
//!   [`MANAGER_NO_FILE`]: noevia#2841 item 3);
//! - `writePresets`: [`Maint::preset_hold`] (409 = refused, the scan is deferred), the registrations, the
//!   router's reload inside the same hold when one was set up, the release; a lease lost under the reload
//!   fails the scan, as Node's rethrown `coverageLost`, and hands back the batch written before it
//!   ([`HoldFault::Lost`], so the scan still reports and logs it: noevia#2841 item 4);
//! - `reloadPresets` (an engine without a preset file): `Maint::reload_presets(false)`;
//! - `busy` (Core's `tuningActive()`): this process's own maintenance job, a front-run auto-tune that is
//!   starting or running, the inference gate's maintenance hold (a gate that does not answer counts as
//!   held, so a gate outage defers the scan), or Core's own `tuningActive()` (its calibrator, its
//!   auto-tuner, its local maintenance hold: seen only there), asked on Core's trusted bridge
//!   `POST /internal/models/tuning-active` with `{}` (core rust-folder-sync-tuning.cjs, answered only
//!   under the same switch); anything but `200 {"active": false}` is busy, so a Core without the bridge
//!   defers every scan (the release assembly pairs the two).
//!
//! Each scan runs on a blocking thread and drives one async step at a time (`Handle::block_on`), the
//! model-writes idle-unload pattern, so no step is entered from inside another.
//!
//! Named differences from Core: the manager is asked with this front's model scan client (no redirects,
//! no proxy, 8 MiB answer cap; a redirect or an oversized answer reads as no answer); `busy` adds the
//! bridge's answer to the front's own checks, where Node asked one in-process `tuningActive()`, so one
//! more process boundary can make a scan defer (never run) while Core is unreachable.
//!
//! The state file (`model-folder-sync.json`, the never-retry list) has one writer at a time: the front
//! while the switch is `rust` (Core then builds no sync and never opens the file), Core otherwise. The
//! switch changes only with a restart of both processes, so a flip hands the file over between runs;
//! both sides read and write the same `{"skip":[...]}` shape (the last 500 stems), and Core reads it at
//! its start, so a flip back keeps the front's never-retry list.
use crate::model_maint::{reload::lease_lost, Maint};
use crate::App;
use axum::http::Method;
use js_json::JValue;
use model_folder_sync::{Fault, FolderSync, HoldFault, Host};
use std::sync::Arc;
use std::time::Duration;
use tokio::runtime::Handle;

/// The switch.
pub const SWITCH: &str = "NOEVIA_RUST_FOLDER_SYNC";
/// index.cjs `managerFetch`'s 120 s.
const MANAGER_WAIT: Duration = Duration::from_secs(120);
/// Core's tuning question (core rust-folder-sync-tuning.cjs).
pub const CORE_TUNING: &str = "/internal/models/tuning-active";
/// How long the front waits for Core's answer (the scan cache bridge's 5 s).
const CORE_TUNING_WAIT: Duration = Duration::from_secs(5);
/// Bytes of Core's answer read at most (`{"active":false}` is 16).
const CORE_TUNING_CAP: usize = 4096;
/// The model manager's `detail` when no model file in its folder matches the name (noevia-model-manager
/// sections/safe_defaults.rs): the one 404 that means the file itself is not there.
pub const MANAGER_NO_FILE: &str = "no downloaded GGUF matches this name";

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
            Some((status, body)) => Err(fault_of(status.as_u16(), body.as_ref())),
            None => Err(Fault::new(None, "model manager HTTP unreachable")),
        }
    }
}

/// A manager answer that is not 2xx as the scan's fault: the message is its `error` or `model manager HTTP
/// {status}`; a 404 whose `detail` is [`MANAGER_NO_FILE`] is the manager's own refusal of the name.
fn fault_of(status: u16, body: Option<&JValue>) -> Fault {
    let error = body
        .and_then(|b| b.get("error").as_str().map(str::to_owned))
        .filter(|e| !e.is_empty())
        .unwrap_or_else(|| format!("model manager HTTP {status}"));
    let no_file = body.and_then(|b| b.get("detail").as_str()) == Some(MANAGER_NO_FILE);
    if status == 404 && no_file {
        Fault::missing_file(error)
    } else {
        Fault::new(Some(status), error)
    }
}

/// Core's answer to the tuning question: `Some(active)` only for a 200 whose body is an object with a
/// boolean `active`; everything else (another status, an oversized or unparsable body, a missing or
/// non-boolean `active`) is `None`, which [`Host::busy`] reads as busy.
fn tuning_answer(answer: Option<(u16, Vec<u8>)>) -> Option<bool> {
    let (status, bytes) = answer?;
    if status != 200 || bytes.len() > CORE_TUNING_CAP {
        return None;
    }
    let body = js_json::wtf16::parse(std::str::from_utf8(&bytes).ok()?).ok()?;
    if !body.is_object() {
        return None;
    }
    body.get("active").as_bool()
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
    ) -> Result<(T, Option<bool>), HoldFault<T>> {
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
            return Err(HoldFault::Lost {
                message: refusal_text(&outcome.body),
                written,
            });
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
        let gate_busy = match maint.gate.as_ref() {
            // A gate that does not answer cannot say it is free: busy (Node's isBusy catch).
            Some(gate) => self.rt.block_on(gate.held()) != Some(false),
            None => false,
        };
        if gate_busy {
            return true;
        }
        // Core's calibrator and auto-tuner are seen only by Core: ask it; no clear "not tuning" is busy.
        let research = &self.app.config.research;
        let answer = self.rt.block_on(research.node_call(
            CORE_TUNING,
            &serde_json::json!({}),
            CORE_TUNING_WAIT,
        ));
        tuning_answer(answer) != Some(false)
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
    fn only_a_clear_200_not_tuning_lets_a_scan_run() {
        let ok = |body: &str| Some((200u16, body.as_bytes().to_vec()));
        assert_eq!(tuning_answer(ok(r#"{"active":false}"#)), Some(false));
        assert_eq!(tuning_answer(ok(r#"{"active":true}"#)), Some(true));
        assert_eq!(
            tuning_answer(ok(r#"{"active":false,"extra":1}"#)),
            Some(false)
        );
        // No answer, another status, Core's 503 and the 404 of a Core without the bridge: no answer.
        assert_eq!(tuning_answer(None), None);
        for status in [201u16, 204, 400, 404, 500, 503] {
            assert_eq!(
                tuning_answer(Some((status, br#"{"active":false}"#.to_vec()))),
                None,
                "{status}"
            );
        }
        // A body that is not an object with a boolean `active`.
        for body in [
            "",
            "not json",
            "false",
            "null",
            "[]",
            r#"[{"active":false}]"#,
            r#"{}"#,
            r#"{"active":null}"#,
            r#"{"active":0}"#,
            r#"{"active":"false"}"#,
            r#"{"Active":false}"#,
        ] {
            assert_eq!(tuning_answer(ok(body)), None, "{body}");
        }
        // Not UTF-8, or over the cap.
        assert_eq!(tuning_answer(Some((200, vec![0xff, 0xfe]))), None);
        let big = format!(
            r#"{{"active":false,"pad":"{}"}}"#,
            "x".repeat(CORE_TUNING_CAP)
        );
        assert_eq!(tuning_answer(ok(&big)), None);
        let fits = format!(
            r#"{{"active":false,"pad":"{}"}}"#,
            "x".repeat(CORE_TUNING_CAP - 32)
        );
        assert!(fits.len() <= CORE_TUNING_CAP);
        assert_eq!(tuning_answer(ok(&fits)), Some(false));
    }

    #[test]
    fn the_bridge_path_is_cores() {
        assert_eq!(CORE_TUNING, "/internal/models/tuning-active");
    }

    #[test]
    fn only_the_managers_own_no_file_answer_makes_a_404_permanent() {
        let body = |text: &str| js_json::wtf16::parse(text).ok();
        let no_file = body(&format!(r#"{{"detail":"{MANAGER_NO_FILE}"}}"#));
        let f = fault_of(404, no_file.as_ref());
        assert!(f.missing_file && f.never_retry());
        assert_eq!(f.status, Some(404));
        assert_eq!(f.message, "model manager HTTP 404");
        // A route that is not there, a proxy's 404, an empty or unreadable body: retried next scan.
        for text in [
            r#"{"detail":"Not Found"}"#,
            r#"{"error":"no downloaded GGUF matches this name"}"#,
            r#"{"detail":"No downloaded GGUF matches this name"}"#,
            r#"{"detail":["no downloaded GGUF matches this name"]}"#,
            "{}",
            "[]",
        ] {
            let f = fault_of(404, body(text).as_ref());
            assert!(!f.missing_file && !f.never_retry(), "{text}");
        }
        assert!(!fault_of(404, None).never_retry());
        // The same detail on another status is that status's rule.
        assert!(!fault_of(503, no_file.as_ref()).never_retry());
        assert!(fault_of(409, None).never_retry());
        assert!(fault_of(400, None).never_retry());
        // The manager's `error` stays the message, as index.cjs reads it.
        let named = body(r#"{"error":"taken","detail":"x"}"#);
        assert_eq!(fault_of(409, named.as_ref()).message, "taken");
        assert_eq!(
            fault_of(409, body(r#"{"error":""}"#).as_ref()).message,
            "model manager HTTP 409"
        );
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
