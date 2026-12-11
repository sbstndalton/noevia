//! Default-OFF live `PlaneLifecycleAdapter` targeting the local `noevia-inference-gate`.
//!
//! Security & operational invariants:
//! - Strictly opt-in (`NOEVIA_MODE_SWITCH_LIVE=1`; defaults to disabled, making zero network calls).
//! - Local/private HTTP endpoints only (loopback or RFC1918 IPv4); public hosts are rejected.
//! - Rejects every non-GPU plane so System 1 (CPU/NPU) can never be touched or unloaded.
//! - Zero hard-coded model names; profiles are configured by the caller and strictly validated.
//! - Admin token is read from a file path on demand and never included in errors or logs.
//! - Maintenance hold (`POST /gate/v1/maintenance`) is always released on exit, even on failure.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::mode_switch::{is_gpu_mode_plane, PlaneLifecycleAdapter, TargetMode};
use crate::types::DevicePlane;

/// Configuration for the inference-gate-backed Mode 1 <-> Mode 2 adapter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateAdapterConfig {
    /// Master opt-in switch (default `false` — zero network calls when false).
    pub enabled: bool,
    /// Base URL of the local inference gate (e.g. `http://127.0.0.1:18000`).
    pub gate_base_url: String,
    /// Path to a `0600` file containing the gate admin token (`X-Noevia-Gate-Admin`).
    pub admin_token_file: PathBuf,
    /// Profile identifier for Mode 1 (full-machine primary model).
    pub mode1_profile: String,
    /// Profile identifier for Mode 2 (single-GPU primary model).
    pub mode2_profile: String,
    /// Per-request socket read/write timeout in milliseconds.
    pub timeout_ms: u64,
    /// Maintenance hold TTL in milliseconds.
    pub maintenance_ttl_ms: u64,
}

impl Default for GateAdapterConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            gate_base_url: "http://127.0.0.1:18000".to_string(),
            admin_token_file: PathBuf::new(),
            mode1_profile: String::new(),
            mode2_profile: String::new(),
            timeout_ms: 15_000,
            maintenance_ttl_ms: 60_000,
        }
    }
}

impl GateAdapterConfig {
    /// Load configuration from environment variables (strictly default OFF).
    #[must_use]
    pub fn from_env() -> Self {
        let enabled = std::env::var("NOEVIA_MODE_SWITCH_LIVE")
            .map(|v| v.trim() == "1")
            .unwrap_or(false);
        let gate_base_url = std::env::var("NOEVIA_INFERENCE_GATE_URL")
            .unwrap_or_else(|_| "http://127.0.0.1:18000".to_string());
        let admin_token_file = std::env::var("NOEVIA_INFERENCE_GATE_ADMIN_TOKEN_FILE")
            .map(PathBuf::from)
            .unwrap_or_default();
        let mode1_profile = std::env::var("NOEVIA_MODE1_PROFILE").unwrap_or_default();
        let mode2_profile = std::env::var("NOEVIA_MODE2_PROFILE").unwrap_or_default();
        Self {
            enabled,
            gate_base_url,
            admin_token_file,
            mode1_profile,
            mode2_profile,
            timeout_ms: 15_000,
            maintenance_ttl_ms: 60_000,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedEndpoint {
    host: String,
    port: u16,
}

/// Validates that `url` is `http://<host>:<port>` pointing strictly at loopback or RFC1918 IPv4.
fn parse_local_http_endpoint(url: &str) -> Result<ParsedEndpoint, String> {
    let trimmed = url.trim().trim_end_matches('/');
    let rest = trimmed
        .strip_prefix("http://")
        .ok_or_else(|| "gate_url_must_use_http".to_string())?;
    if rest.contains('/') || rest.contains('?') || rest.contains('#') || rest.contains('@') {
        return Err("gate_url_contains_disallowed_components".to_string());
    }
    let (host, port_str) = if let Some(after_bracket) = rest.strip_prefix('[') {
        let (h, p_part) = after_bracket
            .split_once("]:")
            .ok_or_else(|| "gate_url_missing_port".to_string())?;
        (h, p_part)
    } else {
        rest.split_once(':')
            .ok_or_else(|| "gate_url_missing_port".to_string())?
    };
    let port: u16 = port_str
        .parse()
        .map_err(|_| "gate_url_invalid_port".to_string())?;
    if port == 0 {
        return Err("gate_url_invalid_port".to_string());
    }
    if !is_allowed_local_host(host) {
        return Err("gate_url_not_local_or_private".to_string());
    }
    Ok(ParsedEndpoint {
        host: host.to_string(),
        port,
    })
}

fn is_allowed_local_host(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => is_loopback_or_rfc1918(v4),
        Ok(IpAddr::V6(v6)) => v6.is_loopback(),
        Err(_) => false,
    }
}

const fn is_loopback_or_rfc1918(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 127
        || o[0] == 10
        || (o[0] == 172 && o[1] >= 16 && o[1] <= 31)
        || (o[0] == 192 && o[1] == 168)
}

fn validate_profile_id(name: &str) -> Result<&str, String> {
    let s = name.trim();
    if s.is_empty() || s.len() > 128 {
        return Err("invalid_profile_id".to_string());
    }
    let valid = s
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if !valid || s.contains("..") {
        return Err("invalid_profile_id".to_string());
    }
    Ok(s)
}

fn validate_hold_id(hold_id: &str) -> Result<&str, String> {
    let s = hold_id.trim();
    if s.is_empty() || s.len() > 128 {
        return Err("invalid_hold_id".to_string());
    }
    let valid = s
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
    if !valid {
        return Err("invalid_hold_id".to_string());
    }
    Ok(s)
}

/// Counts-only telemetry for the live gate adapter.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateAdapterStats {
    pub applies_attempted: u64,
    pub applies_succeeded: u64,
    pub applies_failed: u64,
    pub holds_acquired: u64,
    pub holds_released: u64,
}

/// Live `PlaneLifecycleAdapter` that coordinates Mode 1 <-> Mode 2 swaps through `noevia-inference-gate`.
#[derive(Debug, Clone)]
pub struct InferenceGatePlaneAdapter {
    config: GateAdapterConfig,
    pub stats: GateAdapterStats,
}

impl InferenceGatePlaneAdapter {
    #[must_use]
    pub const fn new(config: GateAdapterConfig) -> Self {
        Self {
            config,
            stats: GateAdapterStats {
                applies_attempted: 0,
                applies_succeeded: 0,
                applies_failed: 0,
                holds_acquired: 0,
                holds_released: 0,
            },
        }
    }

    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        self.config.enabled
    }

    fn read_admin_token(&self) -> Result<String, String> {
        if self.config.admin_token_file.as_os_str().is_empty() {
            return Err("gate_admin_token_file_unset".to_string());
        }
        let raw = std::fs::read_to_string(&self.config.admin_token_file)
            .map_err(|_| "gate_admin_token_unreadable".to_string())?;
        let tok = raw.trim().to_string();
        if tok.is_empty() || tok.contains('\r') || tok.contains('\n') {
            return Err("gate_admin_token_invalid".to_string());
        }
        Ok(tok)
    }

    fn http_json(
        &self,
        ep: &ParsedEndpoint,
        method: &str,
        path: &str,
        token: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<(u16, String), String> {
        let addr_str = if ep.host.contains(':') {
            format!("[{}]:{}", ep.host, ep.port)
        } else {
            format!("{}:{}", ep.host, ep.port)
        };
        let sock_addr = addr_str
            .to_socket_addrs()
            .map_err(|_| "gate_addr_resolve_failed".to_string())?
            .next()
            .ok_or_else(|| "gate_addr_empty".to_string())?;

        let timeout = Duration::from_millis(self.config.timeout_ms.max(500));
        let mut stream = TcpStream::connect_timeout(&sock_addr, timeout)
            .map_err(|_| "gate_connect_failed".to_string())?;
        let _ = stream.set_read_timeout(Some(timeout));
        let _ = stream.set_write_timeout(Some(timeout));

        let payload = match body {
            Some(v) => {
                serde_json::to_string(v).map_err(|_| "gate_json_encode_failed".to_string())?
            }
            None => String::new(),
        };

        let host_hdr = if ep.host.contains(':') {
            format!("[{}]:{}", ep.host, ep.port)
        } else {
            format!("{}:{}", ep.host, ep.port)
        };
        let req = format!(
            "{method} {path} HTTP/1.1\r\n\
             Host: {host_hdr}\r\n\
             Connection: close\r\n\
             Content-Type: application/json\r\n\
             X-Noevia-Gate-Admin: {token}\r\n\
             Content-Length: {}\r\n\r\n{payload}",
            payload.len()
        );
        stream
            .write_all(req.as_bytes())
            .map_err(|_| "gate_write_failed".to_string())?;
        let _ = stream.flush();

        let mut resp_bytes = Vec::new();
        let mut limited = stream.take(64 * 1024);
        limited
            .read_to_end(&mut resp_bytes)
            .map_err(|_| "gate_read_failed".to_string())?;

        let resp_str = String::from_utf8_lossy(&resp_bytes);
        let (head, resp_body) = resp_str
            .split_once("\r\n\r\n")
            .unwrap_or((resp_str.as_ref(), ""));
        let status_line = head.lines().next().unwrap_or("");
        let status_code = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|code| code.parse::<u16>().ok())
            .ok_or_else(|| "gate_bad_http_status".to_string())?;
        Ok((status_code, resp_body.to_string()))
    }

    fn acquire_hold(
        &mut self,
        ep: &ParsedEndpoint,
        token: &str,
        reason: &str,
    ) -> Result<String, String> {
        let body = serde_json::json!({
            "reason": reason,
            "wait_ms": self.config.timeout_ms,
            "idle_ttl_ms": self.config.maintenance_ttl_ms,
        });
        let (status, resp_body) =
            self.http_json(ep, "POST", "/gate/v1/maintenance", token, Some(&body))?;
        if !(200..300).contains(&status) {
            return Err(format!("gate_maintenance_acquire_http_{status}"));
        }
        let parsed: serde_json::Value = serde_json::from_str(&resp_body)
            .map_err(|_| "gate_maintenance_bad_json".to_string())?;
        let hold_raw = parsed
            .get("hold")
            .or_else(|| parsed.get("id"))
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| "gate_maintenance_missing_hold_id".to_string())?;
        let hold_id = validate_hold_id(hold_raw)?.to_string();
        self.stats.holds_acquired = self.stats.holds_acquired.saturating_add(1);
        Ok(hold_id)
    }

    fn release_hold(&mut self, ep: &ParsedEndpoint, token: &str, hold_id: &str) {
        let path = format!("/gate/v1/maintenance/{hold_id}");
        if let Ok((status, _)) = self.http_json(ep, "DELETE", &path, token, None) {
            if (200..300).contains(&status) {
                self.stats.holds_released = self.stats.holds_released.saturating_add(1);
            }
        }
    }

    fn post_model_op(
        &self,
        ep: &ParsedEndpoint,
        token: &str,
        op_path: &str,
        model: &str,
    ) -> Result<(), String> {
        let body = serde_json::json!({ "model": model });
        let (status, _) = self.http_json(ep, "POST", op_path, token, Some(&body))?;
        if !(200..300).contains(&status) {
            return Err(format!(
                "gate_{}_http_{status}",
                op_path.trim_start_matches('/')
            ));
        }
        Ok(())
    }
}

impl PlaneLifecycleAdapter for InferenceGatePlaneAdapter {
    fn apply_mode(
        &mut self,
        target: TargetMode,
        plane: DevicePlane,
        specialist_profile: Option<&str>,
    ) -> Result<(), String> {
        self.stats.applies_attempted = self.stats.applies_attempted.saturating_add(1);

        if !self.config.enabled {
            self.stats.applies_failed = self.stats.applies_failed.saturating_add(1);
            return Err("mode_switch_live_disabled".to_string());
        }
        if !is_gpu_mode_plane(plane) {
            self.stats.applies_failed = self.stats.applies_failed.saturating_add(1);
            return Err("non_gpu_plane_forbidden".to_string());
        }

        let ep = match parse_local_http_endpoint(&self.config.gate_base_url) {
            Ok(ep) => ep,
            Err(e) => {
                self.stats.applies_failed = self.stats.applies_failed.saturating_add(1);
                return Err(e);
            }
        };

        let mode1 = match validate_profile_id(&self.config.mode1_profile) {
            Ok(p) => p.to_string(),
            Err(e) => {
                self.stats.applies_failed = self.stats.applies_failed.saturating_add(1);
                return Err(e);
            }
        };
        let mode2 = match validate_profile_id(&self.config.mode2_profile) {
            Ok(p) => p.to_string(),
            Err(e) => {
                self.stats.applies_failed = self.stats.applies_failed.saturating_add(1);
                return Err(e);
            }
        };

        let spec = match target {
            TargetMode::Mode2SplitMultitask => {
                if plane != DevicePlane::SyclCard1 {
                    self.stats.applies_failed = self.stats.applies_failed.saturating_add(1);
                    return Err("mode2_requires_sycl_card1".to_string());
                }
                match specialist_profile.and_then(|s| validate_profile_id(s).ok()) {
                    Some(valid) => Some(valid.to_string()),
                    None => {
                        self.stats.applies_failed = self.stats.applies_failed.saturating_add(1);
                        return Err("mode2_invalid_specialist_profile".to_string());
                    }
                }
            }
            TargetMode::Mode1FullMachine => None,
        };

        let token = match self.read_admin_token() {
            Ok(t) => t,
            Err(e) => {
                self.stats.applies_failed = self.stats.applies_failed.saturating_add(1);
                return Err(e);
            }
        };

        let reason = match target {
            TargetMode::Mode1FullMachine => "mode_switch_to_mode1",
            TargetMode::Mode2SplitMultitask => "mode_switch_to_mode2",
        };
        let hold_id = match self.acquire_hold(&ep, &token, reason) {
            Ok(id) => id,
            Err(e) => {
                self.stats.applies_failed = self.stats.applies_failed.saturating_add(1);
                return Err(e);
            }
        };

        let step_result = match target {
            TargetMode::Mode2SplitMultitask => self
                .post_model_op(&ep, &token, "/models/unload", &mode1)
                .and_then(|()| self.post_model_op(&ep, &token, "/models/load", &mode2))
                .and_then(|()| match spec.as_deref() {
                    Some(sp) => self.post_model_op(&ep, &token, "/models/load", sp),
                    None => Ok(()),
                }),
            TargetMode::Mode1FullMachine => self
                .post_model_op(&ep, &token, "/models/unload", &mode2)
                .and_then(|()| self.post_model_op(&ep, &token, "/models/load", &mode1)),
        };

        self.release_hold(&ep, &token, &hold_id);

        match step_result {
            Ok(()) => {
                self.stats.applies_succeeded = self.stats.applies_succeeded.saturating_add(1);
                Ok(())
            }
            Err(e) => {
                self.stats.applies_failed = self.stats.applies_failed.saturating_add(1);
                Err(e)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::thread;

    fn write_temp_token(val: &str) -> PathBuf {
        let dir = std::env::temp_dir();
        let pid = std::process::id();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let p = dir.join(format!("autorouter-gate-tok-{pid}-{nanos}.tmp"));
        let _ = std::fs::write(&p, val);
        p
    }

    fn spawn_mock_gate(
        expected_token: String,
        fail_load: bool,
    ) -> (u16, Arc<Mutex<Vec<String>>>, thread::JoinHandle<()>) {
        let listener = match TcpListener::bind("127.0.0.1:0") {
            Ok(l) => l,
            Err(_) => return (0, Arc::new(Mutex::new(Vec::new())), thread::spawn(|| {})),
        };
        let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
        let log = Arc::new(Mutex::new(Vec::<String>::new()));
        let log_c = Arc::clone(&log);

        let handle = thread::spawn(move || {
            let max_reqs = if fail_load { 4 } else { 5 };
            for _ in 0..max_reqs {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(buf.get(..n).unwrap_or(&[])).to_string();
                let first_line = req.lines().next().unwrap_or("").to_string();
                let has_tok = req.lines().any(|l| {
                    l.eq_ignore_ascii_case(&format!("X-Noevia-Gate-Admin: {expected_token}"))
                });
                if let Ok(mut g) = log_c.lock() {
                    g.push(first_line.clone());
                }
                let (status, body) = if !has_tok {
                    ("401 Unauthorized", r#"{"error":"unauthorized"}"#)
                } else if first_line.starts_with("POST /gate/v1/maintenance ") {
                    ("200 OK", r#"{"hold":"hold-abc-123"}"#)
                } else if first_line.starts_with("DELETE /gate/v1/maintenance/hold-abc-123 ") {
                    ("200 OK", r#"{"released":true}"#)
                } else if first_line.starts_with("POST /models/load ") && fail_load {
                    ("500 Internal Server Error", r#"{"error":"load_boom"}"#)
                } else {
                    ("200 OK", r#"{"ok":true}"#)
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
                if first_line.starts_with("DELETE /gate/v1/maintenance/") {
                    break;
                }
            }
        });
        (port, log, handle)
    }

    #[test]
    fn default_disabled_makes_zero_calls() {
        let mut adapter = InferenceGatePlaneAdapter::new(GateAdapterConfig::default());
        assert!(!adapter.is_enabled());
        let res = adapter.apply_mode(
            TargetMode::Mode2SplitMultitask,
            DevicePlane::SyclCard1,
            Some("spec-vision"),
        );
        assert_eq!(res, Err("mode_switch_live_disabled".to_string()));
        assert_eq!(adapter.stats.applies_failed, 1);
    }

    #[test]
    fn rejects_non_gpu_planes_and_public_urls() {
        let tok_path = write_temp_token("secret-test-token-99");
        let mut cfg = GateAdapterConfig {
            enabled: true,
            gate_base_url: "http://8.8.8.8:18000".to_string(),
            admin_token_file: tok_path.clone(),
            mode1_profile: "primary-m1".to_string(),
            mode2_profile: "primary-m2".to_string(),
            timeout_ms: 2_000,
            maintenance_ttl_ms: 10_000,
        };
        let mut adapter = InferenceGatePlaneAdapter::new(cfg.clone());
        assert_eq!(
            adapter.apply_mode(TargetMode::Mode1FullMachine, DevicePlane::CpuFast, None),
            Err("non_gpu_plane_forbidden".to_string())
        );
        assert_eq!(
            adapter.apply_mode(TargetMode::Mode1FullMachine, DevicePlane::SyclMain, None),
            Err("gate_url_not_local_or_private".to_string())
        );

        cfg.gate_base_url = "http://127.0.0.1:18000".to_string();
        let mut adapter2 = InferenceGatePlaneAdapter::new(cfg);
        assert_eq!(
            adapter2.apply_mode(
                TargetMode::Mode2SplitMultitask,
                DevicePlane::SyclCard1,
                Some("../bad"),
            ),
            Err("mode2_invalid_specialist_profile".to_string())
        );
        let _ = std::fs::remove_file(tok_path);
    }

    #[test]
    fn mode2_happy_path_acquires_swaps_and_releases_hold() {
        let tok_val = "unit-test-admin-token-42";
        let tok_path = write_temp_token(tok_val);
        let (port, log, handle) = spawn_mock_gate(tok_val.to_string(), false);
        assert!(port > 0);

        let cfg = GateAdapterConfig {
            enabled: true,
            gate_base_url: format!("http://127.0.0.1:{port}"),
            admin_token_file: tok_path.clone(),
            mode1_profile: "primary-m1".to_string(),
            mode2_profile: "primary-m2".to_string(),
            timeout_ms: 3_000,
            maintenance_ttl_ms: 15_000,
        };
        let mut adapter = InferenceGatePlaneAdapter::new(cfg);
        let res = adapter.apply_mode(
            TargetMode::Mode2SplitMultitask,
            DevicePlane::SyclCard1,
            Some("spec-card1"),
        );
        let _ = handle.join();
        let _ = std::fs::remove_file(tok_path);

        assert_eq!(res, Ok(()));
        assert_eq!(adapter.stats.applies_succeeded, 1);
        assert_eq!(adapter.stats.holds_acquired, 1);
        assert_eq!(adapter.stats.holds_released, 1);
        let calls = log.lock().map(|g| g.clone()).unwrap_or_default();
        assert_eq!(calls.len(), 5);
        assert!(calls
            .first()
            .is_some_and(|s| s.starts_with("POST /gate/v1/maintenance ")));
        assert!(calls
            .last()
            .is_some_and(|s| s.starts_with("DELETE /gate/v1/maintenance/hold-abc-123 ")));
    }

    #[test]
    fn load_failure_still_releases_maintenance_hold_without_leaking_token() {
        let tok_val = "super-secret-never-leak-777";
        let tok_path = write_temp_token(tok_val);
        let (port, log, handle) = spawn_mock_gate(tok_val.to_string(), true);
        assert!(port > 0);

        let cfg = GateAdapterConfig {
            enabled: true,
            gate_base_url: format!("http://127.0.0.1:{port}"),
            admin_token_file: tok_path.clone(),
            mode1_profile: "primary-m1".to_string(),
            mode2_profile: "primary-m2".to_string(),
            timeout_ms: 3_000,
            maintenance_ttl_ms: 15_000,
        };
        let mut adapter = InferenceGatePlaneAdapter::new(cfg);
        let res = adapter.apply_mode(
            TargetMode::Mode2SplitMultitask,
            DevicePlane::SyclCard1,
            Some("spec-card1"),
        );
        let _ = handle.join();
        let _ = std::fs::remove_file(tok_path);

        assert!(res.is_err());
        if let Err(msg) = res {
            assert!(!msg.contains(tok_val));
        }
        assert_eq!(adapter.stats.applies_failed, 1);
        assert_eq!(adapter.stats.holds_acquired, 1);
        assert_eq!(adapter.stats.holds_released, 1);
        let calls = log.lock().map(|g| g.clone()).unwrap_or_default();
        assert!(calls
            .last()
            .is_some_and(|s| s.starts_with("DELETE /gate/v1/maintenance/hold-abc-123 ")));
    }
}
