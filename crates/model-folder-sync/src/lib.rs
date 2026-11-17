//! noevia-core's model folder sync (`server/model-folder-sync.cjs` `createFolderSync`, roadmap C3) as Rust
//! over a [`Host`] the front implements. Only the front's folder_sync.rs calls it, behind its switch (off).
//!
//! A model file that appears in the models folder becomes a usable model on its own: the sync asks the model
//! manager for the files that have no settings, registers each with safe defaults, and reloads the engine's
//! presets once. A file the manager refuses (400 or 409: a draft head, a name already taken, a clash; 404
//! only as the manager's own "no such file" answer, [`Fault::missing_file`]) is remembered in the state file
//! and never retried, so a broken file cannot cause an endless retry loop. A busy
//! engine (calibration, auto-tune, the maintenance hold, #872) defers the scan to the next tick; so does a
//! refused maintenance hold (never remembered: busy is transient).
//!
//! [`FolderSync::run`] is Node's `run()`: the same host calls in the same order, the same log lines and the
//! same report ([`Report::to_json`] is the object `run()` resolves to, in its key order). The schedule
//! (`start`/`stop`: first scan [`FIRST_DELAY`] after start, then every [`INTERVAL`] after a scan ends) is
//! the host's: [`FolderSync::stopped`] is what a timer loop checks before it schedules the next tick.
//!
//! Named differences (each from reading the Node source; the recorder skips these inputs):
//! - a stem the manager lists that is not a JSON string is ignored by the host (Node registers
//!   `String(value)` and keeps the value itself in the never-retry list);
//! - the state file's `skip` keeps strings only (Node's Set keeps any JSON value, a string `skip`
//!   becomes its characters in both), and a file that is not UTF-8 or holds a lone surrogate escape reads
//!   as no file (Node reads it with U+FFFD / keeps the surrogate);
//! - `stop()` during a scan stops the schedule for good: Node's tick re-arms its timer after a scan that
//!   was running when `stop()` cleared it (sbstndalton/noevia#2841 item 1);
//! - a stem the manager lists twice in one answer is registered once: Node registers it again, the manager
//!   answers 409 (the name is taken by the first) and Node puts a model it has just set up on the never-retry
//!   list, so it is never set up again once its settings are removed (noevia#2841 item 2). The recorder hands
//!   Node the de-duplicated listing, so both sides make the same calls;
//! - a 404 is permanent only when it is the manager's own refusal of the name ([`Fault::missing_file`]):
//!   any other 404 (a manager without the route, a proxy answering while the manager restarts) is a
//!   transient failure, retried at the next scan. Node remembered every 404, so one such answer put every
//!   new file on the never-retry list for good (noevia#2841 item 3). The recorder hands Node any other 404
//!   as a 503, which Node treats the same way;
//! - a lease lost after the held write ([`HoldFault::Lost`]) still reports and logs what the write did: the
//!   models it set up (with the "after its next reload" note: the reload did not complete under the hold)
//!   and the files it could not set up, then the failure. Node rethrew the error, reported `{ added: [],
//!   error }` and logged only the failure, so registrations that happened were invisible (noevia#2841
//!   item 4). The report is [`Report::Lost`]; the recorder rewrites Node's output for those scans into this
//!   shape from the batch it saw written.
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

/// The model manager's answers that always mean "never retry this file": 400 and 409. A 404 means it only
/// as the manager's own refusal of the name ([`Fault::missing_file`]).
pub const RETRY_NEVER: [u16; 2] = [400, 409];
/// Node's `intervalMs`: 15 minutes between the end of one scan and the start of the next.
pub const INTERVAL: Duration = Duration::from_secs(15 * 60);
/// Node's `firstDelayMs`: the first scan 20 s after start.
pub const FIRST_DELAY: Duration = Duration::from_secs(20);
/// The never-retry list keeps its last 500 entries in the file (the process keeps them all).
pub const KEEP: usize = 500;
/// The state file's name in the data directory (index.cjs `path.join(DATA_DIR, 'model-folder-sync.json')`).
pub const STATE_FILE: &str = "model-folder-sync.json";

/// A host step that failed: Node's thrown error, with its `status` when the model manager answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    /// `e.status`; `None` when the manager did not answer.
    pub status: Option<u16>,
    /// `e.message`; an empty message reads as absent, as in Node.
    pub message: String,
    /// The manager answered 404 because no model file in its folder matches the name (its own refusal,
    /// not a missing route): only then is a 404 permanent.
    pub missing_file: bool,
}

impl Fault {
    pub fn new(status: Option<u16>, message: impl Into<String>) -> Fault {
        Fault {
            status,
            message: message.into(),
            missing_file: false,
        }
    }

    /// The manager's 404 for a name no model file in its folder matches.
    pub fn missing_file(message: impl Into<String>) -> Fault {
        Fault {
            status: Some(404),
            message: message.into(),
            missing_file: true,
        }
    }

    /// Whether this answer puts the file on the never-retry list.
    pub fn never_retry(&self) -> bool {
        match self.status {
            Some(404) => self.missing_file,
            Some(s) => RETRY_NEVER.contains(&s),
            None => false,
        }
    }
}

/// Why `writePresets` did not finish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HoldFault<T = ()> {
    /// The maintenance hold was refused (409, Node's `holdRefused`): the scan is deferred; nothing was
    /// written.
    Refused,
    /// The hold could not be taken or covered: the scan fails with this message; nothing was written.
    Failed(String),
    /// The write ran, then the lease was lost (under the reload): the scan fails with this message, and
    /// `written` is what the write returned.
    Lost { message: String, written: T },
}

/// What the sync needs from the process that runs it (index.cjs's `createFolderSync` arguments).
pub trait Host {
    /// `listUnregistered()`: the stems of the model files that have no settings (`GET models`,
    /// `unregistered`; an answer without an array is an empty list).
    fn list_unregistered(&self) -> Result<Vec<String>, Fault>;
    /// `register(stem)`: `POST sections/{stem}/safe-defaults`.
    fn register(&self, stem: &str) -> Result<(), Fault>;
    /// `reloadPresets()` without unloading: `Some(ok)`, or `None` when it threw (Node's `catch { pending }`).
    fn reload_presets(&self) -> Option<bool>;
    /// Whether the engine has Node's `writePresets` (a held write and its reload under one hold).
    fn held_writes(&self) -> bool;
    /// `writePresets(write, reloadIf)`: take the hold, run `write`, reload when `reload_if` says so
    /// (`Some(ok)`; `None` when not asked), release. A failure after `write` ran is [`HoldFault::Lost`]
    /// with what it returned. Only called when [`Host::held_writes`] is true.
    fn write_presets<T>(
        &self,
        write: impl FnOnce() -> T,
        reload_if: impl FnOnce(&T) -> bool,
    ) -> Result<(T, Option<bool>), HoldFault<T>>;
    /// `busy()` (`modelManager.tuningActive()`): a host that cannot tell answers true (Node's catch).
    fn busy(&self) -> bool;
    /// `now()`: milliseconds since the epoch.
    fn now(&self) -> u64;
    /// One log line.
    fn log(&self, line: &str);
}

/// The object `run()` resolves to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Report {
    /// A scan was already running: `{ added: [], skipped: [] }`.
    AlreadyRunning,
    /// The engine was busy before the scan: `{ added: [], deferred: true, at }`.
    Busy { at: u64 },
    /// The held batch's hold was refused: `{ added: [], skipped, deferred: true, at }`.
    HoldRefused { skipped: Vec<String>, at: u64 },
    /// `{ added, skipped, failed, deferred?, at }`.
    Done {
        added: Vec<String>,
        skipped: Vec<String>,
        failed: Vec<String>,
        deferred: bool,
        at: u64,
    },
    /// The scan failed: `{ added: [], error }`.
    Failed { error: String },
    /// The held write ran and then its lease was lost: `{ added, failed, error }` (Node reported
    /// `{ added: [], error }`; noevia#2841 item 4).
    Lost {
        added: Vec<String>,
        failed: Vec<String>,
        error: String,
    },
}

impl Report {
    /// `JSON.stringify` of Node's object, in its key order.
    pub fn to_json(&self) -> String {
        use serde_json::json;
        let list = |v: &[String]| json!(v).to_string();
        match self {
            Report::AlreadyRunning => r#"{"added":[],"skipped":[]}"#.to_owned(),
            Report::Busy { at } => format!(r#"{{"added":[],"deferred":true,"at":{at}}}"#),
            Report::HoldRefused { skipped, at } => format!(
                r#"{{"added":[],"skipped":{},"deferred":true,"at":{at}}}"#,
                list(skipped)
            ),
            Report::Done {
                added,
                skipped,
                failed,
                deferred,
                at,
            } => format!(
                r#"{{"added":{},"skipped":{},"failed":{}{},"at":{at}}}"#,
                list(added),
                list(skipped),
                list(failed),
                if *deferred { r#","deferred":true"# } else { "" }
            ),
            Report::Failed { error } => format!(r#"{{"added":[],"error":{}}}"#, json!(error)),
            Report::Lost {
                added,
                failed,
                error,
            } => format!(
                r#"{{"added":{},"failed":{},"error":{}}}"#,
                list(added),
                list(failed),
                json!(error)
            ),
        }
    }

    /// The models this scan set up.
    pub fn added(&self) -> &[String] {
        match self {
            Report::Done { added, .. } | Report::Lost { added, .. } => added,
            _ => &[],
        }
    }
}

/// The never-retry list: insertion order, no duplicates (Node's Set of strings).
#[derive(Debug, Default, Clone)]
struct Skip {
    order: Vec<String>,
    seen: HashSet<String>,
}

impl Skip {
    fn has(&self, stem: &str) -> bool {
        self.seen.contains(stem)
    }
    fn add(&mut self, stem: &str) {
        if self.seen.insert(stem.to_owned()) {
            self.order.push(stem.to_owned());
        }
    }
    fn list(&self) -> Vec<String> {
        self.order.clone()
    }
    /// `[...skip].slice(-500)`.
    fn tail(&self) -> &[String] {
        let from = self.order.len().saturating_sub(KEEP);
        self.order.get(from..).unwrap_or(&[])
    }
}

/// Node's `new Set(JSON.parse(text).skip || [])` inside its `try { } catch { /* first run */ }`.
fn read_skip(text: &str) -> Skip {
    use serde_json::Value;
    let mut skip = Skip::default();
    let Ok(Value::Object(top)) = serde_json::from_str::<Value>(text) else {
        // Not JSON, or `null.skip` threw; any other value has no `skip` (undefined || []).
        return skip;
    };
    match top.get("skip") {
        Some(Value::Array(items)) => {
            for item in items {
                if let Value::String(s) = item {
                    skip.add(s);
                }
            }
        }
        // A string is iterable: its code points.
        Some(Value::String(s)) => {
            for c in s.chars() {
                skip.add(c.encode_utf8(&mut [0; 4]));
            }
        }
        // Falsy (`|| []`) or not iterable (`new Set(5)` throws, caught): empty either way.
        _ => {}
    }
    skip
}

/// The sync: the never-retry list, the state file and the one-scan-at-a-time flag.
#[derive(Debug)]
pub struct FolderSync {
    state_file: Option<PathBuf>,
    skip: Mutex<Skip>,
    running: AtomicBool,
    stopped: AtomicBool,
}

impl FolderSync {
    /// `createFolderSync({ stateFile })`: the never-retry list is read from the state file once, here.
    pub fn new(state_file: Option<PathBuf>) -> FolderSync {
        let skip = state_file
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| String::from_utf8(b).ok())
            .map(|t| read_skip(&t))
            .unwrap_or_default();
        FolderSync {
            state_file,
            skip: Mutex::new(skip),
            running: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
        }
    }

    /// `skipped()`: the never-retry list.
    pub fn skipped(&self) -> Vec<String> {
        self.skip_lock().list()
    }

    /// `stop()`: the host's timer loop schedules no further scan once this is set.
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
    }

    pub fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    fn skip_lock(&self) -> std::sync::MutexGuard<'_, Skip> {
        self.skip.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// `remember(stem)`: into the list, then the file (best effort, mode 0600 when it is created).
    fn remember(&self, stem: &str) {
        let text = {
            let mut skip = self.skip_lock();
            skip.add(stem);
            serde_json::json!({ "skip": skip.tail() }).to_string()
        };
        if let Some(path) = &self.state_file {
            let _ = write_private(path, text.as_bytes());
        }
    }

    /// One scan: Node's `run()`.
    pub fn run<H: Host>(&self, host: &H) -> Report {
        if self
            .running
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Report::AlreadyRunning;
        }
        // Node's `finally { running = false }`: a host step that panics must not leave every later
        // scan answering "already running".
        let _running = Running(&self.running);
        self.scan(host)
    }

    fn scan<H: Host>(&self, host: &H) -> Report {
        // #872: calibration and auto-tune restore models.ini by revision; a safe-defaults write in the
        // middle of one breaks that restore. Wait for the next tick instead.
        if host.busy() {
            return Report::Busy { at: host.now() };
        }
        match self.scan_body(host) {
            Ok(report) => report,
            Err(message) => {
                host.log(&format!("[models] folder scan failed: {message}"));
                Report::Failed { error: message }
            }
        }
    }

    fn scan_body<H: Host>(&self, host: &H) -> Result<Report, String> {
        let stems = host.list_unregistered().map_err(|f| thrown(f.message))?;
        let fresh: Vec<String> = {
            let skip = self.skip_lock();
            let mut listed = HashSet::new();
            stems
                .into_iter()
                .filter(|s| !skip.has(s) && listed.insert(s.clone()))
                .collect()
        };
        let held = host.held_writes();
        let register_fresh = || {
            let mut batch = Batch::default();
            for stem in &fresh {
                // A held batch excludes new chat/tune admissions itself. Without it keep the old per-file
                // check, so a tune starting during the scan stops remaining writes.
                if !held && host.busy() {
                    batch.deferred = true;
                    break;
                }
                match host.register(stem) {
                    Ok(()) => batch.added.push(stem.clone()),
                    Err(f) if f.never_retry() => self.remember(stem),
                    Err(f) => batch.failed.push(format!(
                        "{stem} ({})",
                        if f.message.is_empty() {
                            "error"
                        } else {
                            &f.message
                        }
                    )),
                }
            }
            batch
        };
        let (batch, reload) = if !fresh.is_empty() && held {
            match host.write_presets(register_fresh, |b: &Batch| !b.added.is_empty()) {
                Ok(done) => done,
                // Busy is transient: never put these files in the permanent refusal list.
                Err(HoldFault::Refused) => {
                    return Ok(Report::HoldRefused {
                        skipped: self.skipped(),
                        at: host.now(),
                    })
                }
                Err(HoldFault::Failed(message)) => return Err(thrown(message)),
                // The registrations happened: say so before the failure (noevia#2841 item 4).
                Err(HoldFault::Lost { message, written }) => {
                    log_batch(host, &written, None);
                    let error = thrown(message);
                    host.log(&format!("[models] folder scan failed: {error}"));
                    return Ok(Report::Lost {
                        added: written.added,
                        failed: written.failed,
                        error,
                    });
                }
            }
        } else {
            let batch = register_fresh();
            let reload = if batch.added.is_empty() {
                None
            } else {
                host.reload_presets()
            };
            (batch, reload)
        };
        log_batch(host, &batch, reload);
        Ok(Report::Done {
            added: batch.added,
            skipped: self.skipped(),
            failed: batch.failed,
            deferred: batch.deferred,
            at: host.now(),
        })
    }
}

/// The lines a scan logs for its batch: the models set up (with the next-reload note unless the reload
/// answered ok), then the files that failed.
fn log_batch<H: Host>(host: &H, batch: &Batch, reload: Option<bool>) {
    if !batch.added.is_empty() {
        let n = batch.added.len();
        let note = if reload == Some(true) {
            ""
        } else {
            " The engine will offer them after its next reload."
        };
        host.log(&format!(
            "[models] set up {n} new model{} from the models folder: {}.{note}",
            if n == 1 { "" } else { "s" },
            batch.added.join(", ")
        ));
    }
    if !batch.failed.is_empty() {
        host.log(&format!(
            "[models] could not set up: {}",
            batch.failed.join(", ")
        ));
    }
}

/// Clears the one-scan-at-a-time flag when the scan ends, however it ends.
struct Running<'a>(&'a AtomicBool);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// `String(e?.message || e)`: an Error without a message prints as `Error`.
fn thrown(message: String) -> String {
    if message.is_empty() {
        "Error".to_owned()
    } else {
        message
    }
}

#[derive(Debug, Default)]
struct Batch {
    added: Vec<String>,
    failed: Vec<String>,
    deferred: bool,
}

/// `fs.writeFileSync(path, text, { mode: 0o600 })`: the mode applies when the file is created.
fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_state_file_reads_like_nodes_set() {
        let list = |t: &str| read_skip(t).list();
        assert_eq!(list(r#"{"skip":["a","b","a"]}"#), ["a", "b"]);
        assert_eq!(list(r#"{"skip":"ab"}"#), ["a", "b"]);
        assert!(list(r#"{"skip":5}"#).is_empty());
        assert!(list(r#"{"skip":null}"#).is_empty());
        assert!(list("null").is_empty());
        assert!(list("[1]").is_empty());
        assert!(list("not json").is_empty());
        assert!(list(r#"{"other":1}"#).is_empty());
        assert_eq!(list(r#"{"skip":["a",1,{"x":1},"b"]}"#), ["a", "b"]);
    }

    /// A host whose listing panics (a host bug); every other step is inert.
    struct Panicking;

    #[allow(clippy::panic)]
    impl Host for Panicking {
        fn list_unregistered(&self) -> Result<Vec<String>, Fault> {
            panic!("host bug")
        }
        fn register(&self, _: &str) -> Result<(), Fault> {
            Ok(())
        }
        fn reload_presets(&self) -> Option<bool> {
            None
        }
        fn held_writes(&self) -> bool {
            false
        }
        fn write_presets<T>(
            &self,
            write: impl FnOnce() -> T,
            _: impl FnOnce(&T) -> bool,
        ) -> Result<(T, Option<bool>), HoldFault<T>> {
            Ok((write(), None))
        }
        fn busy(&self) -> bool {
            false
        }
        fn now(&self) -> u64 {
            1
        }
        fn log(&self, _: &str) {}
    }

    #[test]
    fn a_panicking_host_does_not_wedge_later_scans() {
        let sync = FolderSync::new(None);
        let caught =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sync.run(&Panicking)));
        assert!(caught.is_err());
        assert!(!sync.running.load(Ordering::Acquire), "the flag is cleared");
    }

    #[test]
    fn the_file_keeps_the_last_500() {
        let mut skip = Skip::default();
        for i in 0..503 {
            skip.add(&format!("m{i}"));
        }
        let tail = skip.tail();
        assert_eq!(tail.len(), KEEP);
        assert_eq!(tail.first().map(String::as_str), Some("m3"));
        assert_eq!(skip.list().len(), 503);
    }

    #[test]
    fn reports_print_in_nodes_key_order() {
        assert_eq!(
            Report::AlreadyRunning.to_json(),
            r#"{"added":[],"skipped":[]}"#
        );
        assert_eq!(
            Report::Busy { at: 7 }.to_json(),
            r#"{"added":[],"deferred":true,"at":7}"#
        );
        assert_eq!(
            Report::HoldRefused {
                skipped: vec!["x".into()],
                at: 8
            }
            .to_json(),
            r#"{"added":[],"skipped":["x"],"deferred":true,"at":8}"#
        );
        let done = |deferred| Report::Done {
            added: vec!["a".into()],
            skipped: vec![],
            failed: vec!["b (no)".into()],
            deferred,
            at: 9,
        };
        assert_eq!(
            done(false).to_json(),
            r#"{"added":["a"],"skipped":[],"failed":["b (no)"],"at":9}"#
        );
        assert_eq!(
            done(true).to_json(),
            r#"{"added":["a"],"skipped":[],"failed":["b (no)"],"deferred":true,"at":9}"#
        );
        assert_eq!(
            Report::Failed {
                error: "x \"y\"".into()
            }
            .to_json(),
            r#"{"added":[],"error":"x \"y\""}"#
        );
        let lost = Report::Lost {
            added: vec!["a".into(), "b".into()],
            failed: vec!["c (boom)".into()],
            error: "lost".into(),
        };
        assert_eq!(
            lost.to_json(),
            r#"{"added":["a","b"],"failed":["c (boom)"],"error":"lost"}"#
        );
        assert_eq!(lost.added(), ["a", "b"]);
    }
}
