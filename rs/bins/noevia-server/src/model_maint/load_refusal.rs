//! Council p29-3: the load decision in the front. Core llamacpp-manager.cjs `overBudget(model)`
//! (with `sizeKnobProblem`, `footprint`, `quarantine`/`quarantineRefusal`) and
//! budget-watch-pending.cjs `pendingRefusal`, ported as Node's behaviour, not its lines.
//!
//! Today every load the front asks the engine for (calibration, auto-tune, POST /api/models/load,
//! the model-manager proxy's load guard, the Code role) is first decided by Core over loopback:
//! `POST /internal/model-maintenance/load-refusal` (core model-load-refusal.cjs, node_lease.rs
//! [`super::node_lease::NodeLeases::load_refusal`]). This module is the same decision made here,
//! over a [`LoadFacts`] host, so a front without Core can decide its own loads.
//!
//! **Off by default.** Every front load path asks [`super::Maint::load_decision`] (council p32-1);
//! with the switch [`SWITCH`] unset (anything but exactly `rust`, read once at start by [`Loads`])
//! it calls Core's route exactly as before, reads no budget and records nothing. Switched on, the
//! decision is [`decide`] here, with Core's budget figure and the quarantine the watchdog's
//! acknowledgements fill ([`Loads::acknowledged`]).
//!
//! The answer is a [`Decision`]: `Proceed` (Node's `null`), `Refused(body)` (exactly the body
//! Node's request closure answers its 409 with: `invalid_size`, `inference_budget_pending`,
//! `inference_budget_unloaded`, `autoconfig_impl`, `inference_budget`), or `Thrown` (where
//! `overBudget` itself rejects: core's route answers 503 and the front refuses the load, as
//! [`super::node_lease::LoadDecision::Unavailable`] does).
//!
//! Node's order, step by step:
//! 1. The effective options (`{...defaults, ...options}` of `presets.get(model)`; none when there
//!    are no presets or the read throws) are checked for their size knobs (`invalid_size`).
//! 2. The budget (`Number(budgetGib())`); not above zero: `Proceed`.
//! 3. The preset revision; a read that throws: `inference_budget_pending` "Preset state is unavailable.".
//! 4. The memory safety net's durable fence for this model ([`pending_refusal`]).
//! 5. The in-process quarantine ([`Quarantine`]).
//! 6. The footprint estimate ([`Footprints`], cached per model and preset revision for 60 s; an
//!    unreadable model is cached as "no estimate"); an estimator fault of kind `autoconfig_impl`
//!    refuses, any other fault or no estimate is `Proceed` (the runtime watchdog covers it).
//! 7. Unbounded prompt cache, a total that is not a finite number, or a total over the budget refuse
//!    (`inference_budget`, with the estimate).
//!
//! Named differences (each tested below):
//! - **One preset read.** Node calls `presets.get(model)` up to five times in one decision; the
//!   port reads one [`Profiled`] snapshot, so a file changing in the middle of a decision cannot
//!   mix two revisions. With an unchanged file the answers are the same.
//! - **`unloadedAt` from a string.** A fence whose `at` is a string, array or object goes through
//!   `new Date(...)`'s date parser in Node. The port does not guess: such a fence answers
//!   `inference_budget_pending` at once, before any context sidecar is consulted (council p29
//!   review F2: a stale sidecar must not release it). Where Node's parser gives a date, both refuse
//!   and only the code differs; where it gives none, Node may release on a stale sidecar and the
//!   port still refuses (fails closed). The front's journal writes `at` as a number
//!   (budget_watch/journal.rs), so its own fences never hit this.
//! - **A number past `f64` in a fence file** (`1e400`): `JSON.parse` gives `Infinity`, js-json refuses
//!   the text, so the port reads the file as damaged. A stale payload holding one is released by
//!   Node and refused (pending) by the port: fails closed.
//! - **The footprint cache time.** Node stamps an estimate with `Date.now()` after `await readModel`;
//!   the port stamps it with the decision's clock, read before the listing. An entry expires up to one
//!   listing's duration early (one extra estimate, never a stale one).
//! - **A non-integer context in the message.** `ctx.toLocaleString('en-US')` of a fraction rounds
//!   to three digits; the port writes the JS number text. Estimates give whole contexts.
//! - **A context that is not a number** when the total is finite: Node's `toLocaleString` call on
//!   `null`/`undefined` throws (the decision rejects); the port answers [`Decision::Thrown`] too.

use js_json::{wtf16, JValue};
use server_stats::compose::Read as Read2;
use std::path::Path;

/// The switch [`Loads`] reads at start (exactly `rust`); unset = Core decides every load.
pub const SWITCH: &str = "NOEVIA_RUST_LOAD_REFUSAL";

/// Whether the front decides its loads itself (the value is exactly `rust`).
pub fn selected(value: Option<&str>) -> bool {
    value == Some("rust")
}

/// Node's caps on its two in-process maps (`if (map.size > 64) map.delete(first key)`).
const MAP_CAP: usize = 64;
/// `Date.now() - hit.at < 60000`.
const FOOTPRINT_TTL_MS: f64 = 60_000.0;
/// `new Date(x)`: TimeClip's range.
const MAX_TIME_MS: f64 = 8.64e15;

const PRESET_STATE: &str = "Preset state is unavailable.";
const FENCE_UNLOADED: &str =
    "This model stays unloaded until its settings or inference budget change.";
const FENCE_PENDING: &str = "The memory safety net admission state is unavailable.";

/// One load decision.
#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    /// Node's `null`: the load may go ahead.
    Proceed,
    /// The 409 body Node's request closure answers.
    Refused(JValue),
    /// `overBudget` rejects (core's route answers 503; the front refuses the load).
    Thrown,
}

/// `presets.get(model)` as one snapshot.
#[derive(Debug, Clone, PartialEq)]
pub enum Profiled {
    /// `presets` is null (no preset file configured).
    NoPresets,
    /// `presets.get(model)` throws.
    Thrown,
    /// The profile.
    Profile(Profile),
}

/// The parts of a preset profile the decision reads.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    /// `profile.revision`: the sha-256 hex of the whole preset file, or `null`.
    pub revision: Option<String>,
    /// `profile.defaults` (the global section), in order.
    pub defaults: Vec<(String, String)>,
    /// `profile.options` (the model's own section), in order.
    pub options: Vec<(String, String)>,
}

impl Profile {
    /// `{ ...defaults, ...options }`: a key the options repeat keeps its place and takes the
    /// options' value; new keys follow in the options' order.
    pub fn effective(&self) -> Vec<(String, String)> {
        let mut out = self.defaults.clone();
        for (k, v) in &self.options {
            match out.iter_mut().find(|(have, _)| have == k) {
                Some(slot) => slot.1 = v.clone(),
                None => out.push((k.clone(), v.clone())),
            }
        }
        out
    }
}

/// Why the estimator gave no figure.
#[derive(Debug, Clone, PartialEq)]
pub enum EstimateFault {
    /// `err.code === 'autoconfig_impl'` (the Rust-owned estimator's fail-closed fault), with its
    /// message.
    Impl(String),
    /// Any other throw: no estimate.
    Other,
}

/// What the decision asks its host. Every method is one fact Node reads in `overBudget`.
pub trait LoadFacts {
    /// What `readModel(model)` gives (the GGUF facts and file sizes).
    type Read;
    /// `presets.get(model)`, read once per decision.
    fn profile(&mut self, model: &str) -> Profiled;
    /// `Number(inferenceBudget?.budgetGib?.())` (`NaN` when there is none).
    fn budget_gib(&mut self) -> f64;
    /// The memory safety net's fence directory (`budgetWatchDir`), if any.
    fn watch_dir(&self) -> Option<&Path>;
    /// `autoconfig.modelsPath` is set (a read-only model mount).
    fn models_mount(&self) -> bool;
    /// `readModel(model)`; `None` when it rejects or answers `{error}`.
    fn read_model(&mut self, model: &str) -> Option<Self::Read>;
    /// `estimateFootprint({meta, modelBytes, mmprojBytes, options, model})`.
    fn estimate(
        &mut self,
        read: &Self::Read,
        options: &[(String, String)],
        model: &str,
    ) -> Result<JValue, EstimateFault>;
    /// `Date.now()`.
    fn now_ms(&self) -> f64;
    /// The engine machine's real free memory, for a model whose estimate is `total_gib` (`None`:
    /// not known, or the check is off, or the model fits the cards so there is nothing to ask;
    /// then the check below does not apply). Independent of the budget and of any number an
    /// administrator typed.
    fn machine_ram(&mut self, _total_gib: f64, _kv_in_ram: bool) -> Option<MachineRam> {
        None
    }
    /// The same, read again now (before a refusal: an unload may have freed memory since the cached read).
    fn machine_ram_fresh(&mut self) -> Option<MachineRam> {
        None
    }
    /// The models the engine has loaded or loading (`None`: not known). Asked only when a load
    /// is about to be refused for memory.
    fn residents(&mut self) -> Option<Vec<String>> {
        None
    }
    /// A refusal the shadow mode would have given (numbers and a model id only).
    fn shadow_note(&mut self, _line: &str) {}
    /// The architecture of the model's file when the engine is known not to run it (noevia#3575): the
    /// GGUF header's `general.architecture` against the unsupported set. `None`: it can run, or it
    /// cannot be told (an unreadable header or an unseen file is never a refusal).
    fn unsupported_architecture(&mut self, _model: &str) -> Option<String> {
        None
    }
    /// Whether the preset keeps its KV cache in RAM (`no-kv-offload`, or `kv-offload` false, in its
    /// own section or the global one). The front's preset reader keeps only the options it edits, so
    /// this reads the models file's lines itself. A flag given to the router's command line or
    /// environment is not visible.
    fn kv_in_ram(&mut self, _model: &str) -> bool {
        false
    }
}

/// The engine machine's memory as a load sees it (the model manager's `GET /api/v1/host`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MachineRam {
    /// `MemAvailable` of the machine, GiB.
    pub available_gib: f64,
    /// What a load must leave free (`INFERENCE_RAM_FLOOR_GIB`, default 4).
    pub floor_gib: f64,
    /// All the GPUs' VRAM, GiB: what a model's footprint can hold before it spills into RAM.
    pub vram_gib: f64,
    /// The engine unloads the model it holds when another is asked for (`--models-max 1`,
    /// `INFERENCE_MAX_RESIDENT` 1): what it holds is then free for the new one.
    pub evicts_resident: bool,
    /// The check refuses (`INFERENCE_RAM_CHECK=on`); false: it only logs what it would refuse.
    pub enforce: bool,
}

/// The `reason` of the refusal when a load would not fit the machine's real free memory.
pub const MACHINE_RAM: &str = "machineRam";

/// The real-free-RAM check (#697 was a RAM hang, so the budget number is not the only net): the
/// part of the estimate that cannot sit in VRAM must fit the machine's free RAM, plus `freed_gib`
/// (what the models the engine will unload hold), less the floor. `None` when it fits or the
/// estimate has no finite total. The body is the budget refusal's (`code: inference_budget`)
/// with a fixed `reason` and the numbers.
pub fn machine_ram_refusal(
    model: &str,
    budget_gib: f64,
    machine: &MachineRam,
    est: &JValue,
    freed_gib: f64,
    kv_in_ram: bool,
) -> Option<JValue> {
    let need = ram_part(est, machine.vram_gib, kv_in_ram)?;
    let room = machine.available_gib + freed_gib - machine.floor_gib;
    // A footprint that sits in VRAM needs no RAM: it never refuses, however little RAM is free.
    if need <= 0.0 || need <= room {
        return None;
    }
    let r1 = model_writes::round1;
    let (need, free, floor, freed) = (
        r1(need),
        r1(machine.available_gib),
        r1(machine.floor_gib),
        r1(freed_gib),
    );
    let t = js_json::number_to_string;
    let after = if freed > 0.0 {
        format!(
            ", counting the {} GiB the model it replaces frees,",
            t(freed)
        )
    } else {
        String::new()
    };
    let error = format!(
        "{model} was not loaded: it needs about {} GiB of system memory beyond the graphics memory, but this machine has only {} GiB free{after} and keeps {} GiB spare. Close other programs on the inference machine, pick a smaller quantization, or lower its context or prompt cache.",
        t(need),
        t(free),
        t(floor)
    );
    let mut numbers = vec![
        ("neededGib", JValue::Num(need)),
        ("freeGib", JValue::Num(free)),
        ("floorGib", JValue::Num(floor)),
    ];
    if freed > 0.0 {
        numbers.push(("freedGib", JValue::Num(freed)));
    }
    Some(JValue::obj([
        ("error", JValue::Str(error)),
        ("code", JValue::from("inference_budget")),
        ("reason", JValue::from(MACHINE_RAM)),
        ("budgetGib", JValue::Num(budget_gib)),
        ("estimate", est.clone()),
        ("machine", JValue::obj(numbers)),
    ]))
}

/// Whether a model whose estimate is `total_gib` can need RAM, so the machine must be read: not when
/// it fits the cards' VRAM as last read (`known_vram_gib`) and its KV cache is on the cards; always
/// when its KV cache is in RAM (`kv_in_ram`: a preset with `no-kv-offload` needs that RAM however
/// small the model is), and when the cards are not known yet.
pub fn needs_machine_read(known_vram_gib: Option<f64>, total_gib: f64, kv_in_ram: bool) -> bool {
    kv_in_ram || !known_vram_gib.is_some_and(|vram| total_gib <= vram)
}

/// The memory a model holds in RAM when loaded: the part of its estimate past the cards. A preset
/// with `no-kv-offload` keeps its whole KV cache in RAM whatever the cards hold, so the KV counts
/// as RAM and only the rest of the estimate is weighed against the cards (`kv_in_ram`).
fn ram_part(est: &JValue, vram_gib: f64, kv_in_ram: bool) -> Option<f64> {
    let total = est.get("totalGib").as_num().filter(|n| n.is_finite())?;
    if !kv_in_ram {
        return Some((total - vram_gib).max(0.0));
    }
    let kv = est
        .get("kvGib")
        .as_num()
        .filter(|n| n.is_finite() && *n >= 0.0)
        .unwrap_or(0.0)
        .min(total);
    Some(kv + (total - kv - vram_gib).max(0.0))
}

/// The preset revision a decision was made under (`None`: no presets).
fn revision_of(profiled: &Profiled) -> Option<String> {
    match profiled {
        Profiled::Profile(p) => p.revision.clone(),
        _ => None,
    }
}

/// What the models the engine holds free when it unloads them for `model`: the RAM part of each
/// one's estimate. `None` when one cannot be estimated (the check then does not apply).
fn freed_by_residents<H: LoadFacts, S: StateAccess + ?Sized>(
    host: &mut H,
    state: &mut S,
    residents: &[String],
    model: &str,
    vram_gib: f64,
) -> Option<f64> {
    let mut freed = 0.0;
    for other in residents.iter().filter(|r| r.as_str() != model) {
        let profiled = host.profile(other);
        let est = footprint(host, state, other, &profiled).ok()??;
        freed += ram_part(&est, vram_gib, host.kv_in_ram(other))?;
    }
    Some(freed)
}

/// The machine's verdict on a load the budget allows. Only when a load would be refused does it
/// look further: a model the engine already holds is never refused (its memory is in the reading
/// already), and with one resident model the engine frees what that one holds. Anything unknown
/// (the machine, the resident set, a resident's estimate) lets the load through.
fn machine_verdict<H: LoadFacts, S: StateAccess + ?Sized>(
    host: &mut H,
    state: &mut S,
    model: &str,
    budget_gib: f64,
    est: &JValue,
) -> Decision {
    let now = host.now_ms();
    let profiled = host.profile(model);
    let revision = revision_of(&profiled);
    // A model the engine held a moment ago (under this preset revision) needs no look at the
    // machine or the router at all: its memory is in the reading already, and a chat turn asks for
    // this decision several times.
    if state.with(|s| s.residency.held_recently(model, revision.as_deref(), now)) {
        return Decision::Proceed;
    }
    let Some(total) = est.get("totalGib").as_num().filter(|n| n.is_finite()) else {
        return Decision::Proceed;
    };
    // Whether the KV cache is in RAM is known before the machine is read: a preset that keeps it
    // there is checked even when its estimate fits the cards.
    let kv_in_ram = host.kv_in_ram(model);
    let Some(machine) = host.machine_ram(total, kv_in_ram) else {
        return Decision::Proceed;
    };
    // The engine unloads what it holds for another model: what was remembered as held is stale.
    if machine.evicts_resident {
        state.with(|s| s.residency.forget_others(model));
    }
    if machine_ram_refusal(model, budget_gib, &machine, est, 0.0, kv_in_ram).is_none() {
        return Decision::Proceed;
    }
    // About to refuse. What the engine has loaded settles it first, before anything is read again:
    // a model it already holds is never refused for its own memory (and is remembered for a few
    // seconds), and an unknown set lets the load through.
    let Some(residents) = host.residents() else {
        return Decision::Proceed;
    };
    if residents.iter().any(|r| r == model) {
        state.with(|s| s.residency.mark_held(model, revision.clone(), now));
        return Decision::Proceed;
    }
    // Then the machine again, read now (an unload may have freed memory since the cached reading):
    // a refusal never rests on the cached reading, so a read that fails is unknown, not a refusal.
    let Some(machine) = host.machine_ram_fresh() else {
        return Decision::Proceed;
    };
    if machine_ram_refusal(model, budget_gib, &machine, est, 0.0, kv_in_ram).is_none() {
        return Decision::Proceed;
    }
    let freed = if machine.evicts_resident {
        match freed_by_residents(host, state, &residents, model, machine.vram_gib) {
            Some(freed) => freed,
            None => return Decision::Proceed,
        }
    } else {
        0.0
    };
    match machine_ram_refusal(model, budget_gib, &machine, est, freed, kv_in_ram) {
        None => Decision::Proceed,
        Some(body) if machine.enforce => Decision::Refused(body),
        Some(body) => {
            let n = |k: &str| {
                js_json::number_to_string(body.get("machine").get(k).as_num().unwrap_or(0.0))
            };
            let line = format!(
                "[inference-budget] free-RAM check (shadow): would refuse {model}: needs {} GiB, {} GiB free, {} GiB spare",
                n("neededGib"),
                n("freeGib"),
                n("floorGib")
            );
            // Once per change of the numbers in whole GiB (free memory moves by more than a tenth
            // between reads), not once per decision (several per chat turn).
            let whole = |k: &str| body.get("machine").get(k).as_num().unwrap_or(0.0).round();
            let key = format!(
                "{}|{}|{}",
                whole("neededGib"),
                whole("freeGib"),
                whole("floorGib")
            );
            if state.with(|s| s.residency.shadow_changed(model, &key)) {
                host.shadow_note(&line);
            }
            Decision::Proceed
        }
    }
}

/// llamacpp-manager.cjs `quarantined` (#697): models the runtime watchdog unloaded, with the preset
/// revision and budget they ran under. Insertion order is kept as a JS `Map` keeps it (setting a
/// key that is there keeps its place); above 64 entries the oldest goes.
#[derive(Debug, Default, Clone)]
pub struct Quarantine {
    entries: Vec<(String, Held)>,
}

#[derive(Debug, Clone, PartialEq)]
struct Held {
    revision: Option<String>,
    budget_gib: f64,
    at: f64,
}

impl Quarantine {
    /// `quarantine(model, budgetGib)`; `revision` is `presets.get(model).revision`, `null` when
    /// there are no presets or the read throws.
    pub fn quarantine(&mut self, model: &str, revision: Option<String>, budget_gib: f64, now: f64) {
        let held = Held {
            revision,
            budget_gib,
            at: now,
        };
        match self.entries.iter_mut().find(|(m, _)| m == model) {
            Some(slot) => slot.1 = held,
            None => self.entries.push((model.to_owned(), held)),
        }
        if self.entries.len() > MAP_CAP {
            self.entries.remove(0);
        }
    }

    /// llamacpp-manager.cjs `acknowledgeQuarantine` after Core kept the obligation (not
    /// invalidated): an entry for this exact revision and budget keeps its time; any other (or none)
    /// is replaced by a fresh `quarantine(model, budgetGib)` (`at` = now, as Node's `Date.now()`).
    pub fn acknowledge(
        &mut self,
        model: &str,
        revision: Option<String>,
        budget_gib: f64,
        now: f64,
    ) {
        // `previous.budgetGib !== budgetGib`: a NaN budget is never the same, so it re-quarantines.
        #[allow(clippy::float_cmp)]
        let same = self
            .entries
            .iter()
            .find(|(m, _)| m == model)
            .is_some_and(|(_, h)| h.revision == revision && h.budget_gib == budget_gib);
        if !same {
            self.quarantine(model, revision, budget_gib, now);
        }
    }

    /// `quarantineRefusal(model, budgetGib)`: the refusal while the revision and budget are those
    /// it was unloaded under; a changed one forgets the entry and answers `None`.
    pub fn refusal(
        &mut self,
        model: &str,
        revision: Option<&str>,
        budget_gib: f64,
    ) -> Option<Decision> {
        let i = self.entries.iter().position(|(m, _)| m == model)?;
        let held = self.entries.get(i).map(|(_, h)| h.clone())?;
        // `q.budgetGib !== budgetGib`: NaN is never equal, so a NaN entry is always stale.
        #[allow(clippy::float_cmp)]
        let stale = held.revision.as_deref() != revision || held.budget_gib != budget_gib;
        if stale {
            self.entries.remove(i);
            return None;
        }
        let b = plain(budget_gib);
        let error = format!("{model} was unloaded by the memory safety net because measured inference memory ran more than the allowed margin over the {b} GiB budget. It stays unloaded until its settings or the budget change: lower its context or prompt cache, or raise the budget, in Settings → Models & routing.");
        // `new Date(q.at).toISOString()` (the clock's own figure, always valid in practice).
        let Some(at) = iso_of_ms(held.at) else {
            return Some(Decision::Thrown);
        };
        Some(Decision::Refused(JValue::obj([
            ("error", JValue::Str(error)),
            ("code", JValue::from("inference_budget_unloaded")),
            ("budgetGib", JValue::Num(budget_gib)),
            ("unloadedAt", JValue::Str(at)),
        ])))
    }

    /// How many models are held (tests, status).
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether nothing is held.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// llamacpp-manager.cjs `footprints`: one estimate per model, for its preset revision, for 60 s.
#[derive(Debug, Default, Clone)]
pub struct Footprints {
    entries: Vec<(String, Cached)>,
}

#[derive(Debug, Clone)]
struct Cached {
    revision: Option<String>,
    at: f64,
    value: Option<JValue>,
}

impl Footprints {
    /// The cached estimate for `model` at `revision` younger than 60 s: `Some(value)` (a value of
    /// `None` = cached "no estimate"), `None` = not cached.
    fn hit(&self, model: &str, revision: Option<&str>, now: f64) -> Option<Option<JValue>> {
        let (_, hit) = self.entries.iter().find(|(m, _)| m == model)?;
        (hit.revision.as_deref() == revision && now - hit.at < FOOTPRINT_TTL_MS)
            .then(|| hit.value.clone())
    }

    /// `footprints.set(model, …)` and the 64 cap.
    fn store(&mut self, model: &str, revision: Option<String>, at: f64, value: Option<JValue>) {
        let cached = Cached {
            revision,
            at,
            value,
        };
        match self.entries.iter_mut().find(|(m, _)| m == model) {
            Some(slot) => slot.1 = cached,
            None => self.entries.push((model.to_owned(), cached)),
        }
        if self.entries.len() > MAP_CAP {
            self.entries.remove(0);
        }
    }

    /// How many estimates are cached (tests).
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether nothing is cached.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// `footprint(model)` over a profile already read: `Ok(None)` = no estimate (no presets, no
/// mount, unreadable model), `Err` = the estimator threw (never cached). The state is taken only
/// for the cache look-up and the store, never across the listing and the estimate (noevia#2912:
/// Node awaits `readModel` too, so other decisions run meanwhile; a second decision for the same
/// model may estimate again and the last store wins, as in Node).
fn footprint<H: LoadFacts, S: StateAccess + ?Sized>(
    host: &mut H,
    state: &mut S,
    model: &str,
    profiled: &Profiled,
) -> Result<Option<JValue>, EstimateFault> {
    let profile = match profiled {
        Profiled::NoPresets => return Ok(None),
        _ if !host.models_mount() => return Ok(None),
        Profiled::Thrown => return Ok(None),
        Profiled::Profile(p) => p,
    };
    let now = host.now_ms();
    let revision = profile.revision.as_deref();
    if let Some(hit) = state.with(|s| s.footprints.hit(model, revision, now)) {
        return Ok(hit);
    }
    let value = match host.read_model(model) {
        None => None,
        Some(read) => Some(host.estimate(&read, &profile.effective(), model)?),
    };
    state.with(|s| {
        s.footprints
            .store(model, profile.revision.clone(), now, value.clone())
    });
    Ok(value)
}

/// How a decision reaches the process's [`LoadState`]: a short closure each time, so a lock is
/// never held across the router listing or the estimate. A plain `LoadState` (tests) and a
/// `Mutex` (the front; a poisoned lock keeps its caches, nothing here panics) both do.
pub trait StateAccess {
    fn with<R>(&mut self, f: impl FnOnce(&mut LoadState) -> R) -> R;
}

impl StateAccess for LoadState {
    fn with<R>(&mut self, f: impl FnOnce(&mut LoadState) -> R) -> R {
        f(self)
    }
}

impl StateAccess for &std::sync::Mutex<LoadState> {
    fn with<R>(&mut self, f: impl FnOnce(&mut LoadState) -> R) -> R {
        let mut held = self
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&mut held)
    }
}

/// The decision's in-process state (Node keeps both maps inside `createLlamaCppManager`).
#[derive(Debug, Default, Clone)]
pub struct LoadState {
    pub quarantine: Quarantine,
    pub footprints: Footprints,
    pub residency: Residency,
}

/// A model seen resident is remembered this long (ms): its decisions need no machine read or
/// router listing meanwhile.
const HELD_TTL_MS: f64 = 5_000.0;

/// What the free-RAM check remembers between decisions: which models the engine was seen to hold
/// (under which preset revision, and when), and the last shadow numbers per model (a shadow line is
/// logged only when its numbers change).
#[derive(Debug, Default, Clone)]
pub struct Residency {
    held: Vec<(String, Option<String>, f64)>,
    shadow: Vec<(String, String)>,
}

impl Residency {
    /// The engine was seen to hold `model` under `revision` less than [`HELD_TTL_MS`] ago.
    pub fn held_recently(&self, model: &str, revision: Option<&str>, now: f64) -> bool {
        self.held.iter().any(|(m, rev, at)| {
            m == model && rev.as_deref() == revision && now >= *at && now - *at < HELD_TTL_MS
        })
    }

    /// The engine holds `model` (under `revision`) as of `now`.
    pub fn mark_held(&mut self, model: &str, revision: Option<String>, now: f64) {
        self.held.retain(|(m, _, _)| m != model);
        self.held.push((model.to_owned(), revision, now));
        if self.held.len() > MAP_CAP {
            self.held.remove(0);
        }
    }

    /// `model` was unloaded (or is about to be): it is no longer held.
    pub fn forget(&mut self, model: &str) {
        self.held.retain(|(m, _, _)| m != model);
    }

    /// The engine unloads what it holds for `model`: nothing else is held any more.
    pub fn forget_others(&mut self, model: &str) {
        self.held.retain(|(m, _, _)| m == model);
    }

    /// Whether `key` (the shadow numbers) differs from the last of `model` (and remembers it).
    pub fn shadow_changed(&mut self, model: &str, key: &str) -> bool {
        match self.shadow.iter_mut().find(|(m, _)| m == model) {
            Some((_, last)) if last == key => false,
            Some((_, last)) => {
                *last = key.to_owned();
                true
            }
            None => {
                self.shadow.push((model.to_owned(), key.to_owned()));
                if self.shadow.len() > MAP_CAP {
                    self.shadow.remove(0);
                }
                true
            }
        }
    }
}

/// `overBudget(model)`.
pub fn over_budget<H: LoadFacts, S: StateAccess + ?Sized>(
    host: &mut H,
    state: &mut S,
    model: &str,
) -> Decision {
    let profiled = host.profile(model);
    // noevia#1132: a context or batch size that is not a positive integer never loads.
    if let Profiled::Profile(p) = &profiled {
        if let Some(problem) = super::preset::size_knob_problem(&p.effective()) {
            return Decision::Refused(JValue::obj([
                (
                    "error",
                    JValue::Str(format!("{model} was not loaded: {problem}")),
                ),
                ("code", JValue::from("invalid_size")),
            ]));
        }
    }
    // noevia#3575: a model type the engine cannot run is refused before anything else is asked, and
    // before the router is touched: a load that cannot succeed must not evict the model that works.
    if let Some(arch) = host.unsupported_architecture(model) {
        return Decision::Refused(JValue::obj([
            (
                "error",
                JValue::Str(format!(
                    "{model} was not loaded: its model type ('{arch}') is not supported by the current engine yet. Nothing was changed: the model that is running stays loaded."
                )),
            ),
            ("code", JValue::from(crate::engine_architectures::CODE)),
            ("reason", JValue::from(crate::engine_architectures::REASON)),
            ("architecture", JValue::Str(arch)),
        ]));
    }
    let budget_gib = host.budget_gib();
    // `!(budgetGib > 0)`: NaN, zero and below have no budget.
    if budget_gib.is_nan() || budget_gib <= 0.0 {
        return Decision::Proceed;
    }
    let live_revision = match &profiled {
        Profiled::NoPresets => None,
        Profiled::Thrown => {
            return Decision::Refused(JValue::obj([
                ("error", JValue::from(PRESET_STATE)),
                ("code", JValue::from("inference_budget_pending")),
            ]))
        }
        Profiled::Profile(p) => p.revision.clone(),
    };
    if let Some(body) = pending_refusal(
        host.watch_dir(),
        model,
        live_revision.as_deref(),
        budget_gib,
    ) {
        return Decision::Refused(body);
    }
    if let Some(held) = state.with(|s| {
        s.quarantine
            .refusal(model, live_revision.as_deref(), budget_gib)
    }) {
        return held;
    }
    let est = match footprint(host, state, model, &profiled) {
        Ok(Some(est)) => est,
        Ok(None) | Err(EstimateFault::Other) => return Decision::Proceed,
        Err(EstimateFault::Impl(message)) => {
            return Decision::Refused(JValue::obj([
                (
                    "error",
                    JValue::Str(format!("{model} was not loaded: {message}")),
                ),
                ("code", JValue::from("autoconfig_impl")),
                ("budgetGib", JValue::Num(budget_gib)),
            ]))
        }
    };
    // `if (!est) return null`: an estimate that is not an object-like truthy value.
    if !est.truthy() {
        return Decision::Proceed;
    }
    // The budget's verdict first (unchanged); then the machine's real free memory.
    match estimate_verdict(model, budget_gib, est.clone()) {
        Decision::Proceed => machine_verdict(host, state, model, budget_gib, &est),
        other => other,
    }
}

/// Step 7: the estimate against the budget.
fn estimate_verdict(model: &str, budget_gib: f64, est: JValue) -> Decision {
    let b = plain(budget_gib);
    let refuse = |error: String, est: JValue| {
        Decision::Refused(JValue::obj([
            ("error", JValue::Str(error)),
            ("code", JValue::from("inference_budget")),
            ("budgetGib", JValue::Num(budget_gib)),
            ("estimate", est),
        ]))
    };
    if est.get("cacheRamUnbounded").truthy() {
        let error = format!("{model} has an unbounded prompt cache (cache-ram = -1), so it cannot be loaded within the {b} GiB inference memory budget. Set its prompt cache in Settings → Models & routing.");
        return refuse(error, est);
    }
    let total = est.get("totalGib").as_num().filter(|n| n.is_finite());
    let Some(total) = total else {
        let ctx = match est.get("ctx") {
            JValue::Null => "unbounded".to_owned(),
            other => match interp(other) {
                Some(t) => t,
                None => return Decision::Thrown,
            },
        };
        let error = format!("{model} was not loaded: its memory need cannot be estimated as a finite figure (context {ctx} tokens), so it cannot be checked against the {b} GiB inference memory budget. Set a whole-number context in Settings → Models & routing.");
        return refuse(error, est);
    };
    if total <= budget_gib {
        return Decision::Proceed;
    }
    // `est.ctx.toLocaleString('en-US')`: a number groups its digits; `null`/`undefined` throw.
    let ctx = match est.get("ctx") {
        JValue::Num(n) => super::calibration::grouped(*n),
        JValue::Null | JValue::Undefined => return Decision::Thrown,
        other => match interp(other) {
            Some(t) => t,
            None => return Decision::Thrown,
        },
    };
    let parts =
        ["totalGib", "modelGib", "kvGib", "cacheRamGib", "extraGib"].map(|k| interp(est.get(k)));
    let [Some(t), Some(w), Some(kv), Some(cache), Some(extra)] = parts else {
        return Decision::Thrown;
    };
    let error = format!("{model} needs about {t} GiB to load (weights {w}, context {kv} at {ctx} tokens, prompt cache {cache}, runtime {extra}), above the {b} GiB inference memory budget. Lower its context or prompt cache, use a smaller quantization, or raise the budget in Settings → Models & routing.");
    refuse(error, est)
}

/// budget-watch-pending.cjs `pendingRefusal(dir, model, revision, budgetGib)`: the body of the
/// durable fence the native memory watchdog wrote for `model`, or `None`.
pub fn pending_refusal(
    dir: Option<&Path>,
    model: &str,
    revision: Option<&str>,
    budget_gib: f64,
) -> Option<JValue> {
    let dir = dir?;
    let hash = super::ini::sha(model);
    let context = read_json(&dir.join(format!("{hash}.context")))
        .ok()
        .filter(valid_context);
    let pending = || {
        Some(JValue::obj([
            ("error", JValue::from(FENCE_PENDING)),
            ("code", JValue::from("inference_budget_pending")),
        ]))
    };
    let fence = read_json(&dir.join(format!("{hash}.json")))
        .and_then(|q| fence_body(&q, model, revision, budget_gib));
    match fence {
        Ok(None) => None,
        Ok(Some(body)) => Some(body),
        // A date the port does not parse refuses at once (see the module's named differences).
        Err(Read::Date) => pending(),
        Err(e) => {
            // A renamed damaged payload (or the context-only pre-write after a crash) still
            // fences its own hash; a stale context releases admission at once.
            if context
                .as_ref()
                .is_some_and(|c| stale(c, revision, budget_gib))
            {
                return None;
            }
            if e == Read::Missing {
                match std::fs::read_dir(dir) {
                    Ok(list) => {
                        let fenced = list.filter_map(Result::ok).any(|entry| {
                            let name = entry.file_name();
                            let name = name.to_string_lossy();
                            name == format!("{hash}.context")
                                || name.starts_with(&format!("{hash}.json.damaged-"))
                        });
                        if !fenced {
                            return None;
                        }
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
                    Err(_) => {}
                }
            }
            pending()
        }
    }
}

/// Why a fence file gave no value (`e.code === 'ENOENT'` is the one Node tells apart).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Read {
    Missing,
    Bad,
    /// A valid, current payload whose `at` the port does not parse (a string, array or object).
    Date,
}

/// `JSON.parse(fs.readFileSync(file, 'utf8'))`.
fn read_json(file: &Path) -> Result<JValue, Read> {
    let bytes = match std::fs::read(file) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(Read::Missing),
        Err(_) => return Err(Read::Bad),
    };
    // utf8 decoding replaces bad sequences; a leading BOM is kept (and JSON.parse refuses it).
    let text = String::from_utf8_lossy(&bytes);
    wtf16::parse(&text).map_err(|_| Read::Bad)
}

/// `r === null || (typeof r === 'string' && /^[a-f0-9]{64}$/.test(r))`.
fn valid_revision(r: &JValue) -> bool {
    match r {
        JValue::Null => true,
        JValue::Str(s) => {
            s.len() == 64
                && s.bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        }
        _ => false,
    }
}

/// The context sidecar's shape check.
fn valid_context(c: &JValue) -> bool {
    if !c.truthy() || c.get("revisionKnown").as_bool().is_none() {
        return false;
    }
    if !valid_revision(c.get("revision")) {
        return false;
    }
    match c.get("budgetGib") {
        JValue::Null => true,
        JValue::Num(n) => n.is_finite(),
        _ => false,
    }
}

/// `stale(q)`: the identity it was written under differs from the live one.
#[allow(clippy::float_cmp)]
fn stale(q: &JValue, revision: Option<&str>, budget_gib: f64) -> bool {
    let has_revision = match q {
        JValue::Obj(items) => items.iter().any(|(k, _)| k == "revision"),
        _ => false,
    };
    let live = revision.map_or(JValue::Null, |r| JValue::Str(r.to_owned()));
    let revision_changed = q.get("revisionKnown") != &JValue::Bool(false)
        && has_revision
        && !strict_equal(q.get("revision"), &live);
    let budget_changed = q.get("budgetGib").as_num().is_some_and(|n| n != budget_gib);
    revision_changed || budget_changed
}

/// `a === b` for the values a fence holds.
#[allow(clippy::float_cmp)]
fn strict_equal(a: &JValue, b: &JValue) -> bool {
    match (a, b) {
        (JValue::Num(x), JValue::Num(y)) => x == y,
        (JValue::Str(x), JValue::Str(y)) => x == y,
        (JValue::Bool(x), JValue::Bool(y)) => x == y,
        (JValue::Null, JValue::Null) | (JValue::Undefined, JValue::Undefined) => true,
        // Objects and arrays are equal only to themselves: two parsed values never are.
        _ => false,
    }
}

/// The payload's verdict: `Ok(Some)` = still fenced, `Ok(None)` = stale, `Err` = Node's throw.
fn fence_body(
    q: &JValue,
    model: &str,
    revision: Option<&str>,
    budget_gib: f64,
) -> Result<Option<JValue>, Read> {
    // `q.model` of null/undefined throws a TypeError (not ENOENT).
    if q.is_nullish() {
        return Err(Read::Bad);
    }
    let valid = q.get("model").as_str() == Some(model)
        && valid_revision(q.get("revision"))
        && q.get("budgetGib")
            .as_num()
            .is_some_and(|n| n.is_finite() && n > 0.0);
    if !valid {
        return Err(Read::Bad);
    }
    if stale(q, revision, budget_gib) {
        return Ok(None);
    }
    // `new Date(q.at).toISOString()` throws a RangeError for an invalid date.
    let at = match q.get("at") {
        JValue::Str(_) | JValue::Arr(_) | JValue::Obj(_) => return Err(Read::Date),
        other => date_of(other).ok_or(Read::Bad)?,
    };
    Ok(Some(JValue::obj([
        ("error", JValue::from(FENCE_UNLOADED)),
        ("code", JValue::from("inference_budget_unloaded")),
        ("budgetGib", JValue::Num(budget_gib)),
        ("unloadedAt", JValue::Str(at)),
    ])))
}

/// `new Date(v).toISOString()` for the values a parsed fence can hold, `None` where it throws (or,
/// for a string, where the port does not parse dates: see the module's named differences).
fn date_of(v: &JValue) -> Option<String> {
    match v {
        JValue::Num(n) => iso_of_ms(*n),
        JValue::Null => iso_of_ms(0.0),
        JValue::Bool(b) => iso_of_ms(if *b { 1.0 } else { 0.0 }),
        // undefined -> NaN; a string -> the date parser (not ported); an object/array -> its
        // primitive text through the parser (not ported).
        _ => None,
    }
}

/// `new Date(ms).toISOString()`: TimeClip, then `YYYY-MM-DDTHH:mm:ss.sssZ` (years outside
/// 0..=9999 as a sign and six digits).
pub fn iso_of_ms(ms: f64) -> Option<String> {
    if !ms.is_finite() || ms.abs() > MAX_TIME_MS {
        return None;
    }
    let t = ms.trunc() as i64;
    let day = t.div_euclid(86_400_000);
    let in_day = t.rem_euclid(86_400_000);
    let (y, m, d) = civil_from_days(day);
    let (h, min, s, milli) = (
        in_day / 3_600_000,
        in_day / 60_000 % 60,
        in_day / 1000 % 60,
        in_day % 1000,
    );
    let year = if (0..=9999).contains(&y) {
        format!("{y:04}")
    } else if y < 0 {
        format!("-{:06}", -y)
    } else {
        format!("+{y:06}")
    };
    Some(format!(
        "{year}-{m:02}-{d:02}T{h:02}:{min:02}:{s:02}.{milli:03}Z"
    ))
}

/// Days since 1970-01-01 to a proleptic Gregorian (year, month, day) (H. Hinnant's algorithm).
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// `String(n)` for a number.
fn plain(n: f64) -> String {
    super::calibration::plain(n)
}

/// `${value}` in a template literal; `None` where String() throws.
fn interp(v: &JValue) -> Option<String> {
    match v {
        JValue::Num(n) => Some(plain(*n)),
        other => js_json::to_js_string(other).ok(),
    }
}

// ---- The front's host ----

/// The router's listing, as `readModel` reads it (the bytes the engine answered).
fn listing_of(reply: Result<super::router::RawReply, super::router::Fault>) -> Read2 {
    match reply {
        Ok(r) => match r.bytes {
            Some(bytes) => Read2::Done {
                ok: r.ok,
                body: server_stats::js::body_of(&bytes),
            },
            None => Read2::Done {
                ok: false,
                body: prompt_framing::json::Value::Null,
            },
        },
        Err(_) => Read2::Rejected,
    }
}

/// The ids of the models a router listing says are `loaded` or `loading`; `None` when it is not a
/// listing (or a row is null: the whole listing is then unknown).
fn loaded_ids(bytes: &[u8]) -> Option<Vec<String>> {
    let body: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let rows = body.get("data")?.as_array()?;
    let mut out = Vec::new();
    for row in rows {
        if row.is_null() {
            return None;
        }
        let status = row
            .get("status")
            .and_then(|s| s.get("value"))
            .and_then(serde_json::Value::as_str);
        if matches!(status, Some("loaded" | "loading")) {
            out.push(row.get("id")?.as_str()?.to_owned());
        }
    }
    Some(out)
}

/// [`LoadFacts`] over what the front has: its own preset file (`LLAMACPP_PRESET_PATH`, read once
/// per decision), the fence directory its memory watchdog writes (`<UI_DATA_DIR>/budget-watch-
/// <suffix>`, core index.cjs `budgetWatchDir`), the router's listing (asked for only when an
/// estimate is needed, as `readModel` does) and crates/llamacpp-autoconfig's strict estimate
/// (operation 3, `estimateFootprint`). Runs on a blocking thread: the listing is awaited with the
/// runtime's handle.
pub struct FrontFacts<L: FnMut() -> Read2> {
    sizing: std::sync::Arc<crate::model_sizing::Sizing>,
    presets: Option<Result<crate::model_sizing::Presets, crate::model_sizing::Thrown>>,
    budget_gib: f64,
    dir: Option<std::path::PathBuf>,
    listing: L,
    now: f64,
    /// The budget reader (it reads the engine machine) and the runtime to wait for it on.
    machine: Option<(
        std::sync::Arc<crate::inference_budget::Reader>,
        tokio::runtime::Handle,
    )>,
    /// The router's loaded or loading models (asked for only when a load is about to be refused).
    residents: Option<Box<dyn FnMut() -> Option<Vec<String>>>>,
    /// The model architectures the engine cannot run.
    architectures: Option<std::sync::Arc<crate::engine_architectures::Verdicts>>,
}

impl<L: FnMut() -> Read2> FrontFacts<L> {
    /// The facts for one decision. `presets` is the file read now (`None`: no preset path).
    pub fn new(
        sizing: std::sync::Arc<crate::model_sizing::Sizing>,
        budget_gib: f64,
        dir: Option<std::path::PathBuf>,
        listing: L,
        now: f64,
    ) -> Self {
        let presets = sizing.presets_path().map(crate::model_sizing::read_presets);
        FrontFacts {
            sizing,
            presets,
            budget_gib,
            dir,
            listing,
            now,
            machine: None,
            residents: None,
            architectures: None,
        }
    }

    /// The verdicts on the architectures the engine cannot run.
    pub fn with_architectures(
        mut self,
        verdicts: std::sync::Arc<crate::engine_architectures::Verdicts>,
    ) -> Self {
        self.architectures = Some(verdicts);
        self
    }

    /// The engine machine's free memory is read through `reader` (lazily: only for a model whose
    /// estimate is past the cards, and only when `INFERENCE_RAM_CHECK` is not off), and the
    /// engine's loaded models through `residents`.
    pub fn with_machine(
        mut self,
        reader: Option<(
            std::sync::Arc<crate::inference_budget::Reader>,
            tokio::runtime::Handle,
        )>,
        residents: Option<Box<dyn FnMut() -> Option<Vec<String>>>>,
    ) -> Self {
        self.machine = reader;
        self.residents = residents;
        self
    }
}

fn owned(opts: &[(&'static str, String)]) -> Vec<(String, String)> {
    opts.iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect()
}

impl<L: FnMut() -> Read2> LoadFacts for FrontFacts<L> {
    /// `"meta":…,"modelBytes":…,"mmprojBytes":…`, the estimate's leading members.
    type Read = String;
    fn profile(&mut self, model: &str) -> Profiled {
        match &self.presets {
            None => Profiled::NoPresets,
            Some(Err(_)) => Profiled::Thrown,
            Some(Ok(p)) => Profiled::Profile(Profile {
                revision: Some(p.revision.clone()),
                defaults: p.span("*").map(|(_, _, o)| owned(o)).unwrap_or_default(),
                options: p.span(model).map(|(_, _, o)| owned(o)).unwrap_or_default(),
            }),
        }
    }
    fn budget_gib(&mut self) -> f64 {
        self.budget_gib
    }
    fn watch_dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }
    fn models_mount(&self) -> bool {
        self.sizing.has_models_mount()
    }
    fn read_model(&mut self, model: &str) -> Option<String> {
        let listing = (self.listing)();
        self.sizing.read_facts(model, &listing)
    }
    fn estimate(
        &mut self,
        read: &String,
        options: &[(String, String)],
        model: &str,
    ) -> Result<JValue, EstimateFault> {
        let opts = JValue::Obj(
            options
                .iter()
                .map(|(k, v)| (k.clone(), JValue::Str(v.clone())))
                .collect(),
        );
        let (Some(opts), Some(name)) = (
            wtf16::stringify(&opts),
            wtf16::stringify(&JValue::from(model)),
        ) else {
            return Err(EstimateFault::Other);
        };
        let args = format!("{{{read},\"options\":{opts},\"model\":{name}}}");
        crate::model_sizing::strict(3, &args)
            .and_then(|t| wtf16::parse(&t).ok())
            .ok_or_else(|| EstimateFault::Impl(super::preset::impl_error("load footprint")))
    }
    fn now_ms(&self) -> f64 {
        self.now
    }
    fn machine_ram(&mut self, total_gib: f64, kv_in_ram: bool) -> Option<MachineRam> {
        let (reader, rt) = self.machine.as_ref()?;
        if reader.ram_check() == crate::inference_budget::RamCheck::Off {
            return None;
        }
        // A model that fits the cards, with its KV on them, needs no RAM: no read of the machine
        // on the hot path.
        if !needs_machine_read(reader.known_vram_gib(), total_gib, kv_in_ram) {
            return None;
        }
        rt.block_on(reader.machine_ram())
    }
    fn machine_ram_fresh(&mut self) -> Option<MachineRam> {
        let (reader, rt) = self.machine.as_ref()?;
        rt.block_on(reader.machine_ram_fresh())
    }
    fn residents(&mut self) -> Option<Vec<String>> {
        self.residents.as_mut()?()
    }
    fn shadow_note(&mut self, line: &str) {
        eprintln!("{line}");
    }
    fn unsupported_architecture(&mut self, model: &str) -> Option<String> {
        let verdicts = self.architectures.as_ref()?;
        let Some(Ok(presets)) = &self.presets else {
            return None;
        };
        let (preset_model, _) = presets.files(model);
        let (path, _) = self.sizing.local_file_path(&preset_model?)?;
        // The header's first key, a few hundred bytes, cached on the file's stamp.
        let arch = crate::model_files_fit::architecture_of_file(&path)?;
        crate::model_files_fit::seed_architecture(model, &arch);
        verdicts.unsupported(&arch).then_some(arch)
    }
    fn kv_in_ram(&mut self, model: &str) -> bool {
        match &self.presets {
            Some(Ok(p)) => p.kv_in_ram(model),
            _ => false,
        }
    }
}

/// The front's own load decision (what `NOEVIA_RUST_LOAD_REFUSAL=rust` will answer in place of
/// [`super::node_lease::NodeLeases::load_refusal`]). `budget_gib` is the inference budget the
/// caller read; `None` (it could not be read) refuses, as the preset save does with no budget:
/// a named difference (Core always has one). `state` is the process's quarantine and footprint
/// cache. A decision that throws is `Unavailable`, as core's route answers 503.
/// `hold` is the caller's maintenance hold token, sent with the router listing as Node's request
/// closure sends its hold headers (council p29 review F3); `None` for an unheld caller.
pub async fn decide(
    maint: &super::Maint,
    state: std::sync::Arc<std::sync::Mutex<LoadState>>,
    model: &str,
    budget_gib: Option<f64>,
    hold: Option<&str>,
) -> super::node_lease::LoadDecision {
    use super::node_lease::LoadDecision;
    let Some(budget_gib) = budget_gib else {
        return LoadDecision::Unavailable;
    };
    let sizing = std::sync::Arc::clone(&maint.sizing);
    let dir = maint
        .data_dir
        .as_ref()
        .map(|d| d.join(format!("budget-watch-{}", maint.suffix)));
    let router = maint.router.clone();
    let rt = tokio::runtime::Handle::current();
    let model = model.to_owned();
    let hold = hold.map(str::to_owned);
    let reader = maint
        .inference_budget
        .as_ref()
        .map(|(_, reader)| std::sync::Arc::clone(reader));
    let architectures = std::sync::Arc::clone(&maint.architectures);
    maint.watch_architecture_build();
    let decided = tokio::task::spawn_blocking(move || {
        let rt2 = rt.clone();
        let (router2, hold2) = (router.clone(), hold.clone());
        let listing = move || match &router {
            Some(r) => listing_of(rt.block_on(r.models_raw(hold.as_deref()))),
            None => Read2::Rejected,
        };
        // The engine's loaded or loading models, read only when a load is about to be refused.
        let residents: Box<dyn FnMut() -> Option<Vec<String>>> = Box::new(move || {
            let raw = rt2
                .block_on(router2.as_ref()?.models_raw(hold2.as_deref()))
                .ok()?;
            loaded_ids(&raw.bytes?)
        });
        let machine = reader.map(|r| (r, tokio::runtime::Handle::current()));
        let mut facts = FrontFacts::new(sizing, budget_gib, dir, listing, now_ms())
            .with_machine(machine, Some(residents))
            .with_architectures(architectures);
        // noevia#2912: the lock is taken per look-up, never across the listing.
        over_budget(&mut facts, &mut &*state, &model)
    })
    .await;
    match decided {
        Ok(Decision::Proceed) => LoadDecision::Proceed,
        Ok(Decision::Refused(body)) => wtf16::stringify(&body)
            .and_then(|t| serde_json::from_str(&t).ok())
            .map_or(LoadDecision::Unavailable, LoadDecision::Refused),
        Ok(Decision::Thrown) | Err(_) => LoadDecision::Unavailable,
    }
}

/// The front's load decisions (council p32-1, the wiring step of noevia#2908/#2912): which side
/// decides, read once at start from [`SWITCH`]; the process's [`LoadState`]; and where the budget
/// is read. Unset (today), every load is decided by Core over loopback exactly as before and this
/// holds no bridge and records nothing.
///
/// With `NOEVIA_RUST_LOAD_REFUSAL=rust` the decision is [`decide`], here; the budget is still Core's
/// figure (`/internal/model-manager/budget-watch-facts` `want: budget`, the watchdog's own source),
/// until a native budget source replaces it (council p24-4). Named difference: Core unreachable for
/// the budget refuses the load as unchecked (503), as Core unreachable for the whole decision does
/// today; Node in-process always has its budget.
///
/// The quarantine is filled where Node's is: when the memory watchdog's unload obligation is
/// acknowledged (core `acknowledgeQuarantine`, budget_watch.rs `NativeIo::acknowledge`), Core
/// having kept it (not invalidated). The durable fence (`pending_refusal`) is read first in any
/// case, so a restart that forgets the in-memory entry still refuses.
/// noevia#3305: logged once at start when this front decides its loads.
pub const BOOT_LINE: &str =
    "[models] load refusal decisions are served by this server (NOEVIA_RUST_LOAD_REFUSAL=rust)";
/// noevia#3305: logged once at start when the switch is set but not to exactly `rust` (the value is
/// not repeated).
pub const IGNORED_LINE: &str =
    "[models] NOEVIA_RUST_LOAD_REFUSAL ignored: set, but not exactly `rust`; Core decides every load";

pub struct Loads {
    rust: bool,
    /// The switch was set to something other than exactly `rust` (Core still decides).
    ignored: bool,
    /// noevia#3305: the first decision made here was logged.
    first_logged: std::sync::atomic::AtomicBool,
    state: std::sync::Arc<std::sync::Mutex<LoadState>>,
    budget: Option<super::budget_watch::NodeBridge>,
}

impl std::fmt::Debug for Loads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Loads")
            .field("rust", &self.rust)
            .field("ignored", &self.ignored)
            .field("budget", &self.budget)
            .finish_non_exhaustive()
    }
}

impl super::Maint {
    /// A learned unsupported-architecture verdict is checked against the engine build in the
    /// background (never waited for), so a verdict that outlived an engine update clears itself. A
    /// lookup when there is nothing to do; called by the decision, the load route and the list.
    pub(crate) fn watch_architecture_build(&self) {
        if self.architectures.build_check_due() {
            let verdicts = std::sync::Arc::clone(&self.architectures);
            tokio::spawn(async move { verdicts.refresh_build().await });
        }
    }
}

impl Loads {
    /// The front unloaded (or is unloading) `model`: the free-RAM check no longer takes it as held.
    pub fn forget_held(&self, model: &str) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.residency.forget(model);
    }

    /// The switch and, only when it is on, the budget bridge (the same loopback and per-start
    /// secret as the watchdog's).
    pub fn from_lookup(get: &impl Fn(&str) -> Option<String>) -> Result<Loads, String> {
        let raw = get(SWITCH);
        let rust = selected(raw.as_deref());
        let ignored = !rust && raw.as_deref().is_some_and(|v| !v.is_empty());
        let budget = if rust {
            Some(super::budget_watch::NodeBridge::new(
                get("NOEVIA_LEGACY_UPSTREAM")
                    .filter(|v| !v.is_empty())
                    .as_deref(),
                get("NOEVIA_PROJECT_STORE_TOKEN").as_deref(),
            )?)
        } else {
            None
        };
        Ok(Loads {
            rust,
            ignored,
            first_logged: std::sync::atomic::AtomicBool::new(false),
            state: std::sync::Arc::default(),
            budget,
        })
    }

    /// Whether this front decides its own loads.
    pub fn rust(&self) -> bool {
        self.rust
    }

    /// noevia#3305: the boot line naming who decides loads, when the switch is set (no values, no
    /// secrets); `None` when it is unset or empty (Core decides, as before, and nothing is logged).
    pub fn boot_note(&self) -> Option<&'static str> {
        if self.rust {
            Some(BOOT_LINE)
        } else if self.ignored {
            Some(IGNORED_LINE)
        } else {
            None
        }
    }

    /// noevia#3305: the line for the first decision this front makes itself, once per process (the
    /// outcome only: no model, no id, no budget).
    fn first_decision_line(&self, decision: &super::node_lease::LoadDecision) -> Option<String> {
        use super::node_lease::LoadDecision;
        if !self.rust
            || self
                .first_logged
                .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            return None;
        }
        let outcome = match decision {
            LoadDecision::Proceed => "allowed",
            LoadDecision::Refused(_) => "refused",
            LoadDecision::Unavailable => "unavailable",
        };
        Some(format!(
            "[models] load refusal: first decision made by this server ({outcome})"
        ))
    }

    /// The watchdog's unload obligation for `model` was kept by Core: hold it here too (only when
    /// this front decides; unset, nothing is recorded).
    pub fn acknowledged(&self, model: &str, revision: Option<String>, budget_gib: f64) {
        if !self.rust {
            return;
        }
        let now = now_ms();
        let mut state: &std::sync::Mutex<LoadState> = &self.state;
        state.with(|s| s.quarantine.acknowledge(model, revision, budget_gib, now));
    }

    /// The process's state (tests, status).
    pub fn state(&self) -> &std::sync::Mutex<LoadState> {
        &self.state
    }
}

impl super::Maint {
    /// The decision every front load path asks for before it loads `model` (calibration, auto-tune,
    /// POST /api/models/load, the model-manager proxy's guard, the Code role): Core's
    /// ([`super::node_lease::NodeLeases::load_refusal`]) unless [`Loads::rust`], then [`decide`]
    /// with Core's budget. `hold` is the caller's gate hold token, sent with the router listing.
    pub async fn load_decision(
        &self,
        model: &str,
        hold: Option<&str>,
    ) -> super::node_lease::LoadDecision {
        if !self.loads.rust {
            return self.node.load_refusal(model).await;
        }
        let budget = if let Some((crate::inference_budget::Mode::Native, reader)) =
            self.inference_budget.as_ref()
        {
            reader.budget_gib().await
        } else {
            match &self.loads.budget {
                Some(bridge) => bridge.budget().await,
                None => None,
            }
        };
        let decision = decide(
            self,
            std::sync::Arc::clone(&self.loads.state),
            model,
            budget,
            hold,
        )
        .await;
        if let Some(line) = self.loads.first_decision_line(&decision) {
            eprintln!("{line}");
        }
        decision
    }

    /// noevia#3305: prints who decides this front's loads, once at boot (nothing when unset).
    pub fn announce_loads(&self) {
        if let Some(line) = self.loads.boot_note() {
            eprintln!("{line}");
        }
    }
}

/// `Date.now()`.
fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_millis() as f64)
}

#[cfg(test)]
#[path = "load_refusal_tests.rs"]
mod tests;
