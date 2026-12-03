//! The closed slot set (plan §1.2), the stored record (§1.3), its file form and the patch a write
//! carries (§1.5).

use crate::error::SlotError;
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// The stored file's name in the data directory (instance-wide).
pub const FILE: &str = "provider-slots.json";
/// The file format version.
pub const VERSION: u64 = 1;
/// The largest write body (§1.5 `body_too_large`).
pub const BODY_LIMIT: usize = 64 * 1024;
/// An `overflowOrder` entry naming a cloud provider row: `cloud:<providerId>`.
pub const CLOUD_PREFIX: &str = "cloud:";
/// Provider and model ids are opaque strings of at most this many characters.
pub const ID_MAX: usize = 200;
/// Provider ids no slot may bind to (noevia-rs#884 R8): `/api/providers/slots` is this module's
/// route, so a registry row called `slots` could never be edited or removed over HTTP. Generated
/// ids are `prov-...`; only a hand-edited row could carry one of these.
pub const RESERVED_PROVIDER_IDS: [&str; 1] = ["slots"];

/// Whether `id` is a reserved provider id.
pub fn reserved_provider(id: &str) -> bool {
    RESERVED_PROVIDER_IDS.contains(&id)
}

pub(crate) const DEFAULT_TTL: i64 = 600;
pub(crate) const DEFAULT_SWAP_WAIT_MS: i64 = 20_000;

/// One of the nine abstract slots. The order of the variants is the listing order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Slot {
    SystemOne,
    Retrieval,
    FastWorker,
    CodeRag,
    Creative,
    SotaLocal,
    ImageGen,
    Design3d,
    CloudFrontier,
}

/// Every slot, in listing order.
pub const SLOTS: [Slot; 9] = [
    Slot::SystemOne,
    Slot::Retrieval,
    Slot::FastWorker,
    Slot::CodeRag,
    Slot::Creative,
    Slot::SotaLocal,
    Slot::ImageGen,
    Slot::Design3d,
    Slot::CloudFrontier,
];

/// What kind of model a slot takes (from server metadata only).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// `chat` or `vision`.
    Chat,
    /// `chat`, `vision` or `decision` (system_one classifies and routes).
    Decision,
    /// `embedding` or `reranker`.
    Retrieval,
    /// An image model (`image`).
    Image,
    /// A 3D model (`3d`).
    ThreeD,
}

impl Need {
    /// Whether a model of `kind` (server metadata) fits.
    pub fn accepts(self, kind: &str) -> bool {
        match self {
            Need::Chat => matches!(kind, "chat" | "vision"),
            Need::Decision => matches!(kind, "chat" | "vision" | "decision"),
            Need::Retrieval => matches!(kind, "embedding" | "reranker"),
            Need::Image => kind == "image",
            Need::ThreeD => kind == "3d",
        }
    }
}

impl Slot {
    pub const fn as_str(self) -> &'static str {
        match self {
            Slot::SystemOne => "system_one",
            Slot::Retrieval => "retrieval",
            Slot::FastWorker => "fast_worker",
            Slot::CodeRag => "code_rag",
            Slot::Creative => "creative",
            Slot::SotaLocal => "sota_local",
            Slot::ImageGen => "image_gen",
            Slot::Design3d => "design_3d",
            Slot::CloudFrontier => "cloud_frontier",
        }
    }

    pub fn parse(s: &str) -> Option<Slot> {
        SLOTS.iter().copied().find(|slot| slot.as_str() == s)
    }

    /// The residencies the slot may take (§1.2).
    pub const fn residencies(self) -> &'static [Residency] {
        match self {
            Slot::SystemOne | Slot::Retrieval | Slot::FastWorker | Slot::CodeRag => {
                &[Residency::Resident]
            }
            Slot::Creative | Slot::SotaLocal | Slot::CloudFrontier => &[Residency::OnDemand],
            Slot::ImageGen | Slot::Design3d => &[Residency::JobOnly],
        }
    }

    /// The device pins the slot may take (§1.2).
    pub const fn pins(self) -> &'static [Lane] {
        match self {
            Slot::SystemOne => &[Lane::Npu, Lane::Cpu, Lane::Gpu1],
            Slot::Retrieval => &[Lane::Cpu, Lane::Npu, Lane::Gpu1],
            Slot::FastWorker => &[Lane::Gpu1, Lane::Gpu0],
            Slot::CodeRag => &[Lane::Gpu0, Lane::Gpu1],
            Slot::Creative => &[Lane::Gpu0, Lane::Gpu1, Lane::Cloud],
            Slot::SotaLocal => &[Lane::Both, Lane::Gpu0],
            Slot::ImageGen | Slot::Design3d => &[Lane::Gpu1, Lane::Gpu0, Lane::Cloud],
            Slot::CloudFrontier => &[Lane::Cloud],
        }
    }

    /// Whether `plannerDelegateSlot` is allowed on this slot (§1.5 `delegate_invalid`).
    pub const fn may_delegate(self) -> bool {
        matches!(self, Slot::SotaLocal | Slot::CloudFrontier | Slot::Creative)
    }

    pub const fn needs(self) -> Need {
        match self {
            Slot::SystemOne => Need::Decision,
            Slot::Retrieval => Need::Retrieval,
            Slot::ImageGen => Need::Image,
            Slot::Design3d => Need::ThreeD,
            _ => Need::Chat,
        }
    }

    /// The seed policy (§1.2 "Default policy").
    pub fn default_policy(self) -> Policy {
        let (residency, device_pin, complexity, overflow, delegate): (_, _, _, &[&str], _) =
            match self {
                Slot::SystemOne => (Residency::Resident, Lane::Npu, 0, &[], None),
                Slot::Retrieval => (Residency::Resident, Lane::Cpu, 0, &[], None),
                Slot::FastWorker => (Residency::Resident, Lane::Gpu1, 0, &[], None),
                Slot::CodeRag => (Residency::Resident, Lane::Gpu0, 0, &["fast_worker"], None),
                Slot::Creative => (Residency::OnDemand, Lane::Gpu1, 40, &["fast_worker"], None),
                Slot::SotaLocal => (
                    Residency::OnDemand,
                    Lane::Both,
                    70,
                    &["fast_worker"],
                    Some("fast_worker"),
                ),
                Slot::ImageGen | Slot::Design3d => (Residency::JobOnly, Lane::Gpu1, 0, &[], None),
                Slot::CloudFrontier => (
                    Residency::OnDemand,
                    Lane::Cloud,
                    0,
                    &["fast_worker"],
                    Some("fast_worker"),
                ),
            };
        Policy {
            residency,
            device_pin,
            min_complexity_threshold: complexity,
            min_prompt_tokens: 0,
            idle_ttl_seconds: (residency != Residency::Resident).then_some(DEFAULT_TTL),
            overflow_order: overflow.iter().map(|s| (*s).to_owned()).collect(),
            planner_delegate_slot: delegate.map(str::to_owned),
            allow_user_override: true,
            max_swap_wait_ms: DEFAULT_SWAP_WAIT_MS,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Residency {
    Resident,
    OnDemand,
    JobOnly,
}

impl Residency {
    pub const fn as_str(self) -> &'static str {
        match self {
            Residency::Resident => "resident",
            Residency::OnDemand => "on_demand",
            Residency::JobOnly => "job_only",
        }
    }
    pub fn parse(s: &str) -> Option<Residency> {
        [Residency::Resident, Residency::OnDemand, Residency::JobOnly]
            .into_iter()
            .find(|r| r.as_str() == s)
    }
}

/// An abstract lane id. Which render node, link or port a lane is lives only in engine data.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Lane {
    Gpu0,
    Gpu1,
    Both,
    Npu,
    Cpu,
    Cloud,
}

impl Lane {
    pub const fn as_str(self) -> &'static str {
        match self {
            Lane::Gpu0 => "gpu0",
            Lane::Gpu1 => "gpu1",
            Lane::Both => "both",
            Lane::Npu => "npu",
            Lane::Cpu => "cpu",
            Lane::Cloud => "cloud",
        }
    }
    pub fn parse(s: &str) -> Option<Lane> {
        [
            Lane::Gpu0,
            Lane::Gpu1,
            Lane::Both,
            Lane::Npu,
            Lane::Cpu,
            Lane::Cloud,
        ]
        .into_iter()
        .find(|l| l.as_str() == s)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Policy {
    pub residency: Residency,
    pub device_pin: Lane,
    pub min_complexity_threshold: i64,
    pub min_prompt_tokens: i64,
    pub idle_ttl_seconds: Option<i64>,
    pub overflow_order: Vec<String>,
    pub planner_delegate_slot: Option<String>,
    pub allow_user_override: bool,
    pub max_swap_wait_ms: i64,
}

impl Policy {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("residency".into(), self.residency.as_str().into());
        m.insert("devicePin".into(), self.device_pin.as_str().into());
        m.insert(
            "minComplexityThreshold".into(),
            self.min_complexity_threshold.into(),
        );
        m.insert("minPromptTokens".into(), self.min_prompt_tokens.into());
        m.insert(
            "idleTtlSeconds".into(),
            self.idle_ttl_seconds.map_or(Value::Null, Value::from),
        );
        m.insert(
            "overflowOrder".into(),
            Value::Array(
                self.overflow_order
                    .iter()
                    .map(|s| Value::from(s.as_str()))
                    .collect(),
            ),
        );
        m.insert(
            "plannerDelegateSlot".into(),
            self.planner_delegate_slot
                .as_deref()
                .map_or(Value::Null, Value::from),
        );
        m.insert("allowUserOverride".into(), self.allow_user_override.into());
        m.insert("maxSwapWaitMs".into(), self.max_swap_wait_ms.into());
        Value::Object(m)
    }
}

/// One slot's configuration. `provider_id`/`model_id` are both set or both unset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub enabled: bool,
    pub provider_id: Option<String>,
    pub model_id: Option<String>,
    /// The account a private provider row belongs to (noevia-rs#884 R4): set by the write that
    /// binds the slot to a row private to the writing administrator, `None` for the default or a
    /// shared row. Never taken from a request body.
    pub provider_owner: Option<String>,
    pub policy: Policy,
}

impl Record {
    /// An unset slot with its seed policy.
    pub fn unset(slot: Slot) -> Record {
        Record {
            enabled: false,
            provider_id: None,
            model_id: None,
            provider_owner: None,
            policy: slot.default_policy(),
        }
    }

    pub fn is_unset(&self) -> bool {
        self.provider_id.is_none() && self.model_id.is_none()
    }

    fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("enabled".into(), self.enabled.into());
        m.insert(
            "providerId".into(),
            self.provider_id.as_deref().map_or(Value::Null, Value::from),
        );
        m.insert(
            "modelId".into(),
            self.model_id.as_deref().map_or(Value::Null, Value::from),
        );
        if let Some(owner) = &self.provider_owner {
            m.insert(OWNER_KEY.into(), owner.as_str().into());
        }
        m.insert("policy".into(), self.policy.to_json());
        Value::Object(m)
    }
}

/// The stored record's private-provider owner (file only; a request body never carries it).
const OWNER_KEY: &str = "providerOwner";

/// A stored file that is not the format this writes (never overwritten except by a confirmed reset).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Damaged;

/// The stored file. An absent file is [`Stored::default`]: generation 0, every slot seeded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stored {
    pub generation: u64,
    pub updated_at: u64,
    pub updated_by: Option<String>,
    pub slots: BTreeMap<Slot, Record>,
}

impl Stored {
    /// Reads the file's text; `Err` when it is damaged (not the format this writes).
    pub fn parse(text: &str) -> Result<Stored, Damaged> {
        let doc: Value = serde_json::from_str(text).map_err(|_| Damaged)?;
        let obj = doc.as_object().ok_or(Damaged)?;
        if obj.get("version").and_then(Value::as_u64) != Some(VERSION) {
            return Err(Damaged);
        }
        let generation = obj
            .get("generation")
            .and_then(Value::as_u64)
            .ok_or(Damaged)?;
        let updated_at = match obj.get("updatedAt") {
            None | Some(Value::Null) => 0,
            Some(v) => v.as_u64().ok_or(Damaged)?,
        };
        let updated_by = match obj.get("updatedBy") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(_) => return Err(Damaged),
        };
        let mut slots = BTreeMap::new();
        match obj.get("slots") {
            None => {}
            Some(Value::Object(map)) => {
                for (key, value) in map {
                    // A slot this build does not know is ignored, never an error.
                    let Some(slot) = Slot::parse(key) else {
                        continue;
                    };
                    let mut value = value.as_object().ok_or(Damaged)?.clone();
                    let owner = match value.remove(OWNER_KEY) {
                        None | Some(Value::Null) => None,
                        Some(Value::String(s)) => Some(s),
                        Some(_) => return Err(Damaged),
                    };
                    let patch =
                        Patch::parse(slot, &Value::Object(value), false).map_err(|_| Damaged)?;
                    let mut record = Record::unset(slot);
                    patch.apply_to(&mut record);
                    record.provider_owner = owner.filter(|_| !record.is_unset());
                    slots.insert(slot, record);
                }
            }
            Some(_) => return Err(Damaged),
        }
        Ok(Stored {
            generation,
            updated_at,
            updated_by,
            slots,
        })
    }

    /// The file's JSON (pretty-printed by the caller).
    pub fn to_json(&self) -> Value {
        let mut slots = Map::new();
        for (slot, record) in &self.slots {
            slots.insert(slot.as_str().into(), record.to_json());
        }
        let mut m = Map::new();
        m.insert("version".into(), VERSION.into());
        m.insert("generation".into(), self.generation.into());
        m.insert("updatedAt".into(), self.updated_at.into());
        m.insert(
            "updatedBy".into(),
            self.updated_by.as_deref().map_or(Value::Null, Value::from),
        );
        m.insert("slots".into(), Value::Object(slots));
        Value::Object(m)
    }
}

/// A write's change to one slot: omitted keeps, `Some(None)` clears (§1.5 `SlotPatch`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Patch {
    pub enabled: Option<bool>,
    pub provider_id: Option<Option<String>>,
    pub model_id: Option<Option<String>>,
    pub residency: Option<Residency>,
    pub device_pin: Option<Lane>,
    pub min_complexity_threshold: Option<i64>,
    pub min_prompt_tokens: Option<i64>,
    pub idle_ttl_seconds: Option<Option<i64>>,
    pub overflow_order: Option<Vec<String>>,
    pub planner_delegate_slot: Option<Option<String>>,
    pub allow_user_override: Option<bool>,
    pub max_swap_wait_ms: Option<i64>,
}

/// A JSON integer (an integral float such as `5.0` included).
fn integer(v: &Value) -> Option<i64> {
    if let Some(n) = v.as_i64() {
        return Some(n);
    }
    let f = v.as_f64()?;
    (f.is_finite() && f.fract() == 0.0 && f.abs() < 9.0e15).then_some(f as i64)
}

/// An opaque id: a non-empty string of at most [`ID_MAX`] characters without control characters.
fn opaque_id(s: &str) -> Option<String> {
    let ok = !s.is_empty() && s.chars().count() <= ID_MAX && !s.chars().any(char::is_control);
    ok.then(|| s.to_owned())
}

impl Patch {
    /// Parses one slot's patch. `skip_generation` ignores a top-level `generation` key (the
    /// single-slot body carries it beside the patch). Type errors carry the field's own code.
    pub fn parse(slot: Slot, value: &Value, skip_generation: bool) -> Result<Patch, SlotError> {
        let s = slot.as_str();
        let obj = value
            .as_object()
            .ok_or_else(|| SlotError::invalid_body("slot patch must be an object").at(s, ""))?;
        let mut p = Patch::default();
        for (key, v) in obj {
            match key.as_str() {
                "generation" if skip_generation => {}
                "enabled" => {
                    p.enabled = Some(v.as_bool().ok_or_else(|| {
                        SlotError::invalid_body("enabled must be true or false").at(s, "enabled")
                    })?);
                }
                "providerId" => {
                    p.provider_id = Some(match v {
                        Value::Null => None,
                        Value::String(id) => Some(opaque_id(id.trim()).ok_or_else(|| {
                            SlotError::new("unknown_provider", "no such provider")
                                .at(s, "providerId")
                        })?),
                        _ => {
                            return Err(SlotError::new("unknown_provider", "no such provider")
                                .at(s, "providerId"))
                        }
                    });
                }
                "modelId" => {
                    p.model_id = Some(match v {
                        Value::Null => None,
                        Value::String(id) => Some(opaque_id(id).ok_or_else(|| {
                            SlotError::new("model_missing", "model is not served").at(s, "modelId")
                        })?),
                        _ => {
                            return Err(SlotError::new("model_missing", "model is not served")
                                .at(s, "modelId"))
                        }
                    });
                }
                "policy" => p.parse_policy(slot, v)?,
                _ => {
                    return Err(SlotError::invalid_body("unknown field").at(s, key));
                }
            }
        }
        Ok(p)
    }

    fn parse_policy(&mut self, slot: Slot, value: &Value) -> Result<(), SlotError> {
        let s = slot.as_str();
        let obj = value
            .as_object()
            .ok_or_else(|| SlotError::invalid_body("policy must be an object").at(s, "policy"))?;
        let threshold = |key: &str, v: &Value| {
            integer(v).ok_or_else(|| {
                SlotError::new("threshold_range", "value out of range")
                    .at(s, &format!("policy.{key}"))
            })
        };
        for (key, v) in obj {
            match key.as_str() {
                "residency" => {
                    self.residency =
                        Some(v.as_str().and_then(Residency::parse).ok_or_else(|| {
                            SlotError::new("residency_not_allowed", "residency not allowed")
                                .at(s, "policy.residency")
                        })?);
                }
                "devicePin" => {
                    self.device_pin = Some(v.as_str().and_then(Lane::parse).ok_or_else(|| {
                        SlotError::new("device_not_allowed", "device not allowed")
                            .at(s, "policy.devicePin")
                    })?);
                }
                "minComplexityThreshold" => {
                    self.min_complexity_threshold = Some(threshold(key, v)?);
                }
                "minPromptTokens" => self.min_prompt_tokens = Some(threshold(key, v)?),
                "maxSwapWaitMs" => self.max_swap_wait_ms = Some(threshold(key, v)?),
                "idleTtlSeconds" => {
                    self.idle_ttl_seconds = Some(match v {
                        Value::Null => None,
                        _ => Some(integer(v).ok_or_else(|| {
                            SlotError::new("ttl_range", "idleTtlSeconds out of range")
                                .at(s, "policy.idleTtlSeconds")
                        })?),
                    });
                }
                "overflowOrder" => {
                    let bad = || {
                        SlotError::new("overflow_invalid", "overflowOrder is invalid")
                            .at(s, "policy.overflowOrder")
                    };
                    let items = v.as_array().ok_or_else(bad)?;
                    let mut out = Vec::with_capacity(items.len());
                    for item in items {
                        out.push(item.as_str().ok_or_else(bad)?.to_owned());
                    }
                    self.overflow_order = Some(out);
                }
                "plannerDelegateSlot" => {
                    self.planner_delegate_slot = Some(match v {
                        Value::Null => None,
                        Value::String(d) => Some(d.clone()),
                        _ => {
                            return Err(SlotError::new(
                                "delegate_invalid",
                                "plannerDelegateSlot is invalid",
                            )
                            .at(s, "policy.plannerDelegateSlot"))
                        }
                    });
                }
                "allowUserOverride" => {
                    self.allow_user_override = Some(v.as_bool().ok_or_else(|| {
                        SlotError::invalid_body("allowUserOverride must be true or false")
                            .at(s, "policy.allowUserOverride")
                    })?);
                }
                _ => {
                    return Err(
                        SlotError::invalid_body("unknown field").at(s, &format!("policy.{key}"))
                    );
                }
            }
        }
        Ok(())
    }

    /// Applies the patch. Clearing either id unsets the slot (both ids cleared, disabled); giving
    /// an unset slot a provider without saying `enabled` enables it. Naming a provider drops the
    /// record's private-provider owner: [`crate::apply`] binds it again from the writer's facts.
    pub fn apply_to(&self, record: &mut Record) {
        let was_unset = record.is_unset();
        if self.provider_id.is_some() || self.model_id == Some(None) {
            record.provider_owner = None;
        }
        let clears = matches!(self.provider_id, Some(None)) || matches!(self.model_id, Some(None));
        if clears {
            record.provider_id = None;
            record.model_id = None;
            record.enabled = false;
        } else {
            if let Some(Some(id)) = &self.provider_id {
                record.provider_id = Some(id.clone());
            }
            if let Some(Some(id)) = &self.model_id {
                record.model_id = Some(id.clone());
            }
            if was_unset && !record.is_unset() && self.enabled.is_none() {
                record.enabled = true;
            }
        }
        if let Some(e) = self.enabled {
            record.enabled = e && !record.is_unset();
        }
        let p = &mut record.policy;
        if let Some(v) = self.residency {
            p.residency = v;
        }
        if let Some(v) = self.device_pin {
            p.device_pin = v;
        }
        if let Some(v) = self.min_complexity_threshold {
            p.min_complexity_threshold = v;
        }
        if let Some(v) = self.min_prompt_tokens {
            p.min_prompt_tokens = v;
        }
        if let Some(v) = self.idle_ttl_seconds {
            p.idle_ttl_seconds = v;
        }
        if let Some(v) = &self.overflow_order {
            p.overflow_order = v.clone();
        }
        if let Some(v) = &self.planner_delegate_slot {
            p.planner_delegate_slot = v.clone();
        }
        if let Some(v) = self.allow_user_override {
            p.allow_user_override = v;
        }
        if let Some(v) = self.max_swap_wait_ms {
            p.max_swap_wait_ms = v;
        }
    }
}

/// A write body: its generation and the patches in slot order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Write {
    pub generation: u64,
    pub patches: Vec<(Slot, Patch)>,
}

fn generation_of(obj: &Map<String, Value>) -> Result<u64, SlotError> {
    obj.get("generation")
        .and_then(Value::as_u64)
        .ok_or_else(SlotError::generation_required)
}

/// `PUT /api/providers/slots`: `{ generation, slots: { <slot>: <SlotPatch> } }`.
pub fn parse_collection(body: &Value) -> Result<Write, SlotError> {
    let obj = body
        .as_object()
        .ok_or_else(|| SlotError::invalid_body("request body must be a JSON object"))?;
    let generation = generation_of(obj)?;
    if let Some(key) = obj.keys().find(|k| *k != "generation" && *k != "slots") {
        return Err(SlotError::invalid_body("unknown field").at("", key));
    }
    let slots = obj
        .get("slots")
        .and_then(Value::as_object)
        .ok_or_else(|| SlotError::invalid_body("slots must be an object").at("", "slots"))?;
    let mut patches = Vec::new();
    for key in slots.keys() {
        if Slot::parse(key).is_none() {
            return Err(SlotError::unknown_slot(key));
        }
    }
    for slot in SLOTS {
        if let Some(v) = slots.get(slot.as_str()) {
            patches.push((slot, Patch::parse(slot, v, false)?));
        }
    }
    Ok(Write {
        generation,
        patches,
    })
}

/// `PUT /api/providers/slots/{slot}`: `{ generation, ...SlotPatch }`.
pub fn parse_single(slot: &str, body: &Value) -> Result<Write, SlotError> {
    let slot = Slot::parse(slot).ok_or_else(|| SlotError::unknown_slot(slot))?;
    let obj = body
        .as_object()
        .ok_or_else(|| SlotError::invalid_body("request body must be a JSON object"))?;
    let generation = generation_of(obj)?;
    Ok(Write {
        generation,
        patches: vec![(slot, Patch::parse(slot, body, true)?)],
    })
}
