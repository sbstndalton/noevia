//! The structured refusal every write answers with (§1.5): `{error, code, slot?, field?}`.

use serde_json::{Map, Value};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotError {
    pub status: u16,
    pub code: &'static str,
    pub error: String,
    pub slot: Option<String>,
    pub field: Option<String>,
    /// The current generation, on a 409.
    pub generation: Option<u64>,
}

impl SlotError {
    /// A 400 with `code`.
    pub fn new(code: &'static str, error: &str) -> SlotError {
        SlotError {
            status: 400,
            code,
            error: error.to_owned(),
            slot: None,
            field: None,
            generation: None,
        }
    }

    /// Names the slot and field (an empty one is left out).
    pub fn at(mut self, slot: &str, field: &str) -> SlotError {
        if !slot.is_empty() {
            self.slot = Some(slot.to_owned());
        }
        if !field.is_empty() {
            self.field = Some(field.to_owned());
        }
        self
    }

    /// A body this contract cannot read (not JSON, not an object, a field of the wrong type or
    /// unknown). The plan's table has no shape code; this one is named in the PR.
    pub fn invalid_body(error: &str) -> SlotError {
        SlotError::new("invalid_body", error)
    }

    pub fn generation_required() -> SlotError {
        SlotError::new("generation_required", "generation required")
    }

    pub fn unknown_slot(slot: &str) -> SlotError {
        let mut e = SlotError::new("unknown_slot", "unknown slot");
        e.slot = Some(slot.to_owned());
        e
    }

    pub fn stale(current: u64) -> SlotError {
        SlotError {
            status: 409,
            code: "stale_generation",
            error: "slots changed".into(),
            slot: None,
            field: None,
            generation: Some(current),
        }
    }

    pub fn too_large() -> SlotError {
        SlotError {
            status: 413,
            ..SlotError::new("body_too_large", "Request exceeds size limit")
        }
    }

    /// The file's generation is `u64::MAX`: no write can store the next one, and it never wraps
    /// (noevia-rs#892 R6). The manual recovery is in the crate docs.
    pub fn generation_exhausted() -> SlotError {
        SlotError {
            status: 500,
            ..SlotError::new(
                "generation_exhausted",
                "provider-slots.json is at its last generation; nothing was changed.",
            )
        }
    }

    pub fn confirm_required() -> SlotError {
        SlotError::new("confirm_required", "confirm=all required")
    }

    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("error".into(), self.error.as_str().into());
        m.insert("code".into(), self.code.into());
        if let Some(s) = &self.slot {
            m.insert("slot".into(), s.as_str().into());
        }
        if let Some(f) = &self.field {
            m.insert("field".into(), f.as_str().into());
        }
        if let Some(g) = self.generation {
            m.insert("generation".into(), g.into());
        }
        Value::Object(m)
    }
}
