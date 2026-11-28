//! A machine's turn in this front's own admission latch (sbstndalton/noevia#3247 slice F, the
//! residual R1 of the maintenance-latch slice), behind the strict switch [`SWITCH`]
//! (`NOEVIA_RUST_ADMISSION_AUTHORITY`): unset, empty or `0` off, `1` on, anything else refuses the
//! start (the value is never echoed).
//!
//! Off, nothing here runs: an ask that names a machine (`{role, machine, model}`, one caller:
//! research on a Smart role that an inference machine serves) is latched by Node's
//! `/internal/inference-admission/lease`, and with no answer from Node it is refused, as before.
//!
//! On, and only where this front's own latch is installed (`NOEVIA_RUST_ADMISSION_LATCH=rust`,
//! [`super::admission_latch`]) and this side is bound ([`bind`]), the latch takes that ask in this
//! process (crates/engine-admission `latch::hold_machine`, whose order and words are replayed
//! against Node's). What it asks of this module, and what stood behind the same step in Node (core
//! inference-admission-lease.cjs `holdMachine`, chat-machines.cjs, native-machines-client.cjs):
//!
//! 1. **the role's machine now** ([`Machines::target`]): the registry row this front owns, read and
//!    projected by the code that answers Node's `chatTarget` op ([`crate::machine_service::read`],
//!    [`crate::inference_machines::target`]) and checked as Node's client checks that answer. A row
//!    that cannot be read is a refusal (503, `machinesUnavailable`); no machine, another machine or
//!    another model than the caller read is the latch's 409;
//! 2. **readiness** ([`Machines::ready`]): the machine answers its health check and serves the
//!    assigned model (crates/engine-admission `MachineTurns::ready`, the port of chat-machines.cjs
//!    `ready`), else the latch's 409 with its words and code;
//! 3. **the turn** ([`Machines::begin`]): counted on that machine by the machine service
//!    ([`crate::machine_service::Service::begin_native_turn`]) until the lease ends, so a
//!    measurement there is stopped and none starts meanwhile. Not counted is a refusal (503).
//!
//! Nothing is counted before all three pass, and every refusal holds nothing. There is no fallback:
//! an ask this latch was given is never asked of Node afterwards.
//!
//! **Network.** The only requests are `GET <address>:<port>/health`, `/v1/models` and
//! `/props?model=…` of the registry's own machine, through the on-this-network client ([`NetFetch`],
//! model_stream::net: the address judged at connect time, no redirect, no proxy, a deadline and a
//! body cap each). No key of this machine is sent.
//!
//! **Accounts.** The ask names no account and nothing here is kept per account: the registry is the
//! instance's, the count is the machine's, and a lease is named only by the ticket its holder has.

use crate::inference_machines as registry;
use crate::machine_service::Service;
use engine_admission::latch::{Fault, Leave, Target, Wait};
use engine_admission::machine_health::{Fetch, NetFetch};
use engine_admission::machine_turn::{MachineTurns, Ready};
use engine_admission::machines;
use serde_json::Value;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

/// The switch.
pub const SWITCH: &str = "NOEVIA_RUST_ADMISSION_AUTHORITY";
/// native-machines-client.cjs `unavailable()`: its message and code. The latch shows its own busy
/// words for it (the error carries no public message) and keeps the code.
pub const UNAVAILABLE: &str = "Inference machines are unavailable.";
pub const UNAVAILABLE_CODE: &str = "machinesUnavailable";
/// native-machines-client.cjs `READ_DEADLINE`: how long one registry read may take.
pub const READ_DEADLINE: Duration = Duration::from_millis(2500);

/// What Node's `target` and `beginTurn` throw when the front's registry gives no answer.
pub fn unavailable() -> Fault {
    Fault {
        status: Some(503),
        message: Some(UNAVAILABLE.to_owned()),
        public: None,
        code: Some(UNAVAILABLE_CODE.to_owned()),
    }
}

/// One read of the registry's state ([`crate::inference_machines::state`]); `Err`: it could not be read.
pub type StateAnswer = Pin<Box<dyn Future<Output = Result<Value, ()>> + Send>>;
pub type States = Arc<dyn Fn() -> StateAnswer + Send + Sync>;

/// What the latch asks for a machine's turn.
pub trait Machines: Send + Sync + 'static {
    fn target<'a>(&'a self, role: &'a str) -> Wait<'a, Result<Option<Target>, Fault>>;
    fn ready<'a>(&'a self, place: &'a machines::Target) -> Wait<'a, Result<(), Fault>>;
    fn begin<'a>(&'a self, machine: &'a str) -> Wait<'a, Result<Leave, Fault>>;
}

/// The machine side over one registry reader, one fetch (and its health cache) and the machine service.
pub struct MachineSide<F> {
    states: States,
    turns: MachineTurns<F>,
    service: Arc<Service>,
}

impl<F: Fetch + Clone> MachineSide<F> {
    pub fn new(states: States, fetch: F, service: Arc<Service>) -> Self {
        MachineSide {
            states,
            turns: MachineTurns::new(fetch),
            service,
        }
    }
}

fn role_label(role: &str) -> &str {
    match role {
        "fast" => "Fast",
        "smart" => "Smart",
        "code" => "Code",
        "creative" => "Creative",
        "vision" => "Vision",
        other => other,
    }
}

/// The registry's `chatTarget` answer as the latch needs it. `Err`: not an answer Node's client
/// accepts (native-machines-client.cjs `valid('chatTarget')`: the machine's id, the base URL and the
/// model are strings and the port is a finite integer). An integer port outside `0..=u32::MAX`
/// (including negative ports) is accepted by Node's `Number.isInteger` and then refused by
/// `chatMachines.ready` as 409 `machineUnreachable`, so it stays a valid target with an `unready`
/// 409 fault instead of failing with 503 `machinesUnavailable` (sbstndalton/noevia#3298).
pub fn target_of(answer: &Value, role: &str) -> Result<Option<Target>, Fault> {
    if answer.is_null() {
        return Ok(None);
    }
    let text = |at: &str| answer.pointer(at).and_then(Value::as_str);
    let port = answer
        .get("port")
        .and_then(Value::as_f64)
        .filter(|p| p.is_finite() && p.fract() == 0.0);
    let (Some(id), Some(base), Some(model), Some(port)) =
        (text("/machine/id"), text("/baseUrl"), text("/model"), port)
    else {
        return Err(unavailable());
    };
    let machine_name = text("/machine/name").unwrap_or_default();
    if !(0.0..=f64::from(u32::MAX)).contains(&port) {
        let port_text = js_json::number_to_string(port);
        let role_text = role_label(role);
        let message = format!(
            "{role_text} model\u{2019}s machine ({machine_name}) is unreachable. Check that it is on and serving {model} on port {port_text}, or move the {role_text} role back to this machine in Settings \u{2192} Inference machines."
        );
        return Ok(Some(Target {
            machine: id.to_owned(),
            model: model.to_owned(),
            place: None,
            unready: Some(Fault::refusal(409, &message, Some("machineUnreachable"))),
        }));
    }
    Ok(Some(Target {
        machine: id.to_owned(),
        model: model.to_owned(),
        place: Some(machines::Target {
            role: role.to_owned(),
            machine_id: id.to_owned(),
            machine_name: machine_name.to_owned(),
            port: port as u32,
            model: model.to_owned(),
            base_url: base.to_owned(),
        }),
        unready: None,
    }))
}

impl<F: Fetch + 'static> Machines for MachineSide<F> {
    fn target<'a>(&'a self, role: &'a str) -> Wait<'a, Result<Option<Target>, Fault>> {
        Box::pin(async move {
            let state = match tokio::time::timeout(READ_DEADLINE, (self.states)()).await {
                Ok(Ok(state)) => state,
                Ok(Err(())) | Err(_) => return Err(unavailable()),
            };
            target_of(&registry::target(&state, role), role)
        })
    }

    fn ready<'a>(&'a self, place: &'a machines::Target) -> Wait<'a, Result<(), Fault>> {
        Box::pin(async move {
            match self.turns.ready(place).await {
                Ready::Ok => Ok(()),
                Ready::Refused { code, error, .. } => Err(Fault {
                    status: None,
                    message: None,
                    public: Some(error),
                    code: Some(code.to_owned()),
                }),
            }
        })
    }

    fn begin<'a>(&'a self, machine: &'a str) -> Wait<'a, Result<Leave, Fault>> {
        Box::pin(async move {
            let turn = self
                .service
                .begin_native_turn(machine)
                .await
                .map_err(|_| unavailable())?;
            Ok(Leave::new(move || drop(turn)))
        })
    }
}

/// Binds the machine side of `app`'s latch: its registry (read as Node's `chatTarget` op reads it),
/// the on-this-network client and its machine service. Called once, where the store listener is
/// built with the app. Off (the default) nothing is built. Where it cannot be built, a machine's
/// turn keeps asking Node's latch.
pub fn bind(app: &Arc<crate::App>) {
    let maint = &app.config.maint;
    if !maint.admission_authority || maint.machine_side.get().is_some() {
        return;
    }
    if !maint.admission_latch {
        eprintln!("[models] {SWITCH}=1 changes nothing: this server does not latch its own inference admission, so a machine's turn keeps asking Node's latch");
        return;
    }
    let fetch = match NetFetch::new() {
        Ok(fetch) => fetch,
        Err(_) => {
            eprintln!("[models] {SWITCH}=1 ignored: the on-this-network client could not be built, so a machine's turn keeps asking Node's latch");
            return;
        }
    };
    // Weak: this side lives in the app's own configuration.
    let weak = Arc::downgrade(app);
    let states: States = Arc::new(move || {
        let app = weak.upgrade();
        Box::pin(async move {
            match app {
                Some(app) => crate::machine_service::read(&app).await.map_err(|_| ()),
                None => Err(()),
            }
        })
    });
    let side: Arc<dyn Machines> =
        Arc::new(MachineSide::new(states, fetch, Arc::clone(&app.machines)));
    if maint.machine_side.set(side).is_ok() {
        eprintln!("[models] {SWITCH}=1: a machine's turn is latched by this server wherever it latches its own inference admission");
    }
}

/// The stderr notice logged when `{SWITCH}=1` is active but [`bind`] did not run.
pub fn unbound_notice(reason: &str) -> String {
    format!("[models] {SWITCH}=1 ignored: {reason}, so a machine's turn keeps asking Node's latch")
}

/// Logs when `{SWITCH}=1` is enabled on `app` and [`bind`] never ran (sbstndalton/noevia#3298).
/// Returns `true` when the notice was emitted.
pub fn note_unbound(app: &crate::App, reason: &str) -> bool {
    let maint = &app.config.maint;
    if !maint.admission_authority || maint.machine_side.get().is_some() {
        return false;
    }
    eprintln!("{}", unbound_notice(reason));
    true
}

/// Logs when `{SWITCH}=1` is set in the environment and `machine_service::router` was built
/// without an [`crate::App`], so [`bind`] never ran (sbstndalton/noevia#3298).
pub fn note_unbound_without_app(reason: &str) -> bool {
    note_unbound_from_env(std::env::var(SWITCH).ok().as_deref(), reason)
}

fn note_unbound_from_env(value: Option<&str>, reason: &str) -> bool {
    if value != Some("1") {
        return false;
    }
    eprintln!("{}", unbound_notice(reason));
    true
}

#[cfg(test)]
#[path = "machine_turns_tests.rs"]
mod tests;
