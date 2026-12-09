//! Engine Live: what each model on the llama.cpp router is doing right now.
//!
//! Reading this must not change what it reads. The engine's `/slots` wakes a sleeping model and
//! restarts its idle-sleep timer, so a page that polled it would keep every model awake. `/metrics`
//! does neither. So idle or busy comes from `/metrics`, and `/slots` is asked only of a model that
//! is working on a request at that moment. A sleeping model is asked nothing. Both reads carry
//! `autoload=false`, so neither loads a model.
//!
//! Only counts and states leave this module, never a slot's prompt or output.

use crate::compose::Read;
use crate::engine::{Engine, Kind};
use crate::js;
use crate::metrics::parse_metrics;
use prompt_framing::json::Value;
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_millis(1500);
const MAX_MODELS: usize = 8;
/// A token count older than this is not subtracted from, nor kept.
const FRESH: Duration = Duration::from_secs(15);
/// Two counts closer than this give no usable rate.
const SPAN: Duration = Duration::from_millis(200);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Idle,
    Prompt,
    Generating,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Idle => "idle",
            State::Prompt => "prompt",
            State::Generating => "generating",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Activity {
    pub model: String,
    pub state: State,
    /// `None` until the same request has been seen twice.
    pub tokens_per_second: Option<f64>,
}

/// Generated tokens of one request: (model, slot, task).
type Request = (String, u64, u64);

/// The token counts of earlier reads, which a rate is measured against.
#[derive(Default)]
pub struct Meter {
    seen: Mutex<HashMap<Request, (u64, Instant)>>,
}

impl Meter {
    /// Tokens per second of `request` since it was last seen, and remember this count.
    fn rate(&self, request: Request, decoded: u64, now: Instant) -> Option<f64> {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        seen.retain(|_, (_, at)| now.saturating_duration_since(*at) < FRESH);
        let before = seen.get(&request).copied();
        if before.is_none_or(|(_, at)| now.saturating_duration_since(at) >= SPAN) {
            seen.insert(request, (decoded, now));
        }
        let (count, at) = before?;
        let span = now.saturating_duration_since(at);
        (span >= SPAN)
            .then(|| decoded.checked_sub(count))
            .flatten()
            .map(|tokens| tokens as f64 / span.as_secs_f64())
    }
}

fn field<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Obj(entries) => entries
            .iter()
            .find(|(k, _)| k.iter().copied().eq(key.encode_utf16()))
            .map(|(_, v)| v),
        _ => None,
    }
}

fn text(value: &Value) -> Option<String> {
    match value {
        Value::Str(units) => Some(String::from_utf16_lossy(units)),
        _ => None,
    }
}

fn count(value: Option<&Value>) -> Option<u64> {
    match value {
        Some(Value::Num(n)) if n.is_finite() && *n >= 0.0 => Some(*n as u64),
        _ => None,
    }
}

/// `next_token.n_decoded`; the engine sends `next_token` as a one-element array or an object.
fn decoded(slot: &Value) -> Option<u64> {
    let next = match field(slot, "next_token")? {
        Value::Arr(items) => items.first()?,
        other => other,
    };
    count(field(next, "n_decoded"))
}

/// What a busy model's `/slots` answer says. `None` when it cannot say which phase it is in.
fn phase(model: &str, slots: &Value, meter: &Meter, now: Instant) -> Option<Activity> {
    let Value::Arr(slots) = slots else {
        return None;
    };
    let (mut working, mut known, mut generating) = (false, false, false);
    let mut rate: Option<f64> = None;
    for slot in slots {
        if field(slot, "is_processing") != Some(&Value::Bool(true)) {
            continue;
        }
        working = true;
        let Some(tokens) = decoded(slot) else {
            continue;
        };
        known = true;
        if tokens == 0 {
            continue;
        }
        generating = true;
        let (Some(id), Some(task)) = (count(field(slot, "id")), count(field(slot, "id_task")))
        else {
            continue;
        };
        if let Some(r) = meter.rate((model.to_owned(), id, task), tokens, now) {
            rate = Some(rate.unwrap_or(0.0) + r);
        }
    }
    let state = match (working, known, generating) {
        // The request ended between the two reads.
        (false, _, _) => State::Idle,
        (true, false, _) => return None,
        (true, true, false) => State::Prompt,
        (true, true, true) => State::Generating,
    };
    Some(Activity {
        model: model.to_owned(),
        state,
        tokens_per_second: rate.map(|r| (r * 10.0).round() / 10.0),
    })
}

async fn ok_body(engine: &Engine, path: String) -> Option<Value> {
    match engine.fetch(path, TIMEOUT).await {
        Read::Done { ok: true, body } => Some(body),
        _ => None,
    }
}

async fn model(engine: &Engine, entry: &Value, meter: &Meter) -> Option<Activity> {
    let id = field(entry, "id")?;
    let name = text(id)?;
    let status = text(field(field(entry, "status")?, "value")?)?;
    let idle = || Activity {
        model: name.clone(),
        state: State::Idle,
        tokens_per_second: None,
    };
    match status.as_str() {
        "sleeping" => return Some(idle()),
        "loaded" => {}
        _ => return None,
    }
    let query = js::encode_uri_component(Some(id)).ok()?;
    let metrics = ok_body(engine, format!("/metrics?model={query}&autoload=false")).await?;
    let metrics = parse_metrics(&js::to_string(Some(&metrics)).ok()?);
    if *metrics.get("requests_processing")? == 0.0 {
        return Some(idle());
    }
    let slots = ok_body(engine, format!("/slots?model={query}&autoload=false")).await?;
    phase(&name, &slots, meter, Instant::now())
}

/// Every loaded or sleeping model's state. A model whose state cannot be read is left out, never
/// reported idle. Empty for engines other than the llama.cpp router and when it does not answer.
pub async fn read(engine: &Engine, meter: &Meter) -> Vec<Activity> {
    if engine.kind() != Kind::LlamaCpp {
        return Vec::new();
    }
    let Some(listing) = ok_body(engine, "/models".into()).await else {
        return Vec::new();
    };
    let Some(Value::Arr(entries)) = field(&listing, "data") else {
        return Vec::new();
    };
    let loaded = entries.iter().filter(|entry| {
        matches!(
            field(entry, "status")
                .and_then(|s| field(s, "value"))
                .and_then(text)
                .as_deref(),
            Some("loaded" | "sleeping")
        )
    });
    let mut out = Vec::new();
    for entry in loaded.take(MAX_MODELS) {
        out.extend(model(engine, entry, meter).await);
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn slots(json: &str) -> Value {
        js::body_of(json.as_bytes())
    }

    #[test]
    fn the_phase_and_rate_come_from_the_slot_counts() {
        let meter = Meter::default();
        let t0 = Instant::now();
        let at = |seconds| t0 + Duration::from_secs(seconds);
        let prompt = slots(
            r#"[{"id":0,"id_task":7,"is_processing":true,"next_token":[{"n_decoded":0}]},
                {"id":1,"is_processing":false}]"#,
        );
        let first = phase("qa", &prompt, &meter, t0).unwrap();
        assert_eq!(
            (first.state, first.tokens_per_second),
            (State::Prompt, None)
        );

        let at_ten =
            slots(r#"[{"id":0,"id_task":7,"is_processing":true,"next_token":[{"n_decoded":10}]}]"#);
        let second = phase("qa", &at_ten, &meter, at(1)).unwrap();
        assert_eq!(
            (second.state, second.tokens_per_second),
            (State::Generating, None)
        );

        // The object form, two seconds and 50 tokens later.
        let at_sixty =
            slots(r#"[{"id":0,"id_task":7,"is_processing":true,"next_token":{"n_decoded":60}}]"#);
        let third = phase("qa", &at_sixty, &meter, at(3)).unwrap();
        assert_eq!(third.tokens_per_second, Some(25.0));

        // Another request in the same slot starts without a rate.
        let other =
            slots(r#"[{"id":0,"id_task":8,"is_processing":true,"next_token":[{"n_decoded":99}]}]"#);
        assert_eq!(
            phase("qa", &other, &meter, at(4))
                .unwrap()
                .tokens_per_second,
            None
        );
    }

    #[test]
    fn an_unreadable_phase_is_not_called_idle() {
        let meter = Meter::default();
        let now = Instant::now();
        assert_eq!(
            phase(
                "qa",
                &slots(r#"[{"id":0,"is_processing":true}]"#),
                &meter,
                now
            ),
            None
        );
        assert_eq!(phase("qa", &slots(r#"{"error":"no"}"#), &meter, now), None);
        assert_eq!(
            phase(
                "qa",
                &slots(r#"[{"id":0,"is_processing":false}]"#),
                &meter,
                now
            )
            .unwrap()
            .state,
            State::Idle
        );
    }
}
