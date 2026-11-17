//! A scripted [`Host`] read from the same scenario JSON `tests/record.cjs` drives Node's
//! `createFolderSync` with, and the run that both sides record: every report, the host calls in order,
//! the log lines and the state file after the last scan.
#![allow(dead_code)]
use model_folder_sync::{Fault, FolderSync, HoldFault, Host};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::path::Path;

/// What one scenario produced (the recorder's `out` object).
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub reports: Vec<String>,
    pub reentry: Option<String>,
    pub calls: Vec<String>,
    pub logs: Vec<String>,
    pub state_after: Option<String>,
}

impl Outcome {
    pub fn to_value(&self) -> Value {
        json!({
            "reports": self.reports,
            "reentry": self.reentry,
            "calls": self.calls,
            "logs": self.logs,
            "stateAfter": self.state_after,
        })
    }
}

fn queue(v: &Value, key: &str) -> VecDeque<Value> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| a.iter().cloned().collect())
        .unwrap_or_default()
}

/// A scripted failure: `{ status, message }`, and `"missing": true` on a 404 that is the manager's own
/// "no such file" answer (the only permanent 404).
fn fault(v: &Value) -> Fault {
    let status = v.get("status").and_then(Value::as_u64).map(|s| s as u16);
    let message = v.get("message").and_then(Value::as_str).unwrap_or("");
    if status == Some(404) && v.get("missing").and_then(Value::as_bool) == Some(true) {
        Fault::missing_file(message)
    } else {
        Fault::new(status, message)
    }
}

pub struct Scripted<'a> {
    sync: &'a FolderSync,
    held: bool,
    busy: RefCell<VecDeque<Value>>,
    list: RefCell<VecDeque<Value>>,
    register: RefCell<BTreeMap<String, VecDeque<Value>>>,
    hold: RefCell<VecDeque<Value>>,
    reload: RefCell<VecDeque<Value>>,
    reenter_at: Option<String>,
    reentry: RefCell<Option<String>>,
    clock: Cell<u64>,
    pub calls: RefCell<Vec<String>>,
    pub logs: RefCell<Vec<String>>,
}

impl<'a> Scripted<'a> {
    pub fn new(sync: &'a FolderSync, scenario: &Value) -> Scripted<'a> {
        let register = scenario
            .get("register")
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .map(|(k, v)| {
                        let q: VecDeque<Value> = v
                            .as_array()
                            .map(|a| a.iter().cloned().collect())
                            .unwrap_or_default();
                        (k.clone(), q)
                    })
                    .collect()
            })
            .unwrap_or_default();
        Scripted {
            sync,
            held: scenario
                .get("held")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            busy: RefCell::new(queue(scenario, "busy")),
            list: RefCell::new(queue(scenario, "list")),
            register: RefCell::new(register),
            hold: RefCell::new(queue(scenario, "hold")),
            reload: RefCell::new(queue(scenario, "reload")),
            reenter_at: scenario
                .get("reenterAt")
                .and_then(Value::as_str)
                .map(str::to_owned),
            reentry: RefCell::new(None),
            clock: Cell::new(1000),
            calls: RefCell::new(Vec::new()),
            logs: RefCell::new(Vec::new()),
        }
    }

    fn call(&self, what: impl Into<String>) {
        self.calls.borrow_mut().push(what.into());
    }

    /// The next scripted reload answer: `true` (ok), `false` (not ok) or `null` (threw); `true` when
    /// the script is exhausted.
    fn next_reload(&self) -> Value {
        self.reload
            .borrow_mut()
            .pop_front()
            .unwrap_or(Value::Bool(true))
    }
}

impl Host for Scripted<'_> {
    fn list_unregistered(&self) -> Result<Vec<String>, Fault> {
        self.call("list");
        let next = self
            .list
            .borrow_mut()
            .pop_front()
            .unwrap_or_else(|| json!({ "ok": [] }));
        if let Some(fail) = next.get("fail") {
            return Err(fault(fail));
        }
        Ok(next
            .get("ok")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|s| s.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default())
    }

    fn register(&self, stem: &str) -> Result<(), Fault> {
        self.call(format!("register:{stem}"));
        if self.reenter_at.as_deref() == Some(stem) && self.reentry.borrow().is_none() {
            let inner = self.sync.run(self).to_json();
            *self.reentry.borrow_mut() = Some(inner);
        }
        let next = self
            .register
            .borrow_mut()
            .get_mut(stem)
            .and_then(VecDeque::pop_front)
            .unwrap_or_else(|| Value::String("ok".into()));
        match next {
            Value::String(s) if s == "ok" => Ok(()),
            other => Err(fault(&other)),
        }
    }

    fn reload_presets(&self) -> Option<bool> {
        self.call("reload");
        self.next_reload().as_bool()
    }

    fn held_writes(&self) -> bool {
        self.held
    }

    fn write_presets<T>(
        &self,
        write: impl FnOnce() -> T,
        reload_if: impl FnOnce(&T) -> bool,
    ) -> Result<(T, Option<bool>), HoldFault<T>> {
        self.call("write:begin");
        let hold = self
            .hold
            .borrow_mut()
            .pop_front()
            .unwrap_or_else(|| Value::String("ok".into()));
        if hold.as_str() == Some("refused") {
            self.call("write:refused");
            return Err(HoldFault::Refused);
        }
        if let Some(m) = hold.get("fail").and_then(Value::as_str) {
            self.call("write:failed");
            return Err(HoldFault::Failed(m.to_owned()));
        }
        let written = write();
        if let Some(m) = hold.get("lost").and_then(Value::as_str) {
            self.call("write:lost");
            return Err(HoldFault::Lost {
                message: m.to_owned(),
                written,
            });
        }
        let asked = reload_if(&written);
        self.call(format!("write:end:{asked}"));
        if !asked {
            return Ok((written, None));
        }
        self.call("reload");
        // reloadHeld's throw is `{ ok: false }` inside writePresets.
        Ok((written, Some(self.next_reload() == Value::Bool(true))))
    }

    fn busy(&self) -> bool {
        self.call("busy");
        // A busy check that throws (`"throw"`) counts as busy.
        match self.busy.borrow_mut().pop_front() {
            Some(Value::Bool(b)) => b,
            Some(_) => true,
            None => false,
        }
    }

    fn now(&self) -> u64 {
        let t = self.clock.get();
        self.clock.set(t + 1);
        t
    }

    fn log(&self, line: &str) {
        self.logs.borrow_mut().push(line.to_owned());
    }
}

/// Run one scenario in `dir` (the state file is `dir/model-folder-sync.json`).
pub fn play(scenario: &Value, dir: &Path) -> Outcome {
    let file = dir.join(model_folder_sync::STATE_FILE);
    let _ = std::fs::remove_file(&file);
    if let Some(text) = scenario.get("state").and_then(Value::as_str) {
        std::fs::write(&file, text).unwrap_or_else(|e| unreachable!("state file: {e}"));
    }
    let sync = FolderSync::new(Some(file.clone()));
    let host = Scripted::new(&sync, scenario);
    let runs = scenario.get("runs").and_then(Value::as_u64).unwrap_or(1);
    let reports = (0..runs).map(|_| sync.run(&host).to_json()).collect();
    let reentry = host.reentry.borrow().clone();
    let calls = host.calls.borrow().clone();
    let logs = host.logs.borrow().clone();
    Outcome {
        reports,
        reentry,
        calls,
        logs,
        state_after: std::fs::read_to_string(&file).ok(),
    }
}

/// A fresh empty directory under the target's temp dir.
pub fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "model-folder-sync-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| unreachable!("temp dir: {e}"));
    dir
}
