//! sbstndalton/noevia#2138: this process reaches the model router directly, so the inference gate
//! never sees its backend restart, backend test or benchmark. Before any of them it asks the gate
//! (`GET /gate/v1/status`) whether a chat is using the engine, and leaves the engine alone if so.
//!
//! This is a check, not a lease: a chat admitted just after the answer is not held off. Without
//! `INFERENCE_GATE_URL` there is no gate and nothing is asked.
use std::time::Duration;

pub const BUSY: &str = "A chat is using the model engine. Try again when it has finished.";
pub const UNKNOWN: &str =
    "The inference gate could not say whether a chat is using the model engine, so nothing was changed.";
const ANSWER_CAP: usize = 256 * 1024;

#[derive(Debug)]
pub struct EngineGate {
    status: String,
    client: reqwest::Client,
    /// How often a benchmark that is waiting for the engine asks again.
    pub poll: Duration,
    /// How long a benchmark waits for the engine before it gives up.
    pub wait: Duration,
}

/// Busy by the counts of the gate itself. A router the gate reports down is answering nobody, and
/// a restart is how it comes back.
fn busy(status: &serde_json::Value) -> Option<bool> {
    let scheduler = status.get("scheduler")?;
    let up = scheduler.get("router_up")?.as_bool()?;
    let leases = scheduler.get("leases")?.as_u64()?;
    let holds = scheduler.get("session_holds")?.as_u64()?;
    let mut in_flight = false;
    for count in scheduler.get("in_flight")?.as_object()?.values() {
        in_flight |= count.as_u64()? > 0;
    }
    Some(up && (leases > 0 || holds > 0 || in_flight))
}

impl EngineGate {
    /// `INFERENCE_GATE_URL`: blank is no gate; anything but a plain `http://host[:port]` is refused.
    pub fn from_setting(value: &str) -> Result<Option<Self>, String> {
        const BAD: &str = "INFERENCE_GATE_URL must be an http://host:port address";
        let value = value.trim();
        if value.is_empty() {
            return Ok(None);
        }
        let url = reqwest::Url::parse(value).map_err(|_| BAD.to_owned())?;
        if url.scheme() != "http"
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(BAD.to_owned());
        }
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(5))
            .build()
            .map_err(|_| "inference gate client could not be built".to_owned())?;
        Ok(Some(Self {
            status: format!("{}gate/v1/status", url.as_str()),
            client,
            poll: Duration::from_secs(2),
            wait: Duration::from_secs(900),
        }))
    }

    async fn ask(&self) -> Option<bool> {
        let mut response = self.client.get(&self.status).send().await.ok()?;
        if !response.status().is_success() {
            return None;
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            if chunk.len() > ANSWER_CAP.saturating_sub(bytes.len()) {
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }
        busy(&serde_json::from_slice(&bytes).ok()?)
    }

    /// Why the engine may not be touched now, or `None` when it is free.
    pub async fn refusal(&self) -> Option<&str> {
        match self.ask().await {
            Some(false) => None,
            Some(true) => Some(BUSY),
            None => Some(UNKNOWN),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn status(up: bool, leases: u64, holds: u64, flight: u64) -> serde_json::Value {
        json!({"scheduler":{"router_up":up,"leases":leases,"session_holds":holds,
            "in_flight":{"synthetic":flight}}})
    }

    #[test]
    fn busy_is_a_lease_a_hold_or_a_request_in_flight_on_a_router_that_is_up() {
        assert_eq!(busy(&status(true, 0, 0, 0)), Some(false));
        assert_eq!(busy(&status(true, 1, 0, 0)), Some(true));
        assert_eq!(busy(&status(true, 0, 1, 0)), Some(true));
        assert_eq!(busy(&status(true, 0, 0, 1)), Some(true));
        assert_eq!(busy(&status(false, 1, 1, 1)), Some(false));
        assert_eq!(busy(&json!({"scheduler":{}})), None);
        assert_eq!(busy(&json!({})), None);
    }

    #[test]
    fn the_setting_is_blank_or_a_plain_http_address() {
        assert!(matches!(EngineGate::from_setting("  "), Ok(None)));
        assert!(matches!(
            EngineGate::from_setting("http://inference-gate:8080"),
            Ok(Some(_))
        ));
        for bad in [
            "inference-gate:8080",
            "https://gate",
            "http://user@gate",
            "http://gate/v1",
            "http://gate?x=1",
        ] {
            assert!(EngineGate::from_setting(bad).is_err(), "{bad}");
        }
    }
}
