//! The auto-roles snapshot's state built by this process (council p22, platform: Node-less boot). Core
//! publishes it as `auto-roles-snapshot.json` (core rust-auto-roles.cjs `autoRolesState`, started at its
//! boot, demand-driven) for `GET /api/auto-roles` (auto_roles_routes.rs). Every input it needs is this
//! process's already:
//! - the served catalogue: core's `servedCatalogue()` is its shared `modelsInstalled()` (`null` when the
//!   engine cannot be read); here the front's installed list (model_state_routes.rs `installed_cached`, the
//!   same list model_manager_routes.rs uses as the served catalogue);
//! - the roles on other machines and their models: core chat-machines.cjs `remoteRoles()` and
//!   `machineModels()` ask the native machine registry's `chatTarget` for each chat role
//!   (inference-machines.cjs `ask('chatTarget')`, answered by machine_service.rs over
//!   `inference_machines::target`); here the registry is read once and `target` asked in process.
//!
//! Behind `NOEVIA_RUST_AUTO_ROLES_STATE=1` (read once; unset or any other value: core's snapshot file, as
//! today; `shadow`: core's file answers and the state built here is compared with it, see [`Mode::Shadow`]).
//! On, the GET builds the state per request and no longer touches the demand marker for it, so core stops
//! building it once nothing else asks (the health route still touches the marker for its own
//! snapshot). The state goes through the very reader of core's file ([`crate::auto_roles_routes::from_state`]),
//! so both paths answer from the same interpretation.
//!
//! Core's rules kept (tests/auto_roles_state.rs replays core's own `autoRolesState` and `createChatMachines`):
//! - catalogue rows: those with a string `name`, as `{ name, missingFile: !!missingFile }`, in order;
//! - `machineRoles`: the chat roles in chat-machines `CHAT_ROLES` order (fast, smart, code, creative, vision)
//!   whose `chatTarget` is truthy;
//! - `machineModels`: one row per (model, machine id) in that order, `{ model, machine: { id, name }, roles }`,
//!   leaving out a model the catalogue lists under any row's `name` (#1855, missing files included: kept for
//!   parity, filed as sbstndalton/noevia#2866, change core and this together);
//! - a registry that cannot be read (`machinesUnavailable`) fails the whole build: core publishes nothing and
//!   the file ages out, which the route reads as an engine it cannot reach. Here: [`Unavailable`], read the same.
//!
//! Named differences:
//! - core's reranker-settings fence (`RERANKER_SETTINGS_UNAVAILABLE` fails core's build) has no counterpart:
//!   the front's installed list does not read the reranker settings;
//! - core reuses its 2 s shared installed read and republishes every 15 s; here each GET reads now, so with
//!   the switch at `1` (and the background comparison at `shadow`) a GET waits for core's facts up to the installed list's own deadline (15 s, where core's
//!   file was waited for at most 2 s), and each read does what `GET /api/models/installed` does (it also hands
//!   core's remembered last-loaded model to the maintenance gate, `adopt_last_loaded`);
//! - the installed list still asks core for the sidecar facts (`/internal/models/facts`, R11's bridge): with
//!   no core answering, the catalogue is unknown (`null`) and the machine roles are still reported.
use crate::auto_roles_routes::{self, Published};
use crate::inference_machines as registry;
use js_json::JValue;
use serde_json::Value;
use std::sync::{Arc, OnceLock};

pub const SWITCH: &str = "NOEVIA_RUST_AUTO_ROLES_STATE";

/// core chat-machines.cjs `CHAT_ROLES` (the key order of `ROLE_LABEL`).
pub const CHAT_ROLES: [&str; 5] = ["fast", "smart", "code", "creative", "vision"];

/// What the switch says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Unset or any other value: core's file, as today.
    Off,
    /// `1`: the state is built here; core is not asked.
    On,
    /// `shadow`: core's file answers; the state built here is compared with it off the request path and
    /// each difference logged by field name only (no model or machine names).
    Shadow,
}

/// The switch's rule: exactly `1` or exactly `shadow`.
pub fn mode_of(raw: Option<&str>) -> Mode {
    match raw {
        Some("1") => Mode::On,
        Some("shadow") => Mode::Shadow,
        _ => Mode::Off,
    }
}

/// `NOEVIA_RUST_AUTO_ROLES_STATE`, read once.
pub fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| mode_of(std::env::var(SWITCH).ok().as_deref()))
}

/// The switch is `1`.
pub fn enabled() -> bool {
    mode() == Mode::On
}

/// The fields in which the state built here differs from core's (`[]`: the same).
pub fn differences(native: &Published, core: &Published) -> Vec<&'static str> {
    let mut out = Vec::new();
    if native.catalogue != core.catalogue {
        out.push("catalogue");
    }
    if native.machine_roles != core.machine_roles {
        out.push("machineRoles");
    }
    if native.machine_models != core.machine_models {
        out.push("machineModels");
    }
    out
}

/// The shadow's log line for one comparison (`None`: nothing to say). `core` is core's file as the route
/// read it (`None`: unusable or stale, which is not compared), `native` the state built here.
pub fn shadow_line(native: Option<&Published>, core: Option<&Published>) -> Option<String> {
    let core = core?;
    let Some(native) = native else {
        return Some("auto-roles state shadow: unavailable here, core's file usable".to_owned());
    };
    let fields = differences(native, core);
    (!fields.is_empty())
        .then(|| format!("auto-roles state shadow: differs in {}", fields.join(", ")))
}

/// Builds the state here and compares it with core's, off the request path (one at a time: a comparison
/// still running skips the next).
pub fn shadow(app: &Arc<crate::App>, core: Option<Published>) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static BUSY: AtomicBool = AtomicBool::new(false);
    if core.is_none() || BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    // Released when the task ends however it ends (also when it is dropped unfinished).
    struct Release;
    impl Drop for Release {
        fn drop(&mut self) {
            BUSY.store(false, Ordering::Release);
        }
    }
    let release = Release;
    let app = Arc::clone(app);
    tokio::spawn(async move {
        let _release = release;
        let native = build(&app).await;
        if let Some(line) = shadow_line(native.as_ref(), core.as_ref()) {
            eprintln!("{line}");
        }
    });
}

/// Core's build threw (`machinesUnavailable`): nothing is published.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unavailable;

/// What one `chatTarget(role)` answered.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// The target (`null` or another falsy value: the role runs here).
    Target(Value),
    /// The registry refused with this error code.
    Refused(String),
}

/// A chat role on another machine, as `machineModels` reads it.
#[derive(Debug, Clone, PartialEq)]
struct Remote {
    role: &'static str,
    target: Value,
}

/// chat-machines.cjs `remoteRoles()`: `{ role: target }` for every role whose target is truthy. The
/// registry is native (`machines.native`), so any refusal is thrown on (`target`), whatever its code.
fn remote_roles(target: &dyn Fn(&str) -> Answer) -> Result<Vec<Remote>, String> {
    let mut out = Vec::new();
    for role in CHAT_ROLES {
        match target(role) {
            Answer::Target(t) if registry::truthy(&t) => out.push(Remote { role, target: t }),
            Answer::Target(_) => {}
            Answer::Refused(code) => return Err(code),
        }
    }
    Ok(out)
}

/// JavaScript `===` of two JSON values read from the registry's answer (objects never equal: two
/// answers are two objects).
fn strict_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::String(x), Value::String(y)) => x == y,
        _ => false,
    }
}

/// serde to the key-order-keeping value core's file is read as (`undefined` for a missing key,
/// which `JSON.stringify` leaves out of an object).
fn to_j(v: &Value) -> JValue {
    match v {
        Value::Null => JValue::Null,
        Value::Bool(b) => JValue::Bool(*b),
        Value::Number(n) => JValue::Num(n.as_f64().unwrap_or(f64::NAN)),
        Value::String(s) => JValue::Str(s.clone()),
        Value::Array(items) => JValue::Arr(items.iter().map(to_j).collect()),
        Value::Object(map) => JValue::Obj(map.iter().map(|(k, v)| (k.clone(), to_j(v))).collect()),
    }
}

/// One `machineModels()` row: `model`, `machine.id` and `machine.name` as read (`None`: `undefined`).
struct ModelRow {
    model: Option<Value>,
    id: Option<Value>,
    name: Option<Value>,
    roles: Vec<&'static str>,
}

/// `===` of two property reads (`None`: `undefined`).
fn read_eq(a: &Option<Value>, b: &Option<Value>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => strict_eq(a, b),
        _ => false,
    }
}

/// chat-machines.cjs `machineModels()` over `remote`: one row per (model, machine id). `Err`: core's
/// `t.machine.id` threw (a target without a machine object), which `autoRolesState` reads as no rows.
fn machine_models(remote: &[Remote]) -> Result<Vec<ModelRow>, ()> {
    let mut out: Vec<ModelRow> = Vec::new();
    for r in remote {
        let model = r.target.get("model").cloned();
        let machine = match r.target.get("machine") {
            None | Some(Value::Null) => return Err(()),
            Some(m) => m,
        };
        let id = machine.get("id").cloned();
        match out
            .iter_mut()
            .find(|row| read_eq(&row.model, &model) && read_eq(&row.id, &id))
        {
            Some(row) => row.roles.push(r.role),
            None => out.push(ModelRow {
                model,
                id,
                name: machine.get("name").cloned(),
                roles: vec![r.role],
            }),
        }
    }
    Ok(out)
}

/// core rust-auto-roles.cjs `autoRolesState` with `servedCatalogue()` answering `catalogue` (`None`: `null`)
/// and the registry answering `target`. The state as core writes it in the snapshot (without the
/// envelope): `{ catalogue, machineRoles, machineModels }`.
pub fn state(
    catalogue: Option<&[JValue]>,
    target: &dyn Fn(&str) -> Answer,
) -> Result<JValue, Unavailable> {
    let rows = catalogue.map(|rows| {
        rows.iter()
            .filter(|m| m.truthy() && m.get("name").as_str().is_some())
            .map(|m| {
                JValue::obj([
                    ("name", m.get("name").clone()),
                    ("missingFile", JValue::Bool(m.get("missingFile").truthy())),
                ])
            })
            .collect::<Vec<_>>()
    });
    // `Object.keys(remoteRoles())`, then `machineModels()` (which asks again: one registry read here).
    let remote = match remote_roles(target) {
        Ok(remote) => remote,
        Err(code) if code == "machinesUnavailable" => return Err(Unavailable),
        Err(_) => Vec::new(),
    };
    let machine_roles: Vec<JValue> = remote.iter().map(|r| JValue::from(r.role)).collect();
    // #1855: `new Set(rows.map((m) => m?.name))`, every row of the unfiltered list.
    let served: Vec<&JValue> = catalogue
        .unwrap_or_default()
        .iter()
        .map(|m| m.get("name"))
        .collect();
    let read = |v: &Option<Value>| v.as_ref().map_or(JValue::Undefined, to_j);
    let machine_models: Vec<JValue> = machine_models(&remote)
        .unwrap_or_default()
        .into_iter()
        .filter(|row| {
            let model = read(&row.model);
            !served.iter().any(|name| same_value_zero(name, &model))
        })
        .map(|row| {
            let machine = defined([("id", read(&row.id)), ("name", read(&row.name))]);
            let roles = JValue::Arr(row.roles.into_iter().map(JValue::from).collect());
            defined([
                ("model", read(&row.model)),
                ("machine", machine),
                ("roles", roles),
            ])
        })
        .collect();
    Ok(JValue::Obj(vec![
        (
            "catalogue".to_owned(),
            rows.map_or(JValue::Null, JValue::Arr),
        ),
        ("machineRoles".to_owned(), JValue::Arr(machine_roles)),
        ("machineModels".to_owned(), JValue::Arr(machine_models)),
    ]))
}

/// An object as `JSON.stringify` writes it and core's file is read back: an `undefined` member is left out
/// (so the state equals what the route reads from core's file with it, and the shadow compares alike).
fn defined<const N: usize>(pairs: [(&str, JValue); N]) -> JValue {
    JValue::Obj(
        pairs
            .into_iter()
            .filter(|(_, v)| !matches!(v, JValue::Undefined))
            .map(|(k, v)| (k.to_owned(), v))
            .collect(),
    )
}

/// `Set.prototype.has` (SameValueZero) on two primitives; objects are never the same here.
fn same_value_zero(a: &JValue, b: &JValue) -> bool {
    match (a, b) {
        (JValue::Undefined, JValue::Undefined) | (JValue::Null, JValue::Null) => true,
        (JValue::Bool(x), JValue::Bool(y)) => x == y,
        (JValue::Num(x), JValue::Num(y)) => x == y || (x.is_nan() && y.is_nan()),
        (JValue::Str(x), JValue::Str(y)) => x == y,
        _ => false,
    }
}

/// `chatTarget` answered from one read of the registry state (machine_service.rs's `chatTarget` op).
pub fn registry_target(state: &Value) -> impl Fn(&str) -> Answer + '_ {
    move |role| Answer::Target(registry::target(state, role))
}

/// The published state built now, as the route reads core's file: `None` when core's build would have
/// thrown (the route then answers as for a stale file).
pub async fn build(app: &Arc<crate::App>) -> Option<Published> {
    let catalogue = crate::model_state_routes::installed_cached(app).await.ok();
    let registry = crate::machine_service::read(app).await;
    let doc = match &registry {
        Ok(s) => state(catalogue.as_deref(), &registry_target(s)),
        Err(refusal) => {
            let code = refusal
                .1
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            state(catalogue.as_deref(), &move |_| {
                Answer::Refused(code.clone())
            })
        }
    }
    .ok()?;
    auto_roles_routes::from_state(&doc)
}
