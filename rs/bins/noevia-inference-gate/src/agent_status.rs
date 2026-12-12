//! `GET /gate/v1/agent-status` (admin only, read-only): the always-online agent's status for the
//! web server, which cannot reach the compute host's loopback where the mind loop writes it.
//!
//! The gate serves one JSON file the mind loop's status hook keeps current (`GATE_AGENT_STATUS_FILE`,
//! mounted read-only). It never forwards the file as it is: it is read with a size cap and rebuilt
//! by the `agent-status` crate down to counts, flags, one timestamp shape and identifier-shaped
//! codes (every unknown field and every piece of free text is dropped), and the web server runs
//! the same rebuild again on the answer. No file configured: the route does not exist (404, as
//! for any unknown gate endpoint). A file that is missing, too large or not a status: `503
//! agent_status_unavailable`. The path is operator configuration; no request value reaches it.

use crate::{respond, Gate};
use axum::http::{HeaderMap, HeaderValue};
use axum::response::Response;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

pub(crate) const PATH: &str = "/gate/v1/agent-status";

/// The file's bytes, or `None` when it is not a regular file, cannot be read, or is larger than
/// the status document may be.
fn read_capped(path: &Path) -> Option<Vec<u8>> {
    let file = std::fs::File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let limit = u64::try_from(agent_status::MAX_DOCUMENT_BYTES).ok()?;
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (u64::try_from(bytes.len()).ok()? <= limit).then_some(bytes)
}

fn error(status: u16, code: &str, message: &str) -> Response {
    respond::json(
        status,
        &serde_json::json!({ "error": { "code": code, "message": message, "type": "gate_error", "retryable": status == 503 } }),
    )
}

pub(crate) async fn serve(gate: &Arc<Gate>, headers: &HeaderMap) -> Response {
    let Some(path) = gate.cfg.agent_status_file.clone() else {
        return error(404, "not_found", "No such gate endpoint.");
    };
    if !gate.admin(headers) {
        return error(
            403,
            "admin_required",
            "This endpoint needs the gate's admin token.",
        );
    }
    let body = tokio::task::spawn_blocking(move || read_capped(&path))
        .await
        .ok()
        .flatten()
        .and_then(|bytes| agent_status::sanitize_bytes(&bytes));
    let Some(body) = body else {
        return error(
            503,
            "agent_status_unavailable",
            "The agent status is not available.",
        );
    };
    let mut response = respond::json(200, &body);
    response
        .headers_mut()
        .insert("cache-control", HeaderValue::from_static("no-store"));
    response
}
