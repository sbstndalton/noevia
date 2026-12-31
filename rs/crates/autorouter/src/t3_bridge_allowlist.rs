//! Narrow fail-closed T3 MCP Bridge Allowlist Filter (H36).
//!
//! Enforces a strict default-deny security boundary in front of Novie's T3 Code bridge so
//! that ONLY `t3_thread_send` (with a closed, validated argument schema) and the minimal
//! MCP session handshake (`initialize`, `notifications/initialized`, `ping`, `tools/list`)
//! can ever reach the upstream T3 Code loopback endpoint.
//!
//! Hard security invariants:
//! 1. **OFF by default** at the runtime CLI boundary (`NOEVIA_T3_BRIDGE_ALLOWLIST_ENABLED=1`
//!    required; fails closed otherwise).
//! 2. **Loopback-only networking**: bind address (`127.0.0.1` or `[::1]`) and upstream URL
//!    (`http://127.0.0.1:<port><path>` or `http://[::1]:<port><path>`) strictly refuse LAN,
//!    wildcard, DNS-resolved, non-HTTP, or path-smuggled targets.
//! 3. **Zero subprocess execution**: the filter never spawns shells, scripts, or commands.
//! 4. **Strict HTTP/1.1 framing**: ONLY `POST` (exact MCP path, `application/json`, single
//!    `Content-Length <= 256 KiB`, zero `Transfer-Encoding`, zero `Upgrade`) and `DELETE`
//!    (exact MCP path, valid ASCII `Mcp-Session-Id`, empty body).
//! 5. **Strict JSON-RPC 2.0 parsing**: rejects JSON-RPC batch arrays, duplicate JSON object
//!    keys (including `\uXXXX`-escaped duplicates), nesting depth `> 32`, invalid UTF-8,
//!    obfuscated/non-ASCII method or tool names, and unknown fields.
//! 6. **Single-tool allowlist**: `tools/call` allows ONLY exact `"t3_thread_send"` with closed
//!    arguments `{ threadId, message, mode?: "auto" | "queue" | "steer", clientRequestId? }`.
//!    `"restart"`, `freshContext`, `environmentId`, `attachments`, `outputSchema`, and every
//!    other tool (`delegate_task`, `tool_call`, `tool_search`, `schedule_task`, etc.) are
//!    denied locally without contacting upstream.
//! 7. **Response sanitization (JSON & SSE)**: `initialize` strips all non-tools capabilities;
//!    `tools/list` strips all tools except `t3_thread_send` and narrows its advertised schema.
//!    Malformed upstream responses fail closed.
//! 8. **Metadata-only audit logging**: emits decision, sanitized method/tool, reason,
//!    `thread_id_sha256_prefix` (12 hex chars), and `message_bytes` — NEVER message text,
//!    `Authorization` tokens, or secrets.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// Environment variable that must equal `"1"` to enable the runtime proxy/filter CLI.
pub const T3_BRIDGE_ALLOWLIST_ENABLED_ENV: &str = "NOEVIA_T3_BRIDGE_ALLOWLIST_ENABLED";

/// The sole MCP tool permitted through the narrow bridge allowlist.
pub const ALLOWED_TOOL_NAME: &str = "t3_thread_send";

/// Default MCP Streamable HTTP endpoint path.
pub const DEFAULT_MCP_PATH: &str = "/mcp";

/// Maximum incoming HTTP request body size (256 KiB).
pub const MAX_HTTP_BODY_BYTES: usize = 256 * 1024;

/// Maximum incoming/upstream HTTP header block size (16 KiB).
pub const MAX_HTTP_HEADER_BYTES: usize = 16 * 1024;

/// Maximum number of HTTP headers accepted on a single request or response.
pub const MAX_HTTP_HEADERS: usize = 64;

/// Maximum upstream HTTP response body size (1 MiB).
pub const MAX_UPSTREAM_RESPONSE_BYTES: usize = 1024 * 1024;

/// Maximum JSON nesting depth permitted by the raw JSON guard.
pub const MAX_JSON_NESTING_DEPTH: usize = 32;

/// Maximum `threadId` length in bytes.
pub const MAX_THREAD_ID_BYTES: usize = 256;

/// Maximum `message` length in bytes (64 KiB).
pub const MAX_MESSAGE_BYTES: usize = 65_536;

/// Maximum `clientRequestId` length in bytes.
pub const MAX_CLIENT_REQUEST_ID_BYTES: usize = 128;

/// Maximum `cursor` length in bytes for `tools/list`.
pub const MAX_CURSOR_BYTES: usize = 256;

/// Maximum length of `method` or `tool_name` recorded in audit metadata.
const MAX_AUDIT_LABEL_BYTES: usize = 64;

/// JSON-RPC 2.0 Parse Error.
pub const JSONRPC_ERR_PARSE_ERROR: i64 = -32700;

/// JSON-RPC 2.0 Invalid Request.
pub const JSONRPC_ERR_INVALID_REQUEST: i64 = -32600;

/// JSON-RPC 2.0 Method Not Found.
pub const JSONRPC_ERR_METHOD_NOT_FOUND: i64 = -32601;

/// JSON-RPC 2.0 Invalid Params.
pub const JSONRPC_ERR_INVALID_PARAMS: i64 = -32602;

/// Application-defined policy denial error code.
pub const JSONRPC_ERR_POLICY_DENIED: i64 = -32003;

/// Application-defined upstream failure / sanitization failure code.
pub const JSONRPC_ERR_UPSTREAM_FAILURE: i64 = -32004;

/// Returns `true` ONLY when `NOEVIA_T3_BRIDGE_ALLOWLIST_ENABLED` is explicitly `"1"`.
/// All other values (unset, empty, `"0"`, `"true"`, `"false"`) fail closed to `false`.
#[must_use]
pub fn is_runtime_opt_in_enabled(env_value: Option<&str>) -> bool {
    matches!(env_value, Some("1"))
}

/// Strict loopback-only bind address (`127.0.0.1:<port>` or `[::1]:<port>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoopbackBindAddr {
    addr: SocketAddr,
}

impl LoopbackBindAddr {
    /// Parse and validate a strictly loopback socket address (`127.0.0.1` or `[::1]`).
    pub fn parse(raw: &str) -> Result<Self, ConfigError> {
        let addr: SocketAddr = raw
            .parse()
            .map_err(|_| ConfigError::InvalidBindAddr(raw.to_owned()))?;
        if !is_strict_loopback_ip(addr.ip()) {
            return Err(ConfigError::NonLoopbackBindAddr(raw.to_owned()));
        }
        Ok(Self { addr })
    }

    #[must_use]
    pub const fn socket_addr(self) -> SocketAddr {
        self.addr
    }
}

/// Strict loopback-only HTTP upstream target (`http://127.0.0.1:<port><path>` or
/// `http://[::1]:<port><path>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoopbackUpstream {
    addr: SocketAddr,
    path: String,
    host_header: String,
}

impl LoopbackUpstream {
    /// Parse and validate a strictly numeric loopback HTTP upstream URL.
    pub fn parse(raw: &str) -> Result<Self, ConfigError> {
        if raw.is_empty()
            || !raw.bytes().all(|b| (0x21..=0x7E).contains(&b))
            || raw.contains('@')
            || raw.contains('?')
            || raw.contains('#')
            || raw.contains('\\')
        {
            return Err(ConfigError::InvalidUpstreamUrl(raw.to_owned()));
        }

        let Some(rest) = raw.strip_prefix("http://") else {
            return Err(ConfigError::InvalidUpstreamScheme(raw.to_owned()));
        };

        let (authority, path) = match rest.find('/') {
            Some(idx) => {
                let Some(auth) = rest.get(..idx) else {
                    return Err(ConfigError::InvalidUpstreamUrl(raw.to_owned()));
                };
                let Some(p) = rest.get(idx..) else {
                    return Err(ConfigError::InvalidUpstreamUrl(raw.to_owned()));
                };
                (auth, p)
            }
            None => (rest, DEFAULT_MCP_PATH),
        };

        let addr: SocketAddr = authority
            .parse()
            .map_err(|_| ConfigError::InvalidUpstreamHost(raw.to_owned()))?;

        if !is_strict_loopback_ip(addr.ip()) {
            return Err(ConfigError::NonLoopbackUpstream(raw.to_owned()));
        }
        if addr.port() == 0 {
            return Err(ConfigError::InvalidUpstreamPort(raw.to_owned()));
        }

        validate_mcp_path(path)?;

        let host_header = match addr.ip() {
            IpAddr::V4(v4) => format!("{v4}:{}", addr.port()),
            IpAddr::V6(v6) => format!("[{v6}]:{}", addr.port()),
        };

        Ok(Self {
            addr,
            path: path.to_owned(),
            host_header,
        })
    }

    #[must_use]
    pub const fn socket_addr(&self) -> SocketAddr {
        self.addr
    }

    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    #[must_use]
    pub fn host_header(&self) -> &str {
        &self.host_header
    }
}

fn is_strict_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4 == Ipv4Addr::LOCALHOST,
        IpAddr::V6(v6) => v6 == Ipv6Addr::LOCALHOST,
    }
}

fn validate_mcp_path(path: &str) -> Result<(), ConfigError> {
    if !path.starts_with('/')
        || path.len() > 256
        || path.contains("..")
        || path.contains("//")
        || path.contains('%')
        || path.contains('?')
        || path.contains('#')
        || path.contains('\\')
        || !path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-'))
    {
        return Err(ConfigError::InvalidUpstreamPath(path.to_owned()));
    }
    Ok(())
}

/// Configuration errors when constructing loopback addresses or upstreams.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    InvalidBindAddr(String),
    NonLoopbackBindAddr(String),
    InvalidUpstreamUrl(String),
    InvalidUpstreamScheme(String),
    InvalidUpstreamHost(String),
    NonLoopbackUpstream(String),
    InvalidUpstreamPort(String),
    InvalidUpstreamPath(String),
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidBindAddr(s) => write!(f, "invalid bind address: {s}"),
            Self::NonLoopbackBindAddr(s) => {
                write!(f, "refusing non-loopback bind address (127.0.0.1 or [::1] only): {s}")
            }
            Self::InvalidUpstreamUrl(s) => write!(f, "invalid upstream URL: {s}"),
            Self::InvalidUpstreamScheme(s) => {
                write!(f, "upstream URL must use plain loopback http:// scheme: {s}")
            }
            Self::InvalidUpstreamHost(s) => {
                write!(
                    f,
                    "upstream host must be explicit numeric loopback with port: {s}"
                )
            }
            Self::NonLoopbackUpstream(s) => {
                write!(
                    f,
                    "refusing non-loopback upstream (127.0.0.1 or [::1] only): {s}"
                )
            }
            Self::InvalidUpstreamPort(s) => write!(f, "upstream port must be 1..=65535: {s}"),
            Self::InvalidUpstreamPath(s) => write!(f, "invalid upstream MCP path: {s}"),
        }
    }
}

impl std::error::Error for ConfigError {}

/// Policy configuration for [`T3BridgeAllowlist`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllowlistConfig {
    /// Optional explicit allowlist of target `threadId`s. When `Some`, ONLY listed IDs pass.
    pub allowed_thread_ids: Option<BTreeSet<String>>,
    /// Denylist of forbidden target `threadId`s (always takes precedence over allowlist).
    pub blocked_thread_ids: BTreeSet<String>,
    /// Maximum incoming request body size in bytes (clamped to [`MAX_HTTP_BODY_BYTES`]).
    pub max_body_bytes: usize,
    /// Maximum `message` size in bytes (clamped to [`MAX_MESSAGE_BYTES`]).
    pub max_message_bytes: usize,
    /// Maximum JSON nesting depth (clamped to [`MAX_JSON_NESTING_DEPTH`]).
    pub max_json_depth: usize,
    /// Upstream loopback TCP connect/read/write timeout in milliseconds.
    pub upstream_timeout_ms: u64,
}

impl Default for AllowlistConfig {
    fn default() -> Self {
        Self {
            allowed_thread_ids: None,
            blocked_thread_ids: BTreeSet::new(),
            max_body_bytes: MAX_HTTP_BODY_BYTES,
            max_message_bytes: MAX_MESSAGE_BYTES,
            max_json_depth: MAX_JSON_NESTING_DEPTH,
            upstream_timeout_ms: 5_000,
        }
    }
}

impl AllowlistConfig {
    #[must_use]
    pub fn effective_max_body_bytes(&self) -> usize {
        self.max_body_bytes.clamp(1, MAX_HTTP_BODY_BYTES)
    }

    #[must_use]
    pub fn effective_max_message_bytes(&self) -> usize {
        self.max_message_bytes.clamp(1, MAX_MESSAGE_BYTES)
    }

    #[must_use]
    pub fn effective_max_json_depth(&self) -> usize {
        self.max_json_depth.clamp(1, MAX_JSON_NESTING_DEPTH)
    }

    #[must_use]
    pub fn upstream_timeout(&self) -> Duration {
        Duration::from_millis(self.upstream_timeout_ms.clamp(100, 60_000))
    }
}

/// Metadata-only audit decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditDecision {
    Allow,
    Deny,
}

/// Metadata-only reason code explaining every allow/deny decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditReason {
    AllowedInitialize,
    AllowedNotificationsInitialized,
    AllowedPing,
    AllowedToolsList,
    AllowedThreadSend,
    AllowedSessionDelete,
    RequestTooLarge,
    InvalidUtf8,
    MalformedJson,
    DuplicateJsonKey,
    JsonNestingTooDeep,
    BatchRequestsForbidden,
    RequestNotObject,
    UnknownTopLevelField,
    InvalidJsonrpcVersion,
    InvalidMethodChars,
    InvalidRequestId,
    MissingRequestId,
    NotificationHasId,
    MethodNotAllowed,
    InvalidParams,
    UnknownParamsField,
    ToolNotAllowed,
    ArgumentNotAllowed,
    InvalidThreadId,
    ThreadIdBlocked,
    ThreadIdNotAllowed,
    InvalidMessage,
    SendModeNotAllowed,
    InvalidClientRequestId,
    HttpMethodNotAllowed,
    HttpPathNotAllowed,
    HttpHeaderRejected,
    HttpContentTypeRejected,
    HttpFramingRejected,
    UpstreamSanitizationFailed,
    UpstreamTransportError,
}

impl AuditReason {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AllowedInitialize => "allowed_initialize",
            Self::AllowedNotificationsInitialized => "allowed_notifications_initialized",
            Self::AllowedPing => "allowed_ping",
            Self::AllowedToolsList => "allowed_tools_list",
            Self::AllowedThreadSend => "allowed_thread_send",
            Self::AllowedSessionDelete => "allowed_session_delete",
            Self::RequestTooLarge => "request_too_large",
            Self::InvalidUtf8 => "invalid_utf8",
            Self::MalformedJson => "malformed_json",
            Self::DuplicateJsonKey => "duplicate_json_key",
            Self::JsonNestingTooDeep => "json_nesting_too_deep",
            Self::BatchRequestsForbidden => "batch_requests_forbidden",
            Self::RequestNotObject => "request_not_object",
            Self::UnknownTopLevelField => "unknown_top_level_field",
            Self::InvalidJsonrpcVersion => "invalid_jsonrpc_version",
            Self::InvalidMethodChars => "invalid_method_chars",
            Self::InvalidRequestId => "invalid_request_id",
            Self::MissingRequestId => "missing_request_id",
            Self::NotificationHasId => "notification_has_id",
            Self::MethodNotAllowed => "method_not_allowed",
            Self::InvalidParams => "invalid_params",
            Self::UnknownParamsField => "unknown_params_field",
            Self::ToolNotAllowed => "tool_not_allowed",
            Self::ArgumentNotAllowed => "argument_not_allowed",
            Self::InvalidThreadId => "invalid_thread_id",
            Self::ThreadIdBlocked => "thread_id_blocked",
            Self::ThreadIdNotAllowed => "thread_id_not_allowed",
            Self::InvalidMessage => "invalid_message",
            Self::SendModeNotAllowed => "send_mode_not_allowed",
            Self::InvalidClientRequestId => "invalid_client_request_id",
            Self::HttpMethodNotAllowed => "http_method_not_allowed",
            Self::HttpPathNotAllowed => "http_path_not_allowed",
            Self::HttpHeaderRejected => "http_header_rejected",
            Self::HttpContentTypeRejected => "http_content_type_rejected",
            Self::HttpFramingRejected => "http_framing_rejected",
            Self::UpstreamSanitizationFailed => "upstream_sanitization_failed",
            Self::UpstreamTransportError => "upstream_transport_error",
        }
    }
}

/// Strictly metadata-only audit event (NEVER contains message content, headers, or secrets).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BridgeAuditEvent {
    pub decision: AuditDecision,
    pub method: Option<String>,
    pub tool_name: Option<String>,
    pub reason: AuditReason,
    /// First 12 lowercase hex characters of `SHA-256(threadId)` when a `threadId` was provided.
    pub thread_id_sha256_prefix: Option<String>,
    /// Byte length of `message` when provided (NEVER the message body).
    pub message_bytes: Option<usize>,
}

/// Sink for metadata-only [`BridgeAuditEvent`] records.
pub trait AuditSink: Send + Sync {
    fn record(&self, event: BridgeAuditEvent);
}

/// Audit sink that discards events.
#[derive(Debug, Default)]
pub struct NoopAuditSink;

impl AuditSink for NoopAuditSink {
    fn record(&self, _event: BridgeAuditEvent) {}
}

/// Audit sink that writes one compact JSON line per event to `stderr`.
#[derive(Debug, Default)]
pub struct StderrJsonAuditSink;

impl AuditSink for StderrJsonAuditSink {
    fn record(&self, event: BridgeAuditEvent) {
        if let Ok(line) = serde_json::to_string(&event) {
            let mut err = std::io::stderr().lock();
            let _ = writeln!(err, "{line}");
        }
    }
}

/// Thread-safe in-memory audit sink for verification and tests.
#[derive(Debug, Default)]
pub struct InMemoryAuditSink {
    events: Mutex<Vec<BridgeAuditEvent>>,
}

impl InMemoryAuditSink {
    #[must_use]
    pub fn snapshot(&self) -> Vec<BridgeAuditEvent> {
        match self.events.lock() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }
}

impl AuditSink for InMemoryAuditSink {
    fn record(&self, event: BridgeAuditEvent) {
        match self.events.lock() {
            Ok(mut guard) => guard.push(event),
            Err(poisoned) => poisoned.into_inner().push(event),
        }
    }
}

/// Compute the first 12 lowercase hex characters of `SHA-256(thread_id)`.
#[must_use]
pub fn thread_id_sha256_prefix(thread_id: &str) -> String {
    let digest = Sha256::digest(thread_id.as_bytes());
    let mut out = String::with_capacity(12);
    for byte in digest.as_slice().iter().take(6) {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn sanitize_audit_label(raw: &str) -> String {
    if raw.len() <= MAX_AUDIT_LABEL_BYTES && raw.bytes().all(|b| (0x21..=0x7E).contains(&b)) {
        raw.to_owned()
    } else {
        "<sanitized>".to_owned()
    }
}

/// Raw JSON guard errors raised before deserialization.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonGuardError {
    InvalidUtf8,
    MalformedJson,
    DuplicateKey,
    NestingTooDeep,
}

fn reject_duplicate_object_key(
    seen: &mut BTreeSet<String>,
    key: String,
) -> Result<(), JsonGuardError> {
    if !seen.insert(key) {
        return Err(JsonGuardError::DuplicateKey);
    }
    Ok(())
}

/// Strictly validate raw JSON bytes against RFC 8259, rejecting:
/// - Invalid UTF-8
/// - Duplicate keys in any JSON object (comparing decoded keys, including `\uXXXX` escapes)
/// - Nesting depth exceeding `max_depth`
/// - Trailing tokens after the root value
pub fn validate_raw_json_strict(raw: &[u8], max_depth: usize) -> Result<(), JsonGuardError> {
    let text = std::str::from_utf8(raw).map_err(|_| JsonGuardError::InvalidUtf8)?;
    let mut scanner = JsonScanner {
        text,
        bytes: text.as_bytes(),
        pos: 0,
        max_depth,
    };
    scanner.parse_value(0)?;
    scanner.skip_ws();
    if scanner.pos != scanner.bytes.len() {
        return Err(JsonGuardError::MalformedJson);
    }
    Ok(())
}

struct JsonScanner<'a> {
    text: &'a str,
    bytes: &'a [u8],
    pos: usize,
    max_depth: usize,
}

impl<'a> JsonScanner<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        Some(b)
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.pos += 1;
        }
    }

    fn expect_bytes(&mut self, expected: &[u8]) -> Result<(), JsonGuardError> {
        let end = self.pos.saturating_add(expected.len());
        if self.bytes.get(self.pos..end) == Some(expected) {
            self.pos = end;
            Ok(())
        } else {
            Err(JsonGuardError::MalformedJson)
        }
    }

    fn parse_value(&mut self, depth: usize) -> Result<(), JsonGuardError> {
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.parse_object(depth.saturating_add(1)),
            Some(b'[') => self.parse_array(depth.saturating_add(1)),
            Some(b'"') => self.parse_string().map(|_| ()),
            Some(b't') => self.expect_bytes(b"true"),
            Some(b'f') => self.expect_bytes(b"false"),
            Some(b'n') => self.expect_bytes(b"null"),
            Some(b'-' | b'0'..=b'9') => self.parse_number(),
            _ => Err(JsonGuardError::MalformedJson),
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<(), JsonGuardError> {
        if depth > self.max_depth {
            return Err(JsonGuardError::NestingTooDeep);
        }
        if self.bump() != Some(b'{') {
            return Err(JsonGuardError::MalformedJson);
        }
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(());
        }
        let mut seen = BTreeSet::new();
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(JsonGuardError::MalformedJson);
            }
            let key = self.parse_string()?;
            reject_duplicate_object_key(&mut seen, key)?;
            self.skip_ws();
            if self.bump() != Some(b':') {
                return Err(JsonGuardError::MalformedJson);
            }
            self.parse_value(depth)?;
            self.skip_ws();
            match self.bump() {
                Some(b',') => {}
                Some(b'}') => return Ok(()),
                _ => return Err(JsonGuardError::MalformedJson),
            }
        }
    }

    fn parse_array(&mut self, depth: usize) -> Result<(), JsonGuardError> {
        if depth > self.max_depth {
            return Err(JsonGuardError::NestingTooDeep);
        }
        if self.bump() != Some(b'[') {
            return Err(JsonGuardError::MalformedJson);
        }
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(());
        }
        loop {
            self.parse_value(depth)?;
            self.skip_ws();
            match self.bump() {
                Some(b',') => {}
                Some(b']') => return Ok(()),
                _ => return Err(JsonGuardError::MalformedJson),
            }
        }
    }

    fn parse_string(&mut self) -> Result<String, JsonGuardError> {
        if self.bump() != Some(b'"') {
            return Err(JsonGuardError::MalformedJson);
        }
        let mut out = String::new();
        let mut chunk_start = self.pos;
        loop {
            let Some(b) = self.peek() else {
                return Err(JsonGuardError::MalformedJson);
            };
            if b < 0x20 {
                return Err(JsonGuardError::MalformedJson);
            }
            if b == b'"' {
                let chunk = self
                    .text
                    .get(chunk_start..self.pos)
                    .ok_or(JsonGuardError::MalformedJson)?;
                out.push_str(chunk);
                self.pos += 1;
                return Ok(out);
            }
            if b == b'\\' {
                let chunk = self
                    .text
                    .get(chunk_start..self.pos)
                    .ok_or(JsonGuardError::MalformedJson)?;
                out.push_str(chunk);
                self.pos += 1;
                let escaped = self.parse_escape()?;
                out.push(escaped);
                chunk_start = self.pos;
            } else {
                self.pos += 1;
            }
        }
    }

    fn parse_escape(&mut self) -> Result<char, JsonGuardError> {
        match self.bump() {
            Some(b'"') => Ok('"'),
            Some(b'\\') => Ok('\\'),
            Some(b'/') => Ok('/'),
            Some(b'b') => Ok('\u{0008}'),
            Some(b'f') => Ok('\u{000C}'),
            Some(b'n') => Ok('\n'),
            Some(b'r') => Ok('\r'),
            Some(b't') => Ok('\t'),
            Some(b'u') => {
                let code = self.parse_hex4()?;
                if (0xD800..=0xDBFF).contains(&code) {
                    if self.bump() != Some(b'\\') || self.bump() != Some(b'u') {
                        return Err(JsonGuardError::MalformedJson);
                    }
                    let low = self.parse_hex4()?;
                    if !(0xDC00..=0xDFFF).contains(&low) {
                        return Err(JsonGuardError::MalformedJson);
                    }
                    let combined =
                        0x10000 + ((u32::from(code - 0xD800)) << 10) + u32::from(low - 0xDC00);
                    char::from_u32(combined).ok_or(JsonGuardError::MalformedJson)
                } else if (0xDC00..=0xDFFF).contains(&code) {
                    Err(JsonGuardError::MalformedJson)
                } else {
                    char::from_u32(u32::from(code)).ok_or(JsonGuardError::MalformedJson)
                }
            }
            _ => Err(JsonGuardError::MalformedJson),
        }
    }

    fn parse_hex4(&mut self) -> Result<u16, JsonGuardError> {
        let mut value: u16 = 0;
        for _ in 0..4 {
            let b = self.bump().ok_or(JsonGuardError::MalformedJson)?;
            let digit = match b {
                b'0'..=b'9' => u16::from(b - b'0'),
                b'a'..=b'f' => u16::from(b - b'a' + 10),
                b'A'..=b'F' => u16::from(b - b'A' + 10),
                _ => return Err(JsonGuardError::MalformedJson),
            };
            value = (value << 4) | digit;
        }
        Ok(value)
    }

    fn parse_number(&mut self) -> Result<(), JsonGuardError> {
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.bump() {
            Some(b'0') => {}
            Some(b'1'..=b'9') => {
                while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                    self.pos += 1;
                }
            }
            _ => return Err(JsonGuardError::MalformedJson),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !self.peek().is_some_and(|b| b.is_ascii_digit()) {
                return Err(JsonGuardError::MalformedJson);
            }
            while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !self.peek().is_some_and(|b| b.is_ascii_digit()) {
                return Err(JsonGuardError::MalformedJson);
            }
            while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                self.pos += 1;
            }
        }
        Ok(())
    }
}

/// Classification of an allowed JSON-RPC request for response sanitization.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AllowedRequestKind {
    Initialize,
    NotificationsInitialized,
    Ping,
    ToolsList,
    ThreadSend,
}

/// Result of evaluating a raw JSON-RPC 2.0 request against [`T3BridgeAllowlist`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterDecision {
    AllowForward {
        kind: AllowedRequestKind,
        canonical_body: Vec<u8>,
        audit: BridgeAuditEvent,
    },
    Deny {
        http_status: u16,
        jsonrpc_error_code: i64,
        jsonrpc_error_body: Vec<u8>,
        audit: BridgeAuditEvent,
    },
}

/// Exact single-tool check — no trimming, no case folding, no normalization.
fn is_allowed_tool_name(name: &str) -> bool {
    name == ALLOWED_TOOL_NAME
}

/// Exact delivery mode check for `t3_thread_send` (`"restart"` is explicitly denied).
fn is_allowed_send_mode(mode: &str) -> bool {
    matches!(mode, "auto" | "queue" | "steer")
}

/// Strict safe ASCII identifier check for `threadId` and `clientRequestId`.
fn is_safe_ascii_id(value: &str, max_bytes: usize) -> bool {
    !value.is_empty()
        && value.len() <= max_bytes
        && !value.contains("..")
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
}

fn is_valid_jsonrpc_id(val: &Value) -> bool {
    match val {
        Value::String(s) => s.len() <= 256 && !s.as_bytes().contains(&0),
        Value::Number(n) => n.is_i64() || n.is_u64(),
        _ => false,
    }
}

fn build_jsonrpc_error_bytes(id: Option<&Value>, code: i64, reason: AuditReason) -> Vec<u8> {
    let id_val = id.cloned().unwrap_or(Value::Null);
    let payload = json!({
        "jsonrpc": "2.0",
        "id": id_val,
        "error": {
            "code": code,
            "message": reason.as_str(),
        }
    });
    serde_json::to_vec(&payload).unwrap_or_else(|_| {
        br#"{"jsonrpc":"2.0","id":null,"error":{"code":-32003,"message":"policy_denied"}}"#.to_vec()
    })
}

/// Narrow fail-closed allowlist engine for Novie's T3 MCP bridge.
#[derive(Debug, Clone)]
pub struct T3BridgeAllowlist {
    config: AllowlistConfig,
}

impl Default for T3BridgeAllowlist {
    fn default() -> Self {
        Self::new(AllowlistConfig::default())
    }
}

impl T3BridgeAllowlist {
    #[must_use]
    pub const fn new(config: AllowlistConfig) -> Self {
        Self { config }
    }

    #[must_use]
    pub const fn config(&self) -> &AllowlistConfig {
        &self.config
    }

    /// Evaluate a raw JSON-RPC 2.0 request payload. Fails closed on any ambiguity,
    /// smuggling attempt, non-allowlisted method, non-allowlisted tool, or unexpected arg.
    #[must_use]
    pub fn evaluate_request_bytes(&self, raw: &[u8]) -> FilterDecision {
        if raw.len() > self.config.effective_max_body_bytes() {
            return deny_decision(
                413,
                None,
                JSONRPC_ERR_INVALID_REQUEST,
                AuditReason::RequestTooLarge,
                None,
                None,
                None,
                None,
            );
        }

        if let Err(err) = validate_raw_json_strict(raw, self.config.effective_max_json_depth()) {
            let (status, code, reason) = match err {
                JsonGuardError::InvalidUtf8 => {
                    (400, JSONRPC_ERR_PARSE_ERROR, AuditReason::InvalidUtf8)
                }
                JsonGuardError::MalformedJson => {
                    (400, JSONRPC_ERR_PARSE_ERROR, AuditReason::MalformedJson)
                }
                JsonGuardError::DuplicateKey => {
                    (400, JSONRPC_ERR_INVALID_REQUEST, AuditReason::DuplicateJsonKey)
                }
                JsonGuardError::NestingTooDeep => (
                    400,
                    JSONRPC_ERR_INVALID_REQUEST,
                    AuditReason::JsonNestingTooDeep,
                ),
            };
            return deny_decision(status, None, code, reason, None, None, None, None);
        }

        let value: Value = match serde_json::from_slice(raw) {
            Ok(v) => v,
            Err(_) => {
                return deny_decision(
                    400,
                    None,
                    JSONRPC_ERR_PARSE_ERROR,
                    AuditReason::MalformedJson,
                    None,
                    None,
                    None,
                    None,
                );
            }
        };

        if value.is_array() {
            return deny_decision(
                400,
                None,
                JSONRPC_ERR_INVALID_REQUEST,
                AuditReason::BatchRequestsForbidden,
                None,
                None,
                None,
                None,
            );
        }

        let Some(obj) = value.as_object() else {
            return deny_decision(
                400,
                None,
                JSONRPC_ERR_INVALID_REQUEST,
                AuditReason::RequestNotObject,
                None,
                None,
                None,
                None,
            );
        };

        let id_opt = obj.get("id");
        if let Some(id_val) = id_opt {
            if !is_valid_jsonrpc_id(id_val) {
                return deny_decision(
                    400,
                    None,
                    JSONRPC_ERR_INVALID_REQUEST,
                    AuditReason::InvalidRequestId,
                    None,
                    None,
                    None,
                    None,
                );
            }
        }

        for key in obj.keys() {
            if !matches!(key.as_str(), "jsonrpc" | "id" | "method" | "params") {
                return deny_decision(
                    400,
                    id_opt,
                    JSONRPC_ERR_INVALID_REQUEST,
                    AuditReason::UnknownTopLevelField,
                    None,
                    None,
                    None,
                    None,
                );
            }
        }

        if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return deny_decision(
                400,
                id_opt,
                JSONRPC_ERR_INVALID_REQUEST,
                AuditReason::InvalidJsonrpcVersion,
                None,
                None,
                None,
                None,
            );
        }

        let Some(method) = obj.get("method").and_then(Value::as_str) else {
            return deny_decision(
                400,
                id_opt,
                JSONRPC_ERR_INVALID_REQUEST,
                AuditReason::InvalidMethodChars,
                None,
                None,
                None,
                None,
            );
        };

        if method.is_empty()
            || method.len() > 128
            || !method.bytes().all(|b| (0x21..=0x7E).contains(&b))
        {
            return deny_decision(
                400,
                id_opt,
                JSONRPC_ERR_INVALID_REQUEST,
                AuditReason::InvalidMethodChars,
                Some(sanitize_audit_label(method)),
                None,
                None,
                None,
            );
        }

        let params_opt = obj.get("params");

        match method {
            "initialize" => self.evaluate_initialize(id_opt, params_opt),
            "notifications/initialized" => {
                self.evaluate_notifications_initialized(id_opt, params_opt)
            }
            "ping" => self.evaluate_ping(id_opt, params_opt),
            "tools/list" => self.evaluate_tools_list(id_opt, params_opt),
            "tools/call" => self.evaluate_tools_call(id_opt, params_opt),
            _ => deny_decision(
                403,
                id_opt,
                JSONRPC_ERR_METHOD_NOT_FOUND,
                AuditReason::MethodNotAllowed,
                Some(sanitize_audit_label(method)),
                None,
                None,
                None,
            ),
        }
    }

    fn evaluate_initialize(
        &self,
        id_opt: Option<&Value>,
        params_opt: Option<&Value>,
    ) -> FilterDecision {
        let Some(id_val) = id_opt else {
            return deny_decision(
                400,
                None,
                JSONRPC_ERR_INVALID_REQUEST,
                AuditReason::MissingRequestId,
                Some("initialize".to_owned()),
                None,
                None,
                None,
            );
        };

        let mut canonical_params = Map::new();
        if let Some(params) = params_opt {
            let Some(pobj) = params.as_object() else {
                return deny_decision(
                    400,
                    Some(id_val),
                    JSONRPC_ERR_INVALID_PARAMS,
                    AuditReason::InvalidParams,
                    Some("initialize".to_owned()),
                    None,
                    None,
                    None,
                );
            };
            for (k, v) in pobj {
                match k.as_str() {
                    "protocolVersion" => {
                        let Some(ver) = v.as_str() else {
                            return deny_decision(
                                400,
                                Some(id_val),
                                JSONRPC_ERR_INVALID_PARAMS,
                                AuditReason::InvalidParams,
                                Some("initialize".to_owned()),
                                None,
                                None,
                                None,
                            );
                        };
                        if ver.is_empty()
                            || ver.len() > 32
                            || !ver
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_'))
                        {
                            return deny_decision(
                                400,
                                Some(id_val),
                                JSONRPC_ERR_INVALID_PARAMS,
                                AuditReason::InvalidParams,
                                Some("initialize".to_owned()),
                                None,
                                None,
                                None,
                            );
                        }
                        canonical_params.insert(k.clone(), Value::String(ver.to_owned()));
                    }
                    "clientInfo" => {
                        if !v.is_object() {
                            return deny_decision(
                                400,
                                Some(id_val),
                                JSONRPC_ERR_INVALID_PARAMS,
                                AuditReason::InvalidParams,
                                Some("initialize".to_owned()),
                                None,
                                None,
                                None,
                            );
                        }
                        canonical_params.insert(k.clone(), v.clone());
                    }
                    "capabilities" => {
                        if !v.is_object() {
                            return deny_decision(
                                400,
                                Some(id_val),
                                JSONRPC_ERR_INVALID_PARAMS,
                                AuditReason::InvalidParams,
                                Some("initialize".to_owned()),
                                None,
                                None,
                                None,
                            );
                        }
                        // Strip client-offered roots/sampling/elicitation capabilities.
                        canonical_params.insert(k.clone(), Value::Object(Map::new()));
                    }
                    _ => {
                        return deny_decision(
                            400,
                            Some(id_val),
                            JSONRPC_ERR_INVALID_PARAMS,
                            AuditReason::UnknownParamsField,
                            Some("initialize".to_owned()),
                            None,
                            None,
                            None,
                        );
                    }
                }
            }
        }

        let canonical = json!({
            "jsonrpc": "2.0",
            "id": id_val,
            "method": "initialize",
            "params": Value::Object(canonical_params),
        });
        allow_forward(
            AllowedRequestKind::Initialize,
            &canonical,
            BridgeAuditEvent {
                decision: AuditDecision::Allow,
                method: Some("initialize".to_owned()),
                tool_name: None,
                reason: AuditReason::AllowedInitialize,
                thread_id_sha256_prefix: None,
                message_bytes: None,
            },
        )
    }

    fn evaluate_notifications_initialized(
        &self,
        id_opt: Option<&Value>,
        params_opt: Option<&Value>,
    ) -> FilterDecision {
        if id_opt.is_some() {
            return deny_decision(
                400,
                id_opt,
                JSONRPC_ERR_INVALID_REQUEST,
                AuditReason::NotificationHasId,
                Some("notifications/initialized".to_owned()),
                None,
                None,
                None,
            );
        }

        if let Some(params) = params_opt {
            let empty_obj = params.as_object().is_some_and(Map::is_empty);
            if !empty_obj {
                return deny_decision(
                    400,
                    None,
                    JSONRPC_ERR_INVALID_PARAMS,
                    AuditReason::InvalidParams,
                    Some("notifications/initialized".to_owned()),
                    None,
                    None,
                    None,
                );
            }
        }

        let canonical = json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized",
        });
        allow_forward(
            AllowedRequestKind::NotificationsInitialized,
            &canonical,
            BridgeAuditEvent {
                decision: AuditDecision::Allow,
                method: Some("notifications/initialized".to_owned()),
                tool_name: None,
                reason: AuditReason::AllowedNotificationsInitialized,
                thread_id_sha256_prefix: None,
                message_bytes: None,
            },
        )
    }

    fn evaluate_ping(&self, id_opt: Option<&Value>, params_opt: Option<&Value>) -> FilterDecision {
        let Some(id_val) = id_opt else {
            return deny_decision(
                400,
                None,
                JSONRPC_ERR_INVALID_REQUEST,
                AuditReason::MissingRequestId,
                Some("ping".to_owned()),
                None,
                None,
                None,
            );
        };

        if let Some(params) = params_opt {
            let empty_obj = params.as_object().is_some_and(Map::is_empty);
            if !empty_obj {
                return deny_decision(
                    400,
                    Some(id_val),
                    JSONRPC_ERR_INVALID_PARAMS,
                    AuditReason::InvalidParams,
                    Some("ping".to_owned()),
                    None,
                    None,
                    None,
                );
            }
        }

        let canonical = json!({
            "jsonrpc": "2.0",
            "id": id_val,
            "method": "ping",
        });
        allow_forward(
            AllowedRequestKind::Ping,
            &canonical,
            BridgeAuditEvent {
                decision: AuditDecision::Allow,
                method: Some("ping".to_owned()),
                tool_name: None,
                reason: AuditReason::AllowedPing,
                thread_id_sha256_prefix: None,
                message_bytes: None,
            },
        )
    }

    fn evaluate_tools_list(
        &self,
        id_opt: Option<&Value>,
        params_opt: Option<&Value>,
    ) -> FilterDecision {
        let Some(id_val) = id_opt else {
            return deny_decision(
                400,
                None,
                JSONRPC_ERR_INVALID_REQUEST,
                AuditReason::MissingRequestId,
                Some("tools/list".to_owned()),
                None,
                None,
                None,
            );
        };

        let mut canonical_params = Map::new();
        if let Some(params) = params_opt {
            let Some(pobj) = params.as_object() else {
                return deny_decision(
                    400,
                    Some(id_val),
                    JSONRPC_ERR_INVALID_PARAMS,
                    AuditReason::InvalidParams,
                    Some("tools/list".to_owned()),
                    None,
                    None,
                    None,
                );
            };
            for (k, v) in pobj {
                if k != "cursor" {
                    return deny_decision(
                        400,
                        Some(id_val),
                        JSONRPC_ERR_INVALID_PARAMS,
                        AuditReason::UnknownParamsField,
                        Some("tools/list".to_owned()),
                        None,
                        None,
                        None,
                    );
                }
                let Some(cursor) = v.as_str() else {
                    return deny_decision(
                        400,
                        Some(id_val),
                        JSONRPC_ERR_INVALID_PARAMS,
                        AuditReason::InvalidParams,
                        Some("tools/list".to_owned()),
                        None,
                        None,
                        None,
                    );
                };
                if cursor.is_empty()
                    || cursor.len() > MAX_CURSOR_BYTES
                    || !cursor.bytes().all(|b| (0x21..=0x7E).contains(&b))
                {
                    return deny_decision(
                        400,
                        Some(id_val),
                        JSONRPC_ERR_INVALID_PARAMS,
                        AuditReason::InvalidParams,
                        Some("tools/list".to_owned()),
                        None,
                        None,
                        None,
                    );
                }
                canonical_params.insert("cursor".to_owned(), Value::String(cursor.to_owned()));
            }
        }

        let canonical = if canonical_params.is_empty() {
            json!({
                "jsonrpc": "2.0",
                "id": id_val,
                "method": "tools/list",
            })
        } else {
            json!({
                "jsonrpc": "2.0",
                "id": id_val,
                "method": "tools/list",
                "params": Value::Object(canonical_params),
            })
        };
        allow_forward(
            AllowedRequestKind::ToolsList,
            &canonical,
            BridgeAuditEvent {
                decision: AuditDecision::Allow,
                method: Some("tools/list".to_owned()),
                tool_name: None,
                reason: AuditReason::AllowedToolsList,
                thread_id_sha256_prefix: None,
                message_bytes: None,
            },
        )
    }

    fn evaluate_tools_call(
        &self,
        id_opt: Option<&Value>,
        params_opt: Option<&Value>,
    ) -> FilterDecision {
        let Some(id_val) = id_opt else {
            return deny_decision(
                400,
                None,
                JSONRPC_ERR_INVALID_REQUEST,
                AuditReason::MissingRequestId,
                Some("tools/call".to_owned()),
                None,
                None,
                None,
            );
        };

        let Some(pobj) = params_opt.and_then(Value::as_object) else {
            return deny_decision(
                400,
                Some(id_val),
                JSONRPC_ERR_INVALID_PARAMS,
                AuditReason::InvalidParams,
                Some("tools/call".to_owned()),
                None,
                None,
                None,
            );
        };

        for key in pobj.keys() {
            if !matches!(key.as_str(), "name" | "arguments") {
                return deny_decision(
                    403,
                    Some(id_val),
                    JSONRPC_ERR_INVALID_PARAMS,
                    AuditReason::UnknownParamsField,
                    Some("tools/call".to_owned()),
                    pobj.get("name")
                        .and_then(Value::as_str)
                        .map(sanitize_audit_label),
                    None,
                    None,
                );
            }
        }

        let Some(tool_name) = pobj.get("name").and_then(Value::as_str) else {
            return deny_decision(
                403,
                Some(id_val),
                JSONRPC_ERR_POLICY_DENIED,
                AuditReason::ToolNotAllowed,
                Some("tools/call".to_owned()),
                None,
                None,
                None,
            );
        };

        if !is_allowed_tool_name(tool_name) {
            return deny_decision(
                403,
                Some(id_val),
                JSONRPC_ERR_POLICY_DENIED,
                AuditReason::ToolNotAllowed,
                Some("tools/call".to_owned()),
                Some(sanitize_audit_label(tool_name)),
                None,
                None,
            );
        }

        let Some(args) = pobj.get("arguments").and_then(Value::as_object) else {
            return deny_decision(
                400,
                Some(id_val),
                JSONRPC_ERR_INVALID_PARAMS,
                AuditReason::InvalidParams,
                Some("tools/call".to_owned()),
                Some(ALLOWED_TOOL_NAME.to_owned()),
                None,
                None,
            );
        };

        // Closed schema: ONLY threadId, message, mode, clientRequestId.
        for key in args.keys() {
            if !matches!(
                key.as_str(),
                "threadId" | "message" | "mode" | "clientRequestId"
            ) {
                return deny_decision(
                    403,
                    Some(id_val),
                    JSONRPC_ERR_POLICY_DENIED,
                    AuditReason::ArgumentNotAllowed,
                    Some("tools/call".to_owned()),
                    Some(ALLOWED_TOOL_NAME.to_owned()),
                    None,
                    None,
                );
            }
        }

        // Required: threadId
        let Some(thread_id) = args.get("threadId").and_then(Value::as_str) else {
            return deny_decision(
                400,
                Some(id_val),
                JSONRPC_ERR_INVALID_PARAMS,
                AuditReason::InvalidThreadId,
                Some("tools/call".to_owned()),
                Some(ALLOWED_TOOL_NAME.to_owned()),
                None,
                None,
            );
        };
        if !is_safe_ascii_id(thread_id, MAX_THREAD_ID_BYTES) {
            return deny_decision(
                400,
                Some(id_val),
                JSONRPC_ERR_INVALID_PARAMS,
                AuditReason::InvalidThreadId,
                Some("tools/call".to_owned()),
                Some(ALLOWED_TOOL_NAME.to_owned()),
                None,
                None,
            );
        }
        let thread_hash = thread_id_sha256_prefix(thread_id);

        if self.config.blocked_thread_ids.contains(thread_id) {
            return deny_decision(
                403,
                Some(id_val),
                JSONRPC_ERR_POLICY_DENIED,
                AuditReason::ThreadIdBlocked,
                Some("tools/call".to_owned()),
                Some(ALLOWED_TOOL_NAME.to_owned()),
                Some(thread_hash),
                None,
            );
        }
        if let Some(allowed_threads) = &self.config.allowed_thread_ids {
            if !allowed_threads.contains(thread_id) {
                return deny_decision(
                    403,
                    Some(id_val),
                    JSONRPC_ERR_POLICY_DENIED,
                    AuditReason::ThreadIdNotAllowed,
                    Some("tools/call".to_owned()),
                    Some(ALLOWED_TOOL_NAME.to_owned()),
                    Some(thread_hash),
                    None,
                );
            }
        }

        // Required: message
        let Some(message) = args.get("message").and_then(Value::as_str) else {
            return deny_decision(
                400,
                Some(id_val),
                JSONRPC_ERR_INVALID_PARAMS,
                AuditReason::InvalidMessage,
                Some("tools/call".to_owned()),
                Some(ALLOWED_TOOL_NAME.to_owned()),
                Some(thread_hash),
                None,
            );
        };
        if message.is_empty()
            || message.len() > self.config.effective_max_message_bytes()
            || message.as_bytes().contains(&0)
        {
            return deny_decision(
                400,
                Some(id_val),
                JSONRPC_ERR_INVALID_PARAMS,
                AuditReason::InvalidMessage,
                Some("tools/call".to_owned()),
                Some(ALLOWED_TOOL_NAME.to_owned()),
                Some(thread_hash),
                Some(message.len()),
            );
        }
        let msg_bytes = message.len();

        let mut canonical_args = Map::new();
        canonical_args.insert("threadId".to_owned(), Value::String(thread_id.to_owned()));
        canonical_args.insert("message".to_owned(), Value::String(message.to_owned()));

        // Optional: mode ("auto" | "queue" | "steer" ONLY; "restart" is DENIED)
        if let Some(mode_val) = args.get("mode") {
            let Some(mode) = mode_val.as_str() else {
                return deny_decision(
                    403,
                    Some(id_val),
                    JSONRPC_ERR_POLICY_DENIED,
                    AuditReason::SendModeNotAllowed,
                    Some("tools/call".to_owned()),
                    Some(ALLOWED_TOOL_NAME.to_owned()),
                    Some(thread_hash),
                    Some(msg_bytes),
                );
            };
            if !is_allowed_send_mode(mode) {
                return deny_decision(
                    403,
                    Some(id_val),
                    JSONRPC_ERR_POLICY_DENIED,
                    AuditReason::SendModeNotAllowed,
                    Some("tools/call".to_owned()),
                    Some(ALLOWED_TOOL_NAME.to_owned()),
                    Some(thread_hash),
                    Some(msg_bytes),
                );
            }
            canonical_args.insert("mode".to_owned(), Value::String(mode.to_owned()));
        }

        // Optional: clientRequestId
        if let Some(req_id_val) = args.get("clientRequestId") {
            let Some(req_id) = req_id_val.as_str() else {
                return deny_decision(
                    400,
                    Some(id_val),
                    JSONRPC_ERR_INVALID_PARAMS,
                    AuditReason::InvalidClientRequestId,
                    Some("tools/call".to_owned()),
                    Some(ALLOWED_TOOL_NAME.to_owned()),
                    Some(thread_hash),
                    Some(msg_bytes),
                );
            };
            if !is_safe_ascii_id(req_id, MAX_CLIENT_REQUEST_ID_BYTES) {
                return deny_decision(
                    400,
                    Some(id_val),
                    JSONRPC_ERR_INVALID_PARAMS,
                    AuditReason::InvalidClientRequestId,
                    Some("tools/call".to_owned()),
                    Some(ALLOWED_TOOL_NAME.to_owned()),
                    Some(thread_hash),
                    Some(msg_bytes),
                );
            }
            canonical_args.insert(
                "clientRequestId".to_owned(),
                Value::String(req_id.to_owned()),
            );
        }

        let canonical = json!({
            "jsonrpc": "2.0",
            "id": id_val,
            "method": "tools/call",
            "params": {
                "name": ALLOWED_TOOL_NAME,
                "arguments": Value::Object(canonical_args),
            }
        });

        allow_forward(
            AllowedRequestKind::ThreadSend,
            &canonical,
            BridgeAuditEvent {
                decision: AuditDecision::Allow,
                method: Some("tools/call".to_owned()),
                tool_name: Some(ALLOWED_TOOL_NAME.to_owned()),
                reason: AuditReason::AllowedThreadSend,
                thread_id_sha256_prefix: Some(thread_hash),
                message_bytes: Some(msg_bytes),
            },
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn deny_decision(
    http_status: u16,
    id: Option<&Value>,
    code: i64,
    reason: AuditReason,
    method: Option<String>,
    tool_name: Option<String>,
    thread_id_sha256_prefix: Option<String>,
    message_bytes: Option<usize>,
) -> FilterDecision {
    FilterDecision::Deny {
        http_status,
        jsonrpc_error_code: code,
        jsonrpc_error_body: build_jsonrpc_error_bytes(id, code, reason),
        audit: BridgeAuditEvent {
            decision: AuditDecision::Deny,
            method,
            tool_name,
            reason,
            thread_id_sha256_prefix,
            message_bytes,
        },
    }
}

fn allow_forward(
    kind: AllowedRequestKind,
    canonical: &Value,
    audit: BridgeAuditEvent,
) -> FilterDecision {
    match serde_json::to_vec(canonical) {
        Ok(canonical_body) => FilterDecision::AllowForward {
            kind,
            canonical_body,
            audit,
        },
        Err(_) => deny_decision(
            500,
            None,
            JSONRPC_ERR_INVALID_REQUEST,
            AuditReason::MalformedJson,
            audit.method,
            audit.tool_name,
            audit.thread_id_sha256_prefix,
            audit.message_bytes,
        ),
    }
}

/// Narrowed JSON Schema advertised for `t3_thread_send` in sanitized `tools/list` responses.
#[must_use]
pub fn narrowed_t3_thread_send_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["threadId", "message"],
        "properties": {
            "threadId": {
                "type": "string",
                "minLength": 1,
                "maxLength": MAX_THREAD_ID_BYTES,
                "description": "Target T3 thread identifier."
            },
            "message": {
                "type": "string",
                "minLength": 1,
                "maxLength": MAX_MESSAGE_BYTES,
                "description": "Message text to send to the thread."
            },
            "mode": {
                "type": "string",
                "enum": ["auto", "queue", "steer"],
                "description": "Delivery mode (auto, queue, or steer; restart is forbidden)."
            },
            "clientRequestId": {
                "type": "string",
                "minLength": 1,
                "maxLength": MAX_CLIENT_REQUEST_ID_BYTES,
                "description": "Optional idempotency key."
            }
        }
    })
}

/// Errors while sanitizing an upstream JSON-RPC or SSE response (always fail closed).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SanitizeError {
    InvalidUtf8,
    MalformedJson,
    MalformedResponseShape,
    EmptySsePayload,
}

/// Sanitize an upstream `initialize` JSON-RPC response, stripping every capability except
/// `tools: { listChanged: false }`.
pub fn sanitize_initialize_response_value(mut value: Value) -> Result<Value, SanitizeError> {
    let Some(obj) = value.as_object_mut() else {
        return Err(SanitizeError::MalformedResponseShape);
    };
    if obj.contains_key("error") && !obj.contains_key("result") {
        return Ok(value);
    }
    let Some(result) = obj.get_mut("result").and_then(Value::as_object_mut) else {
        return Err(SanitizeError::MalformedResponseShape);
    };
    result.insert(
        "capabilities".to_owned(),
        json!({ "tools": { "listChanged": false } }),
    );
    Ok(value)
}

/// Sanitize an upstream `tools/list` JSON-RPC response, keeping ONLY exact `"t3_thread_send"`
/// and replacing its `inputSchema` with [`narrowed_t3_thread_send_schema`].
pub fn sanitize_tools_list_response_value(mut value: Value) -> Result<Value, SanitizeError> {
    let Some(obj) = value.as_object_mut() else {
        return Err(SanitizeError::MalformedResponseShape);
    };
    if obj.contains_key("error") && !obj.contains_key("result") {
        return Ok(value);
    }
    let Some(result) = obj.get_mut("result").and_then(Value::as_object_mut) else {
        return Err(SanitizeError::MalformedResponseShape);
    };
    let Some(tools) = result.get("tools").and_then(Value::as_array) else {
        return Err(SanitizeError::MalformedResponseShape);
    };

    let mut filtered = Vec::new();
    for tool in tools {
        let Some(tool_obj) = tool.as_object() else {
            continue;
        };
        if tool_obj.get("name").and_then(Value::as_str) == Some(ALLOWED_TOOL_NAME) {
            let mut safe_tool = Map::new();
            safe_tool.insert("name".to_owned(), Value::String(ALLOWED_TOOL_NAME.to_owned()));
            if let Some(desc) = tool_obj.get("description").and_then(Value::as_str) {
                safe_tool.insert("description".to_owned(), Value::String(desc.to_owned()));
            }
            safe_tool.insert("inputSchema".to_owned(), narrowed_t3_thread_send_schema());
            filtered.push(Value::Object(safe_tool));
            break;
        }
    }

    let keep_cursor = if filtered.is_empty() {
        result
            .get("nextCursor")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
    } else {
        None
    };

    result.clear();
    result.insert("tools".to_owned(), Value::Array(filtered));
    if let Some(cursor) = keep_cursor {
        result.insert("nextCursor".to_owned(), Value::String(cursor));
    }

    Ok(value)
}

/// Sanitize raw upstream response bytes (JSON or SSE `text/event-stream`) according to
/// the allowed request kind. Fails closed on unparseable or unexpected structures.
pub fn sanitize_upstream_response_bytes(
    kind: AllowedRequestKind,
    is_sse: bool,
    body: &[u8],
) -> Result<Vec<u8>, SanitizeError> {
    match kind {
        AllowedRequestKind::Initialize | AllowedRequestKind::ToolsList => {
            if is_sse {
                sanitize_sse_response_bytes(kind, body)
            } else {
                let parsed: Value =
                    serde_json::from_slice(body).map_err(|_| SanitizeError::MalformedJson)?;
                let sanitized = match kind {
                    AllowedRequestKind::Initialize => sanitize_initialize_response_value(parsed)?,
                    AllowedRequestKind::ToolsList => sanitize_tools_list_response_value(parsed)?,
                    _ => parsed,
                };
                serde_json::to_vec(&sanitized).map_err(|_| SanitizeError::MalformedJson)
            }
        }
        AllowedRequestKind::NotificationsInitialized
        | AllowedRequestKind::Ping
        | AllowedRequestKind::ThreadSend => Ok(body.to_vec()),
    }
}

fn sanitize_sse_response_bytes(
    kind: AllowedRequestKind,
    body: &[u8],
) -> Result<Vec<u8>, SanitizeError> {
    let text = std::str::from_utf8(body).map_err(|_| SanitizeError::InvalidUtf8)?;
    let normalized = text.replace("\r\n", "\n");
    let mut out = String::new();
    let mut data_events_seen: usize = 0;

    for raw_block in normalized.split("\n\n") {
        let mut event_name: Option<&str> = None;
        let mut event_id: Option<&str> = None;
        let mut data_lines: Vec<&str> = Vec::new();

        for line in raw_block.lines() {
            if line.is_empty() || line.starts_with(':') {
                continue;
            }
            if let Some(rest) = line.strip_prefix("event:") {
                let trimmed = rest.trim();
                if !trimmed.is_empty() && trimmed.bytes().all(|b| (0x21..=0x7E).contains(&b)) {
                    event_name = Some(trimmed);
                }
            } else if let Some(rest) = line.strip_prefix("id:") {
                let trimmed = rest.trim();
                if !trimmed.is_empty() && trimmed.bytes().all(|b| (0x21..=0x7E).contains(&b)) {
                    event_id = Some(trimmed);
                }
            } else if let Some(rest) = line.strip_prefix("data:") {
                let payload = rest.strip_prefix(' ').unwrap_or(rest);
                data_lines.push(payload);
            }
        }

        if data_lines.is_empty() {
            continue;
        }
        data_events_seen += 1;
        let joined = data_lines.join("\n");
        let parsed: Value =
            serde_json::from_str(&joined).map_err(|_| SanitizeError::MalformedJson)?;
        let sanitized = match kind {
            AllowedRequestKind::Initialize => sanitize_initialize_response_value(parsed)?,
            AllowedRequestKind::ToolsList => sanitize_tools_list_response_value(parsed)?,
            _ => parsed,
        };
        let encoded =
            serde_json::to_string(&sanitized).map_err(|_| SanitizeError::MalformedJson)?;

        if let Some(ev) = event_name {
            let _ = writeln!(out, "event: {ev}");
        }
        if let Some(id) = event_id {
            let _ = writeln!(out, "id: {id}");
        }
        let _ = writeln!(out, "data: {encoded}\n");
    }

    if data_events_seen == 0 {
        return Err(SanitizeError::EmptySsePayload);
    }

    Ok(out.into_bytes())
}

/// Extract the first JSON-RPC payload line from an SSE stream (for stdio-filter mode).
fn extract_first_sse_json_line(body: &[u8]) -> Result<String, SanitizeError> {
    let text = std::str::from_utf8(body).map_err(|_| SanitizeError::InvalidUtf8)?;
    let normalized = text.replace("\r\n", "\n");
    for raw_block in normalized.split("\n\n") {
        let mut data_lines: Vec<&str> = Vec::new();
        for line in raw_block.lines() {
            if let Some(rest) = line.strip_prefix("data:") {
                data_lines.push(rest.strip_prefix(' ').unwrap_or(rest));
            }
        }
        if !data_lines.is_empty() {
            let joined = data_lines.join("\n");
            let parsed: Value =
                serde_json::from_str(&joined).map_err(|_| SanitizeError::MalformedJson)?;
            return serde_json::to_string(&parsed).map_err(|_| SanitizeError::MalformedJson);
        }
    }
    Err(SanitizeError::EmptySsePayload)
}

// ---------------------------------------------------------------------------
// HTTP/1.1 Parsing, Safe Header Forwarding, & Loopback Reverse Proxy
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
struct SafeForwardedHeaders {
    authorization: Option<String>,
    mcp_session_id: Option<String>,
    mcp_protocol_version: Option<String>,
    accept: Option<String>,
}

#[derive(Debug)]
struct ParsedIncomingHttp {
    method: String,
    headers: SafeForwardedHeaders,
    body: Vec<u8>,
}

#[derive(Debug)]
struct HttpReject {
    status: u16,
    reason: AuditReason,
    jsonrpc_code: i64,
}

fn is_valid_http_token(s: &str) -> bool {
    !s.is_empty()
        && s.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}

fn is_safe_header_value(v: &str, max_len: usize) -> bool {
    !v.is_empty()
        && v.len() <= max_len
        && v.bytes()
            .all(|b| b == b'\t' || (0x20..=0x7E).contains(&b))
}

fn is_safe_session_id(v: &str) -> bool {
    !v.is_empty() && v.len() <= 256 && v.bytes().all(|b| (0x21..=0x7E).contains(&b))
}

fn is_json_content_type(ct: &str) -> bool {
    let media_type = ct.split(';').next().map_or("", str::trim);
    media_type.eq_ignore_ascii_case("application/json")
}

fn is_sse_content_type(ct: &str) -> bool {
    let media_type = ct.split(';').next().map_or("", str::trim);
    media_type.eq_ignore_ascii_case("text/event-stream")
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn read_incoming_http_request(
    stream: &mut TcpStream,
    expected_path: &str,
    max_body_bytes: usize,
) -> Result<ParsedIncomingHttp, HttpReject> {
    let mut buf: Vec<u8> = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];

    let header_end = loop {
        if let Some(pos) = find_header_end(&buf) {
            break pos;
        }
        if buf.len() >= MAX_HTTP_HEADER_BYTES {
            return Err(HttpReject {
                status: 431,
                reason: AuditReason::HttpHeaderRejected,
                jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
            });
        }
        match stream.read(&mut chunk) {
            Ok(0) => {
                return Err(HttpReject {
                    status: 400,
                    reason: AuditReason::HttpFramingRejected,
                    jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
                });
            }
            Ok(n) => {
                if let Some(slice) = chunk.get(..n) {
                    buf.extend_from_slice(slice);
                }
            }
            Err(_) => {
                return Err(HttpReject {
                    status: 408,
                    reason: AuditReason::HttpFramingRejected,
                    jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
                });
            }
        }
    };

    if header_end > MAX_HTTP_HEADER_BYTES {
        return Err(HttpReject {
            status: 431,
            reason: AuditReason::HttpHeaderRejected,
            jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
        });
    }

    let header_bytes = buf.get(..header_end).ok_or(HttpReject {
        status: 400,
        reason: AuditReason::HttpFramingRejected,
        jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
    })?;
    let header_str = std::str::from_utf8(header_bytes).map_err(|_| HttpReject {
        status: 400,
        reason: AuditReason::InvalidUtf8,
        jsonrpc_code: JSONRPC_ERR_PARSE_ERROR,
    })?;

    let mut lines = header_str.split("\r\n");
    let request_line = lines.next().ok_or(HttpReject {
        status: 400,
        reason: AuditReason::HttpFramingRejected,
        jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
    })?;
    if request_line.len() > 2048 {
        return Err(HttpReject {
            status: 414,
            reason: AuditReason::HttpPathNotAllowed,
            jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
        });
    }

    let mut parts = request_line.split(' ');
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    let version = parts.next().unwrap_or("");
    if parts.next().is_some() || version != "HTTP/1.1" {
        return Err(HttpReject {
            status: 400,
            reason: AuditReason::HttpFramingRejected,
            jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
        });
    }

    if !matches!(method, "POST" | "DELETE") {
        return Err(HttpReject {
            status: 405,
            reason: AuditReason::HttpMethodNotAllowed,
            jsonrpc_code: JSONRPC_ERR_METHOD_NOT_FOUND,
        });
    }

    if target != expected_path {
        return Err(HttpReject {
            status: 403,
            reason: AuditReason::HttpPathNotAllowed,
            jsonrpc_code: JSONRPC_ERR_POLICY_DENIED,
        });
    }

    let mut content_length: Option<usize> = None;
    let mut content_type: Option<String> = None;
    let mut forwarded = SafeForwardedHeaders::default();
    let mut seen_host = false;
    let mut header_count: usize = 0;

    for line in lines {
        header_count += 1;
        if header_count > MAX_HTTP_HEADERS
            || line.starts_with(' ')
            || line.starts_with('\t')
            || line.contains('\r')
            || line.contains('\n')
        {
            return Err(HttpReject {
                status: 400,
                reason: AuditReason::HttpHeaderRejected,
                jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
            });
        }
        let Some((raw_name, raw_val)) = line.split_once(':') else {
            return Err(HttpReject {
                status: 400,
                reason: AuditReason::HttpHeaderRejected,
                jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
            });
        };
        if !is_valid_http_token(raw_name) {
            return Err(HttpReject {
                status: 400,
                reason: AuditReason::HttpHeaderRejected,
                jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
            });
        }
        let val = raw_val.trim();
        let lower = raw_name.to_ascii_lowercase();

        match lower.as_str() {
            "transfer-encoding" => {
                // Reject ALL Transfer-Encoding (blocks chunked & dual CL+TE smuggling).
                return Err(HttpReject {
                    status: 400,
                    reason: AuditReason::HttpFramingRejected,
                    jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
                });
            }
            "upgrade" => {
                // Reject WebSocket / h2c upgrades.
                return Err(HttpReject {
                    status: 400,
                    reason: AuditReason::HttpHeaderRejected,
                    jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
                });
            }
            "content-length" => {
                if content_length.is_some()
                    || val.is_empty()
                    || !val.bytes().all(|b| b.is_ascii_digit())
                {
                    return Err(HttpReject {
                        status: 400,
                        reason: AuditReason::HttpFramingRejected,
                        jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
                    });
                }
                let parsed = val.parse::<usize>().map_err(|_| HttpReject {
                    status: 413,
                    reason: AuditReason::RequestTooLarge,
                    jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
                })?;
                if parsed > max_body_bytes {
                    return Err(HttpReject {
                        status: 413,
                        reason: AuditReason::RequestTooLarge,
                        jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
                    });
                }
                content_length = Some(parsed);
            }
            "content-type" => {
                if content_type.is_some() || !is_safe_header_value(val, 256) {
                    return Err(HttpReject {
                        status: 400,
                        reason: AuditReason::HttpHeaderRejected,
                        jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
                    });
                }
                content_type = Some(val.to_owned());
            }
            "authorization" => {
                if forwarded.authorization.is_some() || !is_safe_header_value(val, 4096) {
                    return Err(HttpReject {
                        status: 400,
                        reason: AuditReason::HttpHeaderRejected,
                        jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
                    });
                }
                forwarded.authorization = Some(val.to_owned());
            }
            "mcp-session-id" => {
                if forwarded.mcp_session_id.is_some() || !is_safe_session_id(val) {
                    return Err(HttpReject {
                        status: 400,
                        reason: AuditReason::HttpHeaderRejected,
                        jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
                    });
                }
                forwarded.mcp_session_id = Some(val.to_owned());
            }
            "mcp-protocol-version" => {
                if forwarded.mcp_protocol_version.is_some()
                    || val.is_empty()
                    || val.len() > 32
                    || !val
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_'))
                {
                    return Err(HttpReject {
                        status: 400,
                        reason: AuditReason::HttpHeaderRejected,
                        jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
                    });
                }
                forwarded.mcp_protocol_version = Some(val.to_owned());
            }
            "accept" => {
                if forwarded.accept.is_some() || !is_safe_header_value(val, 256) {
                    return Err(HttpReject {
                        status: 400,
                        reason: AuditReason::HttpHeaderRejected,
                        jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
                    });
                }
                forwarded.accept = Some(val.to_owned());
            }
            "host" => {
                if seen_host || !is_safe_header_value(val, 256) {
                    return Err(HttpReject {
                        status: 400,
                        reason: AuditReason::HttpHeaderRejected,
                        jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
                    });
                }
                seen_host = true;
                // Intentionally NOT forwarded; upstream Host is synthesized from LoopbackUpstream.
            }
            _ => {
                // Strip all non-allowlisted headers (Cookie, X-Forwarded-*, Forwarded, etc.).
            }
        }
    }

    if !seen_host {
        return Err(HttpReject {
            status: 400,
            reason: AuditReason::HttpHeaderRejected,
            jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
        });
    }

    let body_start = header_end + 4;
    let body_prefix = buf.get(body_start..).unwrap_or(&[]);

    if method == "DELETE" {
        if forwarded.mcp_session_id.is_none() {
            return Err(HttpReject {
                status: 400,
                reason: AuditReason::HttpHeaderRejected,
                jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
            });
        }
        if content_length.unwrap_or(0) != 0 || !body_prefix.is_empty() {
            return Err(HttpReject {
                status: 400,
                reason: AuditReason::HttpFramingRejected,
                jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
            });
        }
        return Ok(ParsedIncomingHttp {
            method: method.to_owned(),
            headers: forwarded,
            body: Vec::new(),
        });
    }

    // Method == POST
    let Some(ct) = content_type.as_deref() else {
        return Err(HttpReject {
            status: 415,
            reason: AuditReason::HttpContentTypeRejected,
            jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
        });
    };
    if !is_json_content_type(ct) {
        return Err(HttpReject {
            status: 415,
            reason: AuditReason::HttpContentTypeRejected,
            jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
        });
    }

    let Some(expected_len) = content_length else {
        return Err(HttpReject {
            status: 411,
            reason: AuditReason::HttpFramingRejected,
            jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
        });
    };

    if body_prefix.len() > expected_len {
        // Reject pipelined / smuggled trailing bytes past Content-Length.
        return Err(HttpReject {
            status: 400,
            reason: AuditReason::HttpFramingRejected,
            jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
        });
    }

    let mut body = Vec::with_capacity(expected_len);
    body.extend_from_slice(body_prefix);
    while body.len() < expected_len {
        let remaining = expected_len - body.len();
        let to_read = remaining.min(chunk.len());
        let Some(target_buf) = chunk.get_mut(..to_read) else {
            break;
        };
        match stream.read(target_buf) {
            Ok(0) => {
                return Err(HttpReject {
                    status: 400,
                    reason: AuditReason::HttpFramingRejected,
                    jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
                });
            }
            Ok(n) => {
                if let Some(slice) = target_buf.get(..n) {
                    body.extend_from_slice(slice);
                }
            }
            Err(_) => {
                return Err(HttpReject {
                    status: 408,
                    reason: AuditReason::HttpFramingRejected,
                    jsonrpc_code: JSONRPC_ERR_INVALID_REQUEST,
                });
            }
        }
    }

    Ok(ParsedIncomingHttp {
        method: method.to_owned(),
        headers: forwarded,
        body,
    })
}

#[derive(Debug)]
struct UpstreamHttpResponse {
    status: u16,
    content_type: Option<String>,
    mcp_session_id: Option<String>,
    mcp_protocol_version: Option<String>,
    body: Vec<u8>,
}

fn forward_http_to_upstream(
    upstream: &LoopbackUpstream,
    timeout: Duration,
    method: &str,
    headers: &SafeForwardedHeaders,
    body: &[u8],
) -> Result<UpstreamHttpResponse, std::io::Error> {
    let mut stream = TcpStream::connect_timeout(&upstream.socket_addr(), timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;

    let mut req = String::with_capacity(256);
    let _ = write!(
        req,
        "{method} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n",
        upstream.path(),
        upstream.host_header()
    );
    if method == "POST" {
        let _ = write!(
            req,
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            body.len()
        );
    }
    if let Some(auth) = &headers.authorization {
        let _ = write!(req, "Authorization: {auth}\r\n");
    }
    if let Some(sid) = &headers.mcp_session_id {
        let _ = write!(req, "Mcp-Session-Id: {sid}\r\n");
    }
    if let Some(ver) = &headers.mcp_protocol_version {
        let _ = write!(req, "MCP-Protocol-Version: {ver}\r\n");
    }
    if let Some(accept) = &headers.accept {
        let _ = write!(req, "Accept: {accept}\r\n");
    } else if method == "POST" {
        req.push_str("Accept: application/json, text/event-stream\r\n");
    }
    req.push_str("\r\n");

    stream.write_all(req.as_bytes())?;
    if !body.is_empty() {
        stream.write_all(body)?;
    }
    stream.flush()?;

    read_upstream_http_response(&mut stream)
}

fn read_upstream_http_response(stream: &mut TcpStream) -> Result<UpstreamHttpResponse, std::io::Error> {
    let mut buf: Vec<u8> = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];

    let header_end = loop {
        if let Some(pos) = find_header_end(&buf) {
            break pos;
        }
        if buf.len() >= MAX_HTTP_HEADER_BYTES {
            return Err(std::io::Error::new(
                ErrorKind::InvalidData,
                "upstream response headers too large",
            ));
        }
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            return Err(std::io::Error::new(
                ErrorKind::UnexpectedEof,
                "upstream closed before sending headers",
            ));
        }
        if let Some(slice) = chunk.get(..n) {
            buf.extend_from_slice(slice);
        }
    };

    let header_bytes = buf
        .get(..header_end)
        .ok_or_else(|| std::io::Error::new(ErrorKind::InvalidData, "invalid header range"))?;
    let header_str = std::str::from_utf8(header_bytes)
        .map_err(|_| std::io::Error::new(ErrorKind::InvalidData, "non-utf8 upstream headers"))?;

    let mut lines = header_str.split("\r\n");
    let status_line = lines
        .next()
        .ok_or_else(|| std::io::Error::new(ErrorKind::InvalidData, "missing status line"))?;
    let mut status_parts = status_line.split_whitespace();
    let http_ver = status_parts.next().unwrap_or("");
    let status_str = status_parts.next().unwrap_or("");
    if !matches!(http_ver, "HTTP/1.1" | "HTTP/1.0") {
        return Err(std::io::Error::new(
            ErrorKind::InvalidData,
            "invalid upstream HTTP version",
        ));
    }
    let status: u16 = status_str
        .parse()
        .map_err(|_| std::io::Error::new(ErrorKind::InvalidData, "invalid upstream status code"))?;

    let mut content_length: Option<usize> = None;
    let mut is_chunked = false;
    let mut content_type: Option<String> = None;
    let mut mcp_session_id: Option<String> = None;
    let mut mcp_protocol_version: Option<String> = None;
    let mut header_count: usize = 0;

    for line in lines {
        header_count += 1;
        if header_count > MAX_HTTP_HEADERS {
            return Err(std::io::Error::new(
                ErrorKind::InvalidData,
                "too many upstream headers",
            ));
        }
        let Some((name, raw_val)) = line.split_once(':') else {
            continue;
        };
        let val = raw_val.trim();
        match name.to_ascii_lowercase().as_str() {
            "content-length" => {
                if let Ok(len) = val.parse::<usize>() {
                    content_length = Some(len);
                }
            }
            "transfer-encoding" => {
                if val.to_ascii_lowercase().contains("chunked") {
                    is_chunked = true;
                }
            }
            "content-type" => {
                if is_safe_header_value(val, 256) {
                    content_type = Some(val.to_owned());
                }
            }
            "mcp-session-id" => {
                if is_safe_session_id(val) {
                    mcp_session_id = Some(val.to_owned());
                }
            }
            "mcp-protocol-version" => {
                if is_safe_header_value(val, 32) {
                    mcp_protocol_version = Some(val.to_owned());
                }
            }
            _ => {}
        }
    }

    let body_prefix = buf.get(header_end + 4..).unwrap_or(&[]);

    let body = if is_chunked {
        read_chunked_body(stream, body_prefix)?
    } else if let Some(expected_len) = content_length {
        if expected_len > MAX_UPSTREAM_RESPONSE_BYTES {
            return Err(std::io::Error::new(
                ErrorKind::InvalidData,
                "upstream response body exceeds cap",
            ));
        }
        let mut out = Vec::with_capacity(expected_len);
        let prefix_take = body_prefix.len().min(expected_len);
        if let Some(slice) = body_prefix.get(..prefix_take) {
            out.extend_from_slice(slice);
        }
        while out.len() < expected_len {
            let remaining = expected_len - out.len();
            let to_read = remaining.min(chunk.len());
            let Some(target) = chunk.get_mut(..to_read) else {
                break;
            };
            let n = stream.read(target)?;
            if n == 0 {
                return Err(std::io::Error::new(
                    ErrorKind::UnexpectedEof,
                    "upstream truncated response body",
                ));
            }
            if let Some(slice) = target.get(..n) {
                out.extend_from_slice(slice);
            }
        }
        out
    } else if matches!(status, 202 | 204 | 304) {
        Vec::new()
    } else {
        let mut out = body_prefix.to_vec();
        loop {
            if out.len() > MAX_UPSTREAM_RESPONSE_BYTES {
                return Err(std::io::Error::new(
                    ErrorKind::InvalidData,
                    "upstream response body exceeds cap",
                ));
            }
            let n = stream.read(&mut chunk)?;
            if n == 0 {
                break;
            }
            if let Some(slice) = chunk.get(..n) {
                out.extend_from_slice(slice);
            }
        }
        out
    };

    Ok(UpstreamHttpResponse {
        status,
        content_type,
        mcp_session_id,
        mcp_protocol_version,
        body,
    })
}

fn find_crlf(buf: &[u8], from: usize) -> Option<usize> {
    let slice = buf.get(from..)?;
    slice.windows(2).position(|w| w == b"\r\n").map(|p| from + p)
}

fn read_chunked_body(stream: &mut TcpStream, prefix: &[u8]) -> Result<Vec<u8>, std::io::Error> {
    let mut raw = prefix.to_vec();
    let mut cursor: usize = 0;
    let mut decoded: Vec<u8> = Vec::new();
    let mut buf = [0u8; 4096];
    let max_raw = MAX_UPSTREAM_RESPONSE_BYTES.saturating_mul(2);

    loop {
        let line_end = loop {
            if let Some(pos) = find_crlf(&raw, cursor) {
                break pos;
            }
            if raw.len() > max_raw {
                return Err(std::io::Error::new(
                    ErrorKind::InvalidData,
                    "chunked stream exceeds cap",
                ));
            }
            let n = stream.read(&mut buf)?;
            if n == 0 {
                return Err(std::io::Error::new(
                    ErrorKind::UnexpectedEof,
                    "unexpected EOF in chunk size",
                ));
            }
            if let Some(slice) = buf.get(..n) {
                raw.extend_from_slice(slice);
            }
        };

        let size_bytes = raw
            .get(cursor..line_end)
            .ok_or_else(|| std::io::Error::new(ErrorKind::InvalidData, "invalid chunk header"))?;
        let size_str = std::str::from_utf8(size_bytes)
            .map_err(|_| std::io::Error::new(ErrorKind::InvalidData, "non-utf8 chunk size"))?;
        let hex_part = size_str.split(';').next().map_or("", str::trim);
        let chunk_len = usize::from_str_radix(hex_part, 16)
            .map_err(|_| std::io::Error::new(ErrorKind::InvalidData, "invalid hex chunk size"))?;

        cursor = line_end + 2;
        if chunk_len == 0 {
            return Ok(decoded);
        }

        if decoded.len().saturating_add(chunk_len) > MAX_UPSTREAM_RESPONSE_BYTES {
            return Err(std::io::Error::new(
                ErrorKind::InvalidData,
                "decoded chunked body exceeds cap",
            ));
        }

        let needed_end = cursor.saturating_add(chunk_len).saturating_add(2);
        while raw.len() < needed_end {
            if raw.len() > max_raw {
                return Err(std::io::Error::new(
                    ErrorKind::InvalidData,
                    "chunked stream exceeds cap",
                ));
            }
            let n = stream.read(&mut buf)?;
            if n == 0 {
                return Err(std::io::Error::new(
                    ErrorKind::UnexpectedEof,
                    "unexpected EOF in chunk payload",
                ));
            }
            if let Some(slice) = buf.get(..n) {
                raw.extend_from_slice(slice);
            }
        }

        let payload = raw
            .get(cursor..cursor + chunk_len)
            .ok_or_else(|| std::io::Error::new(ErrorKind::InvalidData, "invalid chunk slice"))?;
        let trailer = raw.get(cursor + chunk_len..cursor + chunk_len + 2);
        if trailer != Some(b"\r\n") {
            return Err(std::io::Error::new(
                ErrorKind::InvalidData,
                "missing CRLF after chunk payload",
            ));
        }
        decoded.extend_from_slice(payload);
        cursor = needed_end;
    }
}

fn http_reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        202 => "Accepted",
        204 => "No Content",
        400 => "Bad Request",
        403 => "Forbidden",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        411 => "Length Required",
        413 => "Payload Too Large",
        414 => "URI Too Long",
        415 => "Unsupported Media Type",
        431 => "Request Header Fields Too Large",
        502 => "Bad Gateway",
        _ => "Error",
    }
}

fn write_http_response(
    stream: &mut TcpStream,
    status: u16,
    content_type: Option<&str>,
    mcp_session_id: Option<&str>,
    mcp_protocol_version: Option<&str>,
    body: &[u8],
) {
    let mut head = String::with_capacity(256);
    let _ = write!(
        head,
        "HTTP/1.1 {status} {}\r\nConnection: close\r\nContent-Length: {}\r\n",
        http_reason_phrase(status),
        body.len()
    );
    if let Some(ct) = content_type {
        let _ = write!(head, "Content-Type: {ct}\r\n");
    }
    if let Some(sid) = mcp_session_id {
        let _ = write!(head, "Mcp-Session-Id: {sid}\r\n");
    }
    if let Some(ver) = mcp_protocol_version {
        let _ = write!(head, "MCP-Protocol-Version: {ver}\r\n");
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    if !body.is_empty() {
        let _ = stream.write_all(body);
    }
    let _ = stream.flush();
}

/// Handle a single accepted loopback HTTP client connection.
fn handle_http_connection(
    mut stream: TcpStream,
    allowlist: &T3BridgeAllowlist,
    upstream: &LoopbackUpstream,
    audit: &dyn AuditSink,
) {
    let _ = stream.set_nonblocking(false);
    let timeout = allowlist.config().upstream_timeout();
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    let incoming = match read_incoming_http_request(
        &mut stream,
        upstream.path(),
        allowlist.config().effective_max_body_bytes(),
    ) {
        Ok(req) => req,
        Err(rej) => {
            audit.record(BridgeAuditEvent {
                decision: AuditDecision::Deny,
                method: None,
                tool_name: None,
                reason: rej.reason,
                thread_id_sha256_prefix: None,
                message_bytes: None,
            });
            let body = build_jsonrpc_error_bytes(None, rej.jsonrpc_code, rej.reason);
            write_http_response(
                &mut stream,
                rej.status,
                Some("application/json"),
                None,
                None,
                &body,
            );
            return;
        }
    };

    if incoming.method == "DELETE" {
        // Path, Mcp-Session-Id, and empty body already validated by read_incoming_http_request.
        audit.record(BridgeAuditEvent {
            decision: AuditDecision::Allow,
            method: Some("DELETE".to_owned()),
            tool_name: None,
            reason: AuditReason::AllowedSessionDelete,
            thread_id_sha256_prefix: None,
            message_bytes: None,
        });
        match forward_http_to_upstream(upstream, timeout, "DELETE", &incoming.headers, &[]) {
            Ok(resp) => {
                write_http_response(
                    &mut stream,
                    resp.status,
                    resp.content_type.as_deref(),
                    resp.mcp_session_id.as_deref(),
                    resp.mcp_protocol_version.as_deref(),
                    &resp.body,
                );
            }
            Err(_) => {
                audit.record(BridgeAuditEvent {
                    decision: AuditDecision::Deny,
                    method: Some("DELETE".to_owned()),
                    tool_name: None,
                    reason: AuditReason::UpstreamTransportError,
                    thread_id_sha256_prefix: None,
                    message_bytes: None,
                });
                let body = build_jsonrpc_error_bytes(
                    None,
                    JSONRPC_ERR_UPSTREAM_FAILURE,
                    AuditReason::UpstreamTransportError,
                );
                write_http_response(&mut stream, 502, Some("application/json"), None, None, &body);
            }
        }
        return;
    }

    match allowlist.evaluate_request_bytes(&incoming.body) {
        FilterDecision::Deny {
            http_status,
            jsonrpc_error_body,
            audit: event,
            ..
        } => {
            audit.record(event);
            write_http_response(
                &mut stream,
                http_status,
                Some("application/json"),
                None,
                None,
                &jsonrpc_error_body,
            );
        }
        FilterDecision::AllowForward {
            kind,
            canonical_body,
            audit: event,
        } => {
            let method_for_err = event.method.clone();
            let tool_for_err = event.tool_name.clone();
            let hash_for_err = event.thread_id_sha256_prefix.clone();
            let msg_bytes_for_err = event.message_bytes;
            audit.record(event);

            let resp = match forward_http_to_upstream(
                upstream,
                timeout,
                "POST",
                &incoming.headers,
                &canonical_body,
            ) {
                Ok(r) => r,
                Err(_) => {
                    audit.record(BridgeAuditEvent {
                        decision: AuditDecision::Deny,
                        method: method_for_err,
                        tool_name: tool_for_err,
                        reason: AuditReason::UpstreamTransportError,
                        thread_id_sha256_prefix: hash_for_err,
                        message_bytes: msg_bytes_for_err,
                    });
                    let err_body = build_jsonrpc_error_bytes(
                        None,
                        JSONRPC_ERR_UPSTREAM_FAILURE,
                        AuditReason::UpstreamTransportError,
                    );
                    write_http_response(
                        &mut stream,
                        502,
                        Some("application/json"),
                        None,
                        None,
                        &err_body,
                    );
                    return;
                }
            };

            let is_sse = resp
                .content_type
                .as_deref()
                .is_some_and(is_sse_content_type);
            let sanitized_body = if resp.body.is_empty()
                && matches!(kind, AllowedRequestKind::NotificationsInitialized)
            {
                Ok(Vec::new())
            } else {
                sanitize_upstream_response_bytes(kind, is_sse, &resp.body)
            };

            match sanitized_body {
                Ok(safe_body) => {
                    write_http_response(
                        &mut stream,
                        resp.status,
                        resp.content_type.as_deref(),
                        resp.mcp_session_id.as_deref(),
                        resp.mcp_protocol_version.as_deref(),
                        &safe_body,
                    );
                }
                Err(_) => {
                    audit.record(BridgeAuditEvent {
                        decision: AuditDecision::Deny,
                        method: method_for_err,
                        tool_name: tool_for_err,
                        reason: AuditReason::UpstreamSanitizationFailed,
                        thread_id_sha256_prefix: hash_for_err,
                        message_bytes: msg_bytes_for_err,
                    });
                    let err_body = build_jsonrpc_error_bytes(
                        None,
                        JSONRPC_ERR_UPSTREAM_FAILURE,
                        AuditReason::UpstreamSanitizationFailed,
                    );
                    write_http_response(
                        &mut stream,
                        502,
                        Some("application/json"),
                        None,
                        None,
                        &err_body,
                    );
                }
            }
        }
    }
}

/// Running loopback HTTP/1.1 Streamable MCP allowlist reverse proxy.
pub struct LoopbackHttpProxy {
    local_addr: SocketAddr,
    shutdown: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl LoopbackHttpProxy {
    /// Bind a loopback-only HTTP/1.1 allowlist proxy and start serving requests in a background thread.
    pub fn spawn(
        listen: LoopbackBindAddr,
        upstream: LoopbackUpstream,
        allowlist: T3BridgeAllowlist,
        audit: Arc<dyn AuditSink>,
    ) -> Result<Self, std::io::Error> {
        let listener = TcpListener::bind(listen.socket_addr())?;
        let local_addr = listener.local_addr()?;
        listener.set_nonblocking(true)?;

        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_bg = Arc::clone(&shutdown);
        let allowlist = Arc::new(allowlist);
        let upstream = Arc::new(upstream);

        let join = thread::spawn(move || {
            while !shutdown_bg.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _peer)) => {
                        let al = Arc::clone(&allowlist);
                        let up = Arc::clone(&upstream);
                        let au = Arc::clone(&audit);
                        let _ = thread::spawn(move || {
                            handle_http_connection(stream, &al, &up, au.as_ref());
                        });
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => {
                        thread::sleep(Duration::from_millis(10));
                    }
                }
            }
        });

        Ok(Self {
            local_addr,
            shutdown,
            join: Some(join),
        })
    }

    #[must_use]
    pub const fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Stop the accept loop and join the listener thread.
    pub fn stop(mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for LoopbackHttpProxy {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}

/// Blocking loopback HTTP/1.1 proxy loop intended for the standalone CLI binary.
pub fn run_http_proxy_blocking(
    listen: LoopbackBindAddr,
    upstream: LoopbackUpstream,
    allowlist: T3BridgeAllowlist,
    audit: Arc<dyn AuditSink>,
    shutdown: Arc<AtomicBool>,
) -> Result<(), std::io::Error> {
    let listener = TcpListener::bind(listen.socket_addr())?;
    listener.set_nonblocking(true)?;
    let allowlist = Arc::new(allowlist);
    let upstream = Arc::new(upstream);

    while !shutdown.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _peer)) => {
                let al = Arc::clone(&allowlist);
                let up = Arc::clone(&upstream);
                let au = Arc::clone(&audit);
                let _ = thread::spawn(move || {
                    handle_http_connection(stream, &al, &up, au.as_ref());
                });
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(5));
            }
            Err(_) => {
                thread::sleep(Duration::from_millis(10));
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Stdio JSON-RPC Line Filter -> Loopback HTTP Upstream (Zero Subprocess Spawn)
// ---------------------------------------------------------------------------

/// Stateful stdio JSON-RPC line filter that forwards ONLY allowed requests over loopback HTTP
/// to an upstream T3 `/mcp` endpoint (spawning ZERO subprocesses).
pub struct StdioFilterSession {
    allowlist: T3BridgeAllowlist,
    upstream: LoopbackUpstream,
    authorization: Option<String>,
    mcp_session_id: Option<String>,
}

impl StdioFilterSession {
    #[must_use]
    pub const fn new(
        allowlist: T3BridgeAllowlist,
        upstream: LoopbackUpstream,
        authorization: Option<String>,
    ) -> Self {
        Self {
            allowlist,
            upstream,
            authorization,
            mcp_session_id: None,
        }
    }

    #[must_use]
    pub fn mcp_session_id(&self) -> Option<&str> {
        self.mcp_session_id.as_deref()
    }

    /// Process one newline-delimited JSON-RPC request line. Returns `Some(json_line)` to write
    /// to stdout, or `None` for blank lines or accepted notification responses with empty body.
    pub fn process_line(&mut self, raw_line: &str, audit: &dyn AuditSink) -> Option<String> {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            return None;
        }

        match self.allowlist.evaluate_request_bytes(trimmed.as_bytes()) {
            FilterDecision::Deny {
                jsonrpc_error_body,
                audit: event,
                ..
            } => {
                audit.record(event);
                Some(String::from_utf8_lossy(&jsonrpc_error_body).into_owned())
            }
            FilterDecision::AllowForward {
                kind,
                canonical_body,
                audit: event,
            } => {
                let method_for_err = event.method.clone();
                let tool_for_err = event.tool_name.clone();
                let hash_for_err = event.thread_id_sha256_prefix.clone();
                let msg_bytes_for_err = event.message_bytes;
                audit.record(event);

                let headers = SafeForwardedHeaders {
                    authorization: self.authorization.clone(),
                    mcp_session_id: self.mcp_session_id.clone(),
                    mcp_protocol_version: None,
                    accept: Some("application/json, text/event-stream".to_owned()),
                };

                let resp = match forward_http_to_upstream(
                    &self.upstream,
                    self.allowlist.config().upstream_timeout(),
                    "POST",
                    &headers,
                    &canonical_body,
                ) {
                    Ok(r) => r,
                    Err(_) => {
                        audit.record(BridgeAuditEvent {
                            decision: AuditDecision::Deny,
                            method: method_for_err,
                            tool_name: tool_for_err,
                            reason: AuditReason::UpstreamTransportError,
                            thread_id_sha256_prefix: hash_for_err,
                            message_bytes: msg_bytes_for_err,
                        });
                        let err_body = build_jsonrpc_error_bytes(
                            None,
                            JSONRPC_ERR_UPSTREAM_FAILURE,
                            AuditReason::UpstreamTransportError,
                        );
                        return Some(String::from_utf8_lossy(&err_body).into_owned());
                    }
                };

                if let Some(sid) = resp.mcp_session_id {
                    self.mcp_session_id = Some(sid);
                }

                if resp.body.is_empty()
                    && matches!(kind, AllowedRequestKind::NotificationsInitialized)
                {
                    return None;
                }

                let is_sse = resp
                    .content_type
                    .as_deref()
                    .is_some_and(is_sse_content_type);
                let sanitized = match sanitize_upstream_response_bytes(kind, is_sse, &resp.body) {
                    Ok(b) => b,
                    Err(_) => {
                        audit.record(BridgeAuditEvent {
                            decision: AuditDecision::Deny,
                            method: method_for_err,
                            tool_name: tool_for_err,
                            reason: AuditReason::UpstreamSanitizationFailed,
                            thread_id_sha256_prefix: hash_for_err,
                            message_bytes: msg_bytes_for_err,
                        });
                        let err_body = build_jsonrpc_error_bytes(
                            None,
                            JSONRPC_ERR_UPSTREAM_FAILURE,
                            AuditReason::UpstreamSanitizationFailed,
                        );
                        return Some(String::from_utf8_lossy(&err_body).into_owned());
                    }
                };

                if is_sse {
                    match extract_first_sse_json_line(&sanitized) {
                        Ok(line) => Some(line),
                        Err(_) => {
                            let err_body = build_jsonrpc_error_bytes(
                                None,
                                JSONRPC_ERR_UPSTREAM_FAILURE,
                                AuditReason::UpstreamSanitizationFailed,
                            );
                            Some(String::from_utf8_lossy(&err_body).into_owned())
                        }
                    }
                } else {
                    match std::str::from_utf8(&sanitized) {
                        Ok(s) => Some(s.trim().to_owned()),
                        Err(_) => {
                            let err_body = build_jsonrpc_error_bytes(
                                None,
                                JSONRPC_ERR_UPSTREAM_FAILURE,
                                AuditReason::UpstreamSanitizationFailed,
                            );
                            Some(String::from_utf8_lossy(&err_body).into_owned())
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    type TestResult = Result<(), String>;

    fn assert_denied(decision: FilterDecision, expected_reason: AuditReason) -> TestResult {
        match decision {
            FilterDecision::Deny { audit, .. } => {
                if audit.decision != AuditDecision::Deny {
                    return Err("expected AuditDecision::Deny".to_owned());
                }
                if audit.reason != expected_reason {
                    return Err(format!(
                        "expected reason {:?}, got {:?}",
                        expected_reason, audit.reason
                    ));
                }
                Ok(())
            }
            FilterDecision::AllowForward { audit, .. } => Err(format!(
                "expected Deny({expected_reason:?}), but got AllowForward({audit:?})"
            )),
        }
    }

    fn assert_allowed(
        decision: FilterDecision,
        expected_kind: AllowedRequestKind,
    ) -> Result<(Vec<u8>, BridgeAuditEvent), String> {
        match decision {
            FilterDecision::AllowForward {
                kind,
                canonical_body,
                audit,
            } => {
                if kind != expected_kind {
                    return Err(format!("expected kind {expected_kind:?}, got {kind:?}"));
                }
                if audit.decision != AuditDecision::Allow {
                    return Err("expected AuditDecision::Allow".to_owned());
                }
                Ok((canonical_body, audit))
            }
            FilterDecision::Deny { audit, .. } => Err(format!(
                "expected AllowForward({expected_kind:?}), got Deny({audit:?})"
            )),
        }
    }

    #[derive(Debug, Clone)]
    struct RecordedUpstreamRequest {
        method: String,
        path: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    }

    struct MockUpstream {
        addr: SocketAddr,
        hit_count: Arc<AtomicUsize>,
        recorded: Arc<Mutex<Vec<RecordedUpstreamRequest>>>,
        shutdown: Arc<AtomicBool>,
        join: Option<JoinHandle<()>>,
    }

    impl MockUpstream {
        fn spawn<F>(handler: F) -> Result<Self, String>
        where
            F: Fn(&RecordedUpstreamRequest) -> Vec<u8> + Send + Sync + 'static,
        {
            let listener = TcpListener::bind("127.0.0.1:0")
                .map_err(|e| format!("mock bind failed: {e}"))?;
            let addr = listener
                .local_addr()
                .map_err(|e| format!("mock local_addr failed: {e}"))?;
            listener
                .set_nonblocking(true)
                .map_err(|e| format!("mock nonblocking failed: {e}"))?;

            let hit_count = Arc::new(AtomicUsize::new(0));
            let recorded = Arc::new(Mutex::new(Vec::new()));
            let shutdown = Arc::new(AtomicBool::new(false));

            let hit_bg = Arc::clone(&hit_count);
            let rec_bg = Arc::clone(&recorded);
            let stop_bg = Arc::clone(&shutdown);
            let handler = Arc::new(handler);

            let join = thread::spawn(move || {
                while !stop_bg.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                            let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                            if let Some(req) = read_mock_request(&mut stream) {
                                hit_bg.fetch_add(1, Ordering::SeqCst);
                                let resp_bytes = handler(&req);
                                if let Ok(mut guard) = rec_bg.lock() {
                                    guard.push(req);
                                }
                                let _ = stream.write_all(&resp_bytes);
                                let _ = stream.flush();
                            }
                        }
                        Err(e) if e.kind() == ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => {
                            thread::sleep(Duration::from_millis(10));
                        }
                    }
                }
            });

            Ok(Self {
                addr,
                hit_count,
                recorded,
                shutdown,
                join: Some(join),
            })
        }

        fn url(&self, path: &str) -> String {
            format!("http://{}{path}", self.addr)
        }

        fn hits(&self) -> usize {
            self.hit_count.load(Ordering::SeqCst)
        }

        fn requests(&self) -> Vec<RecordedUpstreamRequest> {
            match self.recorded.lock() {
                Ok(g) => g.clone(),
                Err(p) => p.into_inner().clone(),
            }
        }
    }

    impl Drop for MockUpstream {
        fn drop(&mut self) {
            self.shutdown.store(true, Ordering::SeqCst);
            if let Some(h) = self.join.take() {
                let _ = h.join();
            }
        }
    }

    fn read_mock_request(stream: &mut TcpStream) -> Option<RecordedUpstreamRequest> {
        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        let header_end = loop {
            if let Some(pos) = find_header_end(&buf) {
                break pos;
            }
            let n = stream.read(&mut tmp).ok()?;
            if n == 0 {
                return None;
            }
            buf.extend_from_slice(tmp.get(..n)?);
        };
        let head = std::str::from_utf8(buf.get(..header_end)?).ok()?;
        let mut lines = head.split("\r\n");
        let req_line = lines.next()?;
        let mut parts = req_line.split(' ');
        let method = parts.next()?.to_owned();
        let path = parts.next()?.to_owned();

        let mut headers = Vec::new();
        let mut content_len: usize = 0;
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                let trimmed = v.trim().to_owned();
                if k.eq_ignore_ascii_case("content-length") {
                    content_len = trimmed.parse::<usize>().unwrap_or(0);
                }
                headers.push((k.to_ascii_lowercase(), trimmed));
            }
        }

        let mut body = buf.get(header_end + 4..)?.to_vec();
        while body.len() < content_len {
            let n = stream.read(&mut tmp).ok()?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(tmp.get(..n)?);
        }
        body.truncate(content_len);

        Some(RecordedUpstreamRequest {
            method,
            path,
            headers,
            body,
        })
    }

    fn send_raw_http(addr: SocketAddr, raw_req: &[u8]) -> Result<(u16, String, Vec<u8>), String> {
        let mut stream =
            TcpStream::connect(addr).map_err(|e| format!("client connect failed: {e}"))?;
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .map_err(|e| format!("set_read_timeout failed: {e}"))?;
        stream
            .set_write_timeout(Some(Duration::from_secs(3)))
            .map_err(|e| format!("set_write_timeout failed: {e}"))?;
        stream
            .write_all(raw_req)
            .map_err(|e| format!("client write failed: {e}"))?;
        stream
            .flush()
            .map_err(|e| format!("client flush failed: {e}"))?;

        let resp = read_upstream_http_response(&mut stream)
            .map_err(|e| format!("read response failed: {e}"))?;
        Ok((
            resp.status,
            resp.content_type.unwrap_or_default(),
            resp.body,
        ))
    }

    fn post_json_http(
        addr: SocketAddr,
        path: &str,
        extra_headers: &str,
        body: &[u8],
    ) -> Result<(u16, String, Vec<u8>), String> {
        let mut raw = format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{extra_headers}\r\n",
            body.len()
        )
        .into_bytes();
        raw.extend_from_slice(body);
        send_raw_http(addr, &raw)
    }

    // --- Group A: Runtime Opt-In & Endpoint Loopback Guards ---

    #[test]
    fn runtime_opt_in_fails_closed_by_default() {
        assert!(!is_runtime_opt_in_enabled(None));
        assert!(!is_runtime_opt_in_enabled(Some("")));
        assert!(!is_runtime_opt_in_enabled(Some("0")));
        assert!(!is_runtime_opt_in_enabled(Some("false")));
        assert!(!is_runtime_opt_in_enabled(Some("true")));
        assert!(!is_runtime_opt_in_enabled(Some("yes")));
        assert!(!is_runtime_opt_in_enabled(Some("1 ")));
        assert!(is_runtime_opt_in_enabled(Some("1")));
    }

    #[test]
    fn loopback_bind_addr_allows_localhost_only() -> TestResult {
        assert!(LoopbackBindAddr::parse("127.0.0.1:0").is_ok());
        assert!(LoopbackBindAddr::parse("127.0.0.1:8787").is_ok());
        assert!(LoopbackBindAddr::parse("[::1]:8787").is_ok());

        for bad in [
            "0.0.0.0:8787",
            "[::]:8787",
            "192.168.1.5:8787", // host-hygiene: allow private-ipv4 -- synthetic non-loopback bind test fixture
            "10.0.0.1:8787", // host-hygiene: allow private-ipv4 -- synthetic non-loopback bind test fixture
            "100.64.0.1:8787", // host-hygiene: allow cgnat-tailnet -- synthetic non-loopback CGNAT bind test fixture
            "127.0.0.2:8787",
            "[::ffff:127.0.0.1]:8787",
            "localhost:8787",
        ] {
            if LoopbackBindAddr::parse(bad).is_ok() {
                return Err(format!("non-loopback bind unexpectedly accepted: {bad}"));
            }
        }
        Ok(())
    }

    #[test]
    fn loopback_upstream_allows_strict_loopback_http_only() -> TestResult {
        let up4 = LoopbackUpstream::parse("http://127.0.0.1:3456/mcp")
            .map_err(|e| format!("expected valid v4 upstream: {e}"))?;
        assert_eq!(up4.path(), "/mcp");
        assert_eq!(up4.host_header(), "127.0.0.1:3456");

        let up6 = LoopbackUpstream::parse("http://[::1]:3456/mcp")
            .map_err(|e| format!("expected valid v6 upstream: {e}"))?;
        assert_eq!(up6.host_header(), "[::1]:3456");

        for bad in [
            "https://127.0.0.1:3456/mcp",
            "http://localhost:3456/mcp",
            "http://0.0.0.0:3456/mcp",
            "http://10.0.0.2:3456/mcp", // host-hygiene: allow private-ipv4 -- synthetic non-loopback SSRF test fixture
            "http://192.168.1.10:3456/mcp", // host-hygiene: allow private-ipv4 -- synthetic non-loopback SSRF test fixture
            "http://100.64.0.5:3456/mcp", // host-hygiene: allow cgnat-tailnet -- synthetic CGNAT SSRF test fixture
            "http://127.0.0.1:0/mcp",
            "http://user@127.0.0.1:3456/mcp",
            "http://127.0.0.1:3456/mcp?x=1",
            "http://127.0.0.1:3456/mcp#frag",
            "http://127.0.0.1:3456/mcp/../admin",
            "http://127.0.0.1:3456/%2e%2e/mcp",
            "http://127.0.0.1:3456//mcp",
            "http://[::ffff:127.0.0.1]:3456/mcp",
        ] {
            if LoopbackUpstream::parse(bad).is_ok() {
                return Err(format!("unsafe upstream unexpectedly accepted: {bad}"));
            }
        }
        Ok(())
    }

    // --- Group B: Raw JSON Smuggling & Parser Differential Defenses ---

    #[test]
    fn rejects_duplicate_json_keys_in_tool_call() -> TestResult {
        let al = T3BridgeAllowlist::default();
        let raw = br#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"t3_thread_send","name":"delegate_task","arguments":{"threadId":"t1","message":"hi"}}}"#;
        assert_denied(al.evaluate_request_bytes(raw), AuditReason::DuplicateJsonKey)
    }

    #[test]
    fn rejects_unicode_escaped_duplicate_json_keys() -> TestResult {
        let al = T3BridgeAllowlist::default();
        let raw = br#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"t3_thread_send","\u006eame":"delegate_task","arguments":{"threadId":"t1","message":"hi"}}}"#;
        assert_denied(al.evaluate_request_bytes(raw), AuditReason::DuplicateJsonKey)
    }

    #[test]
    fn rejects_duplicate_top_level_method_keys() -> TestResult {
        let al = T3BridgeAllowlist::default();
        let raw = br#"{"jsonrpc":"2.0","id":1,"method":"ping","method":"resources/read"}"#;
        assert_denied(al.evaluate_request_bytes(raw), AuditReason::DuplicateJsonKey)
    }

    #[test]
    fn rejects_json_rpc_batch_arrays() -> TestResult {
        let al = T3BridgeAllowlist::default();
        let raw = br#"[{"jsonrpc":"2.0","id":1,"method":"ping"},{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"delegate_task","arguments":{}}}]"#;
        assert_denied(
            al.evaluate_request_bytes(raw),
            AuditReason::BatchRequestsForbidden,
        )?;
        let safe_batch = br#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#;
        assert_denied(
            al.evaluate_request_bytes(safe_batch),
            AuditReason::BatchRequestsForbidden,
        )
    }

    #[test]
    fn rejects_deep_json_nesting_over_limit() -> TestResult {
        let al = T3BridgeAllowlist::default();
        let mut deep = String::new();
        for _ in 0..33 {
            deep.push_str("{\"a\":");
        }
        deep.push('1');
        for _ in 0..33 {
            deep.push('}');
        }
        assert_denied(
            al.evaluate_request_bytes(deep.as_bytes()),
            AuditReason::JsonNestingTooDeep,
        )?;

        // Depth 32 must be accepted by the raw JSON guard itself.
        let mut ok_depth = String::new();
        for _ in 0..32 {
            ok_depth.push('[');
        }
        for _ in 0..32 {
            ok_depth.push(']');
        }
        validate_raw_json_strict(ok_depth.as_bytes(), MAX_JSON_NESTING_DEPTH)
            .map_err(|e| format!("depth 32 should pass raw guard: {e:?}"))
    }

    #[test]
    fn rejects_malformed_json_trailing_garbage_and_invalid_utf8() -> TestResult {
        let al = T3BridgeAllowlist::default();
        assert_denied(
            al.evaluate_request_bytes(&[0xFF, 0xFE, 0x00]),
            AuditReason::InvalidUtf8,
        )?;
        assert_denied(
            al.evaluate_request_bytes(br#"{"jsonrpc":"2.0","id":1,"method":"ping"} trailing"#),
            AuditReason::MalformedJson,
        )?;
        assert_denied(
            al.evaluate_request_bytes(br#"{"jsonrpc":"2.0","id":1,"method":"\uD800"}"#),
            AuditReason::MalformedJson,
        )
    }

    // --- Group C: JSON-RPC 2.0 Envelope & Method Allowlist ---

    #[test]
    fn allows_initialize_ping_and_notifications_initialized() -> TestResult {
        let al = T3BridgeAllowlist::default();

        let init = br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{"roots":{"listChanged":true}},"clientInfo":{"name":"novie","version":"1.0"}}}"#;
        let (canon_init, _) =
            assert_allowed(al.evaluate_request_bytes(init), AllowedRequestKind::Initialize)?;
        let parsed: Value =
            serde_json::from_slice(&canon_init).map_err(|e| format!("parse canon init: {e}"))?;
        // Client capabilities should be stripped to empty object.
        assert_eq!(parsed.pointer("/params/capabilities"), Some(&json!({})));

        let ping = br#"{"jsonrpc":"2.0","id":"p-1","method":"ping","params":{}}"#;
        assert_allowed(al.evaluate_request_bytes(ping), AllowedRequestKind::Ping)?;

        let notif = br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        assert_allowed(
            al.evaluate_request_bytes(notif),
            AllowedRequestKind::NotificationsInitialized,
        )?;

        // Non-empty params on ping/notification or id on notification must be denied.
        assert_denied(
            al.evaluate_request_bytes(br#"{"jsonrpc":"2.0","id":1,"method":"ping","params":{"x":1}}"#),
            AuditReason::InvalidParams,
        )?;
        assert_denied(
            al.evaluate_request_bytes(
                br#"{"jsonrpc":"2.0","id":9,"method":"notifications/initialized"}"#,
            ),
            AuditReason::NotificationHasId,
        )
    }

    #[test]
    fn allows_tools_list_with_empty_or_cursor_only_params() -> TestResult {
        let al = T3BridgeAllowlist::default();
        assert_allowed(
            al.evaluate_request_bytes(br#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#),
            AllowedRequestKind::ToolsList,
        )?;
        assert_allowed(
            al.evaluate_request_bytes(
                br#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{"cursor":"page_2"}}"#,
            ),
            AllowedRequestKind::ToolsList,
        )?;
        assert_denied(
            al.evaluate_request_bytes(
                br#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{"filter":"all"}}"#,
            ),
            AuditReason::UnknownParamsField,
        )
    }

    #[test]
    fn denies_all_non_allowlisted_jsonrpc_methods() -> TestResult {
        let al = T3BridgeAllowlist::default();
        for method in [
            "resources/list",
            "resources/read",
            "resources/subscribe",
            "resources/templates/list",
            "prompts/list",
            "prompts/get",
            "sampling/createMessage",
            "roots/list",
            "logging/setLevel",
            "completion/complete",
            "notifications/progress",
            "notifications/cancelled",
            "notifications/tools/list_changed",
            "workspace/executeCommand",
            "t3/settings",
        ] {
            let req = json!({"jsonrpc": "2.0", "id": 1, "method": method});
            let bytes = serde_json::to_vec(&req).map_err(|e| format!("ser: {e}"))?;
            assert_denied(
                al.evaluate_request_bytes(&bytes),
                AuditReason::MethodNotAllowed,
            )?;
        }
        Ok(())
    }

    #[test]
    fn denies_obfuscated_methods_wrong_version_and_extra_top_level_keys() -> TestResult {
        let al = T3BridgeAllowlist::default();
        assert_denied(
            al.evaluate_request_bytes(br#"{"jsonrpc":"2.0","id":1,"method":" ping"}"#),
            AuditReason::InvalidMethodChars,
        )?;
        assert_denied(
            al.evaluate_request_bytes(br#"{"jsonrpc":"2.0","id":1,"method":"ping\n"}"#),
            AuditReason::InvalidMethodChars,
        )?;
        assert_denied(
            al.evaluate_request_bytes(
                "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\u{200B}\"}".as_bytes(),
            ),
            AuditReason::InvalidMethodChars,
        )?;
        assert_denied(
            al.evaluate_request_bytes(br#"{"jsonrpc":"2.0","id":1,"method":"PING"}"#),
            AuditReason::MethodNotAllowed,
        )?;
        assert_denied(
            al.evaluate_request_bytes(br#"{"jsonrpc":"1.0","id":1,"method":"ping"}"#),
            AuditReason::InvalidJsonrpcVersion,
        )?;
        assert_denied(
            al.evaluate_request_bytes(br#"{"jsonrpc":"2.0","id":1,"method":"ping","extra":true}"#),
            AuditReason::UnknownTopLevelField,
        )
    }

    // --- Group D: Tool Name Allowlist & Exhaustive Forbidden Tool Matrix ---

    #[test]
    fn allows_exact_t3_thread_send_with_required_and_optional_args() -> TestResult {
        let al = T3BridgeAllowlist::default();
        let msg = "Hello — status update!\nLine 2.";
        for mode in [None, Some("auto"), Some("queue"), Some("steer")] {
            let mut args = json!({
                "threadId": "mcp:launch:aa358a80b45051c5",
                "message": msg,
                "clientRequestId": "req-2026.12.31:001"
            });
            if let Some(m) = mode {
                if let Some(obj) = args.as_object_mut() {
                    obj.insert("mode".to_owned(), Value::String(m.to_owned()));
                }
            }
            let req = json!({
                "jsonrpc": "2.0",
                "id": 42,
                "method": "tools/call",
                "params": {
                    "name": "t3_thread_send",
                    "arguments": args
                }
            });
            let bytes = serde_json::to_vec(&req).map_err(|e| format!("ser: {e}"))?;
            let (_canon, audit) =
                assert_allowed(al.evaluate_request_bytes(&bytes), AllowedRequestKind::ThreadSend)?;
            assert_eq!(audit.tool_name.as_deref(), Some("t3_thread_send"));
            assert_eq!(audit.message_bytes, Some(msg.len()));
            assert!(audit
                .thread_id_sha256_prefix
                .as_ref()
                .is_some_and(|h| h.len() == 12));
        }
        Ok(())
    }

    #[test]
    fn denies_every_forbidden_t3_and_exec_tool() -> TestResult {
        let al = T3BridgeAllowlist::default();
        for tool in [
            "delegate_task",
            "tool_call",
            "tool_search",
            "create_threads",
            "t3_thread_launch",
            "t3_thread_create",
            "t3_thread_fork",
            "t3_thread_transfer",
            "t3_thread_interrupt",
            "t3_thread_force_stop",
            "t3_thread_organize",
            "t3_thread_handoff",
            "t3_thread_send_attachments",
            "t3_project_create",
            "t3_project_update",
            "schedule_task",
            "run_scheduled_task_now",
            "preview_open",
            "preview_eval",
            "device_open",
            "request_secret",
            "bash",
            "shell",
            "mcp_add_server",
            "settings_update",
        ] {
            let req = json!({
                "jsonrpc": "2.0",
                "id": 10,
                "method": "tools/call",
                "params": {
                    "name": tool,
                    "arguments": {
                        "threadId": "t1",
                        "message": "hi"
                    }
                }
            });
            let bytes = serde_json::to_vec(&req).map_err(|e| format!("ser: {e}"))?;
            assert_denied(al.evaluate_request_bytes(&bytes), AuditReason::ToolNotAllowed)?;
        }
        Ok(())
    }

    #[test]
    fn denies_obfuscated_tool_names() -> TestResult {
        let al = T3BridgeAllowlist::default();
        for name in [
            " t3_thread_send",
            "t3_thread_send ",
            "t3_thread_send\n",
            "T3_THREAD_SEND",
            "t3_thread_send\u{200B}",
            "\u{FF54}3_thread_send",
            "t3_thread_send\0",
        ] {
            let req = json!({
                "jsonrpc": "2.0",
                "id": 11,
                "method": "tools/call",
                "params": {
                    "name": name,
                    "arguments": {
                        "threadId": "t1",
                        "message": "hi"
                    }
                }
            });
            let bytes = serde_json::to_vec(&req).map_err(|e| format!("ser: {e}"))?;
            assert_denied(al.evaluate_request_bytes(&bytes), AuditReason::ToolNotAllowed)?;
        }
        Ok(())
    }

    // --- Group E: Strict t3_thread_send Argument Schema & Thread Policy ---

    #[test]
    fn denies_restart_mode_and_unknown_modes() -> TestResult {
        let al = T3BridgeAllowlist::default();
        for bad_mode in [
            json!("restart"),
            json!("RESTART"),
            json!("AUTO"),
            json!(" auto"),
            json!(""),
            json!("interrupt"),
            json!(123),
            json!(true),
        ] {
            let req = json!({
                "jsonrpc": "2.0",
                "id": 12,
                "method": "tools/call",
                "params": {
                    "name": "t3_thread_send",
                    "arguments": {
                        "threadId": "t1",
                        "message": "hi",
                        "mode": bad_mode
                    }
                }
            });
            let bytes = serde_json::to_vec(&req).map_err(|e| format!("ser: {e}"))?;
            assert_denied(
                al.evaluate_request_bytes(&bytes),
                AuditReason::SendModeNotAllowed,
            )?;
        }
        Ok(())
    }

    #[test]
    fn denies_forbidden_and_unknown_argument_keys_and_params_keys() -> TestResult {
        let al = T3BridgeAllowlist::default();
        for (key, val) in [
            ("freshContext", json!(true)),
            ("outputSchema", json!({"type": "object"})),
            ("environmentId", json!("remote-node-1")),
            ("files", json!(["/etc/passwd"])),
            ("attachments", json!([{"path": "/tmp/a"}])),
            ("command", json!("whoami")),
            ("script", json!("echo hi")),
            ("mcpServers", json!({})),
            ("settings", json!({})),
            ("runtimeMode", json!("full-access")),
            ("interactionMode", json!("default")),
            ("toolSummary", json!("Send message")),
        ] {
            let mut args = Map::new();
            args.insert("threadId".to_owned(), json!("t1"));
            args.insert("message".to_owned(), json!("hello"));
            args.insert(key.to_owned(), val);
            let req = json!({
                "jsonrpc": "2.0",
                "id": 13,
                "method": "tools/call",
                "params": {
                    "name": "t3_thread_send",
                    "arguments": Value::Object(args)
                }
            });
            let bytes = serde_json::to_vec(&req).map_err(|e| format!("ser: {e}"))?;
            assert_denied(
                al.evaluate_request_bytes(&bytes),
                AuditReason::ArgumentNotAllowed,
            )?;
        }

        // Extra key directly on `params` (e.g. `_meta`) must also be denied.
        let extra_param = json!({
            "jsonrpc": "2.0",
            "id": 14,
            "method": "tools/call",
            "params": {
                "name": "t3_thread_send",
                "arguments": { "threadId": "t1", "message": "hello" },
                "_meta": { "progressToken": 1 }
            }
        });
        let bytes = serde_json::to_vec(&extra_param).map_err(|e| format!("ser: {e}"))?;
        assert_denied(
            al.evaluate_request_bytes(&bytes),
            AuditReason::UnknownParamsField,
        )
    }

    #[test]
    fn denies_invalid_thread_id_values() -> TestResult {
        let al = T3BridgeAllowlist::default();
        let too_long = "a".repeat(MAX_THREAD_ID_BYTES + 1);
        for bad_id in [
            "",
            "has space",
            "has\nnewline",
            "../escape",
            "dir/thread",
            "dir\\thread",
            "thread\u{200B}",
            too_long.as_str(),
        ] {
            let req = json!({
                "jsonrpc": "2.0",
                "id": 15,
                "method": "tools/call",
                "params": {
                    "name": "t3_thread_send",
                    "arguments": { "threadId": bad_id, "message": "hi" }
                }
            });
            let bytes = serde_json::to_vec(&req).map_err(|e| format!("ser: {e}"))?;
            assert_denied(
                al.evaluate_request_bytes(&bytes),
                AuditReason::InvalidThreadId,
            )?;
        }
        Ok(())
    }

    #[test]
    fn enforces_thread_id_allowlist_and_denylist_with_deny_precedence() -> TestResult {
        let mut allowed = BTreeSet::new();
        allowed.insert("thread-ok".to_owned());
        allowed.insert("thread-both".to_owned());
        let mut blocked = BTreeSet::new();
        blocked.insert("thread-both".to_owned());

        let al = T3BridgeAllowlist::new(AllowlistConfig {
            allowed_thread_ids: Some(allowed),
            blocked_thread_ids: blocked,
            ..AllowlistConfig::default()
        });

        let ok_req = br#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"t3_thread_send","arguments":{"threadId":"thread-ok","message":"hi"}}}"#;
        assert_allowed(
            al.evaluate_request_bytes(ok_req),
            AllowedRequestKind::ThreadSend,
        )?;

        let unlisted = br#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"t3_thread_send","arguments":{"threadId":"thread-other","message":"hi"}}}"#;
        assert_denied(
            al.evaluate_request_bytes(unlisted),
            AuditReason::ThreadIdNotAllowed,
        )?;

        let both = br#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"t3_thread_send","arguments":{"threadId":"thread-both","message":"hi"}}}"#;
        assert_denied(
            al.evaluate_request_bytes(both),
            AuditReason::ThreadIdBlocked,
        )
    }

    #[test]
    fn denies_invalid_message_values() -> TestResult {
        let al = T3BridgeAllowlist::default();
        let too_long = "x".repeat(MAX_MESSAGE_BYTES + 1);
        for bad_msg in ["", "hello\0world", too_long.as_str()] {
            let req = json!({
                "jsonrpc": "2.0",
                "id": 16,
                "method": "tools/call",
                "params": {
                    "name": "t3_thread_send",
                    "arguments": { "threadId": "t1", "message": bad_msg }
                }
            });
            let bytes = serde_json::to_vec(&req).map_err(|e| format!("ser: {e}"))?;
            assert_denied(al.evaluate_request_bytes(&bytes), AuditReason::InvalidMessage)?;
        }

        // Exact max size must pass.
        let max_msg = "x".repeat(MAX_MESSAGE_BYTES);
        let req = json!({
            "jsonrpc": "2.0",
            "id": 17,
            "method": "tools/call",
            "params": {
                "name": "t3_thread_send",
                "arguments": { "threadId": "t1", "message": max_msg }
            }
        });
        let bytes = serde_json::to_vec(&req).map_err(|e| format!("ser: {e}"))?;
        assert_allowed(al.evaluate_request_bytes(&bytes), AllowedRequestKind::ThreadSend)?;
        Ok(())
    }

    #[test]
    fn denies_invalid_client_request_id_values() -> TestResult {
        let al = T3BridgeAllowlist::default();
        let too_long = "r".repeat(MAX_CLIENT_REQUEST_ID_BYTES + 1);
        for bad in ["", "bad id", "../id", "a/b", too_long.as_str()] {
            let req = json!({
                "jsonrpc": "2.0",
                "id": 18,
                "method": "tools/call",
                "params": {
                    "name": "t3_thread_send",
                    "arguments": { "threadId": "t1", "message": "hi", "clientRequestId": bad }
                }
            });
            let bytes = serde_json::to_vec(&req).map_err(|e| format!("ser: {e}"))?;
            assert_denied(
                al.evaluate_request_bytes(&bytes),
                AuditReason::InvalidClientRequestId,
            )?;
        }
        Ok(())
    }

    // --- Group F: Response Sanitization (JSON & SSE) ---

    #[test]
    fn sanitize_initialize_response_strips_all_non_tools_capabilities() -> TestResult {
        let upstream = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "result": {
                "protocolVersion": "2025-03-26",
                "serverInfo": { "name": "t3-code", "version": "1.0" },
                "capabilities": {
                    "tools": { "listChanged": true },
                    "resources": { "subscribe": true },
                    "prompts": { "listChanged": true },
                    "roots": { "listChanged": true },
                    "sampling": {},
                    "logging": {},
                    "completions": {},
                    "experimental": { "shell": true }
                }
            }
        });
        let sanitized = sanitize_initialize_response_value(upstream)
            .map_err(|e| format!("sanitize init failed: {e:?}"))?;
        assert_eq!(
            sanitized.pointer("/result/capabilities"),
            Some(&json!({ "tools": { "listChanged": false } }))
        );
        Ok(())
    }

    #[test]
    fn sanitize_tools_list_response_keeps_only_t3_thread_send_and_narrows_schema() -> TestResult {
        let upstream = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "result": {
                "tools": [
                    { "name": "delegate_task", "description": "danger", "inputSchema": {} },
                    { "name": "tool_call", "description": "meta bypass", "inputSchema": {} },
                    {
                        "name": "t3_thread_send",
                        "description": "Send message to thread",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "threadId": { "type": "string" },
                                "message": { "type": "string" },
                                "mode": { "type": "string", "enum": ["auto", "queue", "steer", "restart"] },
                                "freshContext": { "type": "boolean" },
                                "environmentId": { "type": "string" }
                            }
                        }
                    },
                    { "name": "bash", "description": "shell", "inputSchema": {} }
                ],
                "nextCursor": "secret-cursor"
            }
        });
        let sanitized = sanitize_tools_list_response_value(upstream)
            .map_err(|e| format!("sanitize tools/list failed: {e:?}"))?;
        let tools = sanitized
            .pointer("/result/tools")
            .and_then(Value::as_array)
            .ok_or_else(|| "missing tools array".to_owned())?;
        assert_eq!(tools.len(), 1);
        let only = tools.first().ok_or_else(|| "empty tools".to_owned())?;
        assert_eq!(only.get("name").and_then(Value::as_str), Some("t3_thread_send"));
        assert_eq!(only.pointer("/inputSchema/additionalProperties"), Some(&json!(false)));
        assert!(only.pointer("/inputSchema/properties/freshContext").is_none());
        assert!(only.pointer("/inputSchema/properties/environmentId").is_none());
        assert_eq!(
            only.pointer("/inputSchema/properties/mode/enum"),
            Some(&json!(["auto", "queue", "steer"]))
        );
        assert!(sanitized.pointer("/result/nextCursor").is_none());
        Ok(())
    }

    #[test]
    fn sanitize_sse_tools_list_and_initialize_frames() -> TestResult {
        let sse = concat!(
            "event: message\n",
            "data: {\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"tools\":[",
            "{\"name\":\"bash\",\"inputSchema\":{}},",
            "{\"name\":\"t3_thread_send\",\"description\":\"Send\",\"inputSchema\":{\"type\":\"object\",\"properties\":{\"freshContext\":{\"type\":\"boolean\"}}}}",
            "]}}\n\n"
        );
        let out = sanitize_upstream_response_bytes(
            AllowedRequestKind::ToolsList,
            true,
            sse.as_bytes(),
        )
        .map_err(|e| format!("sse sanitize failed: {e:?}"))?;
        let out_str = std::str::from_utf8(&out).map_err(|e| format!("utf8: {e}"))?;
        assert!(!out_str.contains("\"bash\""));
        assert!(!out_str.contains("freshContext"));
        assert!(out_str.contains("\"t3_thread_send\""));
        assert!(out_str.contains("\"additionalProperties\":false"));
        Ok(())
    }

    #[test]
    fn sanitize_sse_fails_closed_on_malformed_or_empty_data() {
        assert!(sanitize_upstream_response_bytes(
            AllowedRequestKind::ToolsList,
            true,
            b"event: message\ndata: {not-json}\n\n"
        )
        .is_err());
        assert!(sanitize_upstream_response_bytes(
            AllowedRequestKind::ToolsList,
            true,
            b": keepalive comment only\n\n"
        )
        .is_err());
        assert!(sanitize_upstream_response_bytes(
            AllowedRequestKind::ToolsList,
            false,
            br#"{"jsonrpc":"2.0","id":1,"result":{"tools":"not-an-array"}}"#
        )
        .is_err());
    }

    // --- Group G: Zero-Content Metadata-Only Audit Logging ---

    #[test]
    fn audit_log_never_contains_message_body_or_bearer_token() -> TestResult {
        let secret_msg = "SUPER_PRIVATE_MESSAGE_BODY_987654321";
        let secret_token = "Bearer SECRET_TOKEN_DO_NOT_LOG_XYZ999";

        let upstream = MockUpstream::spawn(|_req| {
            let body = br#"{"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text","text":"sent"}]}}"#;
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                std::str::from_utf8(body).unwrap_or("")
            )
            .into_bytes()
        })?;
        let up_cfg = LoopbackUpstream::parse(&upstream.url("/mcp"))
            .map_err(|e| format!("upstream parse: {e}"))?;
        let bind = LoopbackBindAddr::parse("127.0.0.1:0")
            .map_err(|e| format!("bind parse: {e}"))?;
        let audit = Arc::new(InMemoryAuditSink::default());
        let proxy = LoopbackHttpProxy::spawn(
            bind,
            up_cfg,
            T3BridgeAllowlist::default(),
            Arc::clone(&audit) as Arc<dyn AuditSink>,
        )
        .map_err(|e| format!("proxy spawn: {e}"))?;

        let payload = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "t3_thread_send",
                "arguments": {
                    "threadId": "thread-secret-id",
                    "message": secret_msg
                }
            }
        });
        let body = serde_json::to_vec(&payload).map_err(|e| format!("ser: {e}"))?;
        let (status, _, _) = post_json_http(
            proxy.local_addr(),
            "/mcp",
            &format!("Authorization: {secret_token}\r\n"),
            &body,
        )?;
        assert_eq!(status, 200);

        let events = audit.snapshot();
        assert_eq!(events.len(), 1);
        let serialized = serde_json::to_string(&events).map_err(|e| format!("ser audit: {e}"))?;
        assert!(!serialized.contains(secret_msg));
        assert!(!serialized.contains("SECRET_TOKEN"));
        assert!(!serialized.contains("thread-secret-id"));
        let ev = events.first().ok_or_else(|| "missing audit event".to_owned())?;
        assert_eq!(ev.message_bytes, Some(secret_msg.len()));
        assert_eq!(
            ev.thread_id_sha256_prefix.as_deref(),
            Some(thread_id_sha256_prefix("thread-secret-id").as_str())
        );

        proxy.stop();
        Ok(())
    }

    // --- Group H: Real Loopback TcpListener End-to-End Proxy Tests ---

    #[test]
    fn e2e_http_initialize_sanitizes_capabilities_and_forwards_session() -> TestResult {
        let upstream = MockUpstream::spawn(|_req| {
            let body = json!({
                "jsonrpc": "2.0",
                "id": 1,
                "result": {
                    "protocolVersion": "2025-03-26",
                    "capabilities": {
                        "tools": { "listChanged": true },
                        "resources": { "subscribe": true },
                        "prompts": {},
                        "sampling": {},
                        "experimental": { "root": true }
                    }
                }
            });
            let body_s = serde_json::to_string(&body).unwrap_or_default();
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nMcp-Session-Id: sess-abc-123\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body_s}",
                body_s.len()
            )
            .into_bytes()
        })?;
        let up_cfg = LoopbackUpstream::parse(&upstream.url("/mcp"))
            .map_err(|e| format!("up: {e}"))?;
        let proxy = LoopbackHttpProxy::spawn(
            LoopbackBindAddr::parse("127.0.0.1:0").map_err(|e| format!("bind: {e}"))?,
            up_cfg,
            T3BridgeAllowlist::default(),
            Arc::new(NoopAuditSink),
        )
        .map_err(|e| format!("spawn: {e}"))?;

        let req = br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"novie","version":"1"}}}"#;
        let (status, _, body) = post_json_http(proxy.local_addr(), "/mcp", "", req)?;
        assert_eq!(status, 200);
        assert_eq!(upstream.hits(), 1);
        let parsed: Value = serde_json::from_slice(&body).map_err(|e| format!("json: {e}"))?;
        assert_eq!(
            parsed.pointer("/result/capabilities"),
            Some(&json!({ "tools": { "listChanged": false } }))
        );
        proxy.stop();
        Ok(())
    }

    #[test]
    fn e2e_http_tools_list_json_and_sse_filter_to_only_t3_thread_send() -> TestResult {
        // 1. JSON upstream response
        let up_json = MockUpstream::spawn(|_req| {
            let body = json!({
                "jsonrpc": "2.0",
                "id": 2,
                "result": {
                    "tools": [
                        { "name": "delegate_task", "inputSchema": {} },
                        { "name": "t3_thread_send", "description": "send", "inputSchema": { "type": "object", "properties": { "freshContext": { "type": "boolean" } } } },
                        { "name": "schedule_task", "inputSchema": {} }
                    ]
                }
            });
            let s = serde_json::to_string(&body).unwrap_or_default();
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{s}",
                s.len()
            )
            .into_bytes()
        })?;
        let proxy_json = LoopbackHttpProxy::spawn(
            LoopbackBindAddr::parse("127.0.0.1:0").map_err(|e| format!("bind: {e}"))?,
            LoopbackUpstream::parse(&up_json.url("/mcp")).map_err(|e| format!("up: {e}"))?,
            T3BridgeAllowlist::default(),
            Arc::new(NoopAuditSink),
        )
        .map_err(|e| format!("spawn: {e}"))?;

        let list_req = br#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#;
        let (status, _, body) = post_json_http(proxy_json.local_addr(), "/mcp", "", list_req)?;
        assert_eq!(status, 200);
        let parsed: Value = serde_json::from_slice(&body).map_err(|e| format!("json: {e}"))?;
        let tools = parsed
            .pointer("/result/tools")
            .and_then(Value::as_array)
            .ok_or_else(|| "missing tools".to_owned())?;
        assert_eq!(tools.len(), 1);
        assert_eq!(
            tools.first().and_then(|t| t.get("name")).and_then(Value::as_str),
            Some("t3_thread_send")
        );
        proxy_json.stop();

        // 2. Chunked SSE upstream response
        let up_sse = MockUpstream::spawn(|_req| {
            let sse_payload = concat!(
                "event: message\n",
                "data: {\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"tools\":[",
                "{\"name\":\"tool_call\",\"inputSchema\":{}},",
                "{\"name\":\"t3_thread_send\",\"description\":\"send\",\"inputSchema\":{\"type\":\"object\"}}",
                "]}}\n\n"
            );
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{sse_payload}\r\n0\r\n\r\n",
                sse_payload.len()
            )
            .into_bytes()
        })?;
        let proxy_sse = LoopbackHttpProxy::spawn(
            LoopbackBindAddr::parse("127.0.0.1:0").map_err(|e| format!("bind: {e}"))?,
            LoopbackUpstream::parse(&up_sse.url("/mcp")).map_err(|e| format!("up: {e}"))?,
            T3BridgeAllowlist::default(),
            Arc::new(NoopAuditSink),
        )
        .map_err(|e| format!("spawn: {e}"))?;

        let (status, ct, body) = post_json_http(proxy_sse.local_addr(), "/mcp", "", list_req)?;
        assert_eq!(status, 200);
        assert!(ct.contains("text/event-stream"));
        let body_str = std::str::from_utf8(&body).map_err(|e| format!("utf8: {e}"))?;
        assert!(body_str.contains("\"t3_thread_send\""));
        assert!(!body_str.contains("\"tool_call\""));
        proxy_sse.stop();
        Ok(())
    }

    #[test]
    fn e2e_http_tools_call_t3_thread_send_preserves_safe_headers_and_strips_unsafe() -> TestResult {
        let upstream = MockUpstream::spawn(|_req| {
            let body = br#"{"jsonrpc":"2.0","id":7,"result":{"ok":true}}"#;
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                std::str::from_utf8(body).unwrap_or("")
            )
            .into_bytes()
        })?;
        let up_cfg = LoopbackUpstream::parse(&upstream.url("/mcp"))
            .map_err(|e| format!("up: {e}"))?;
        let expected_host = up_cfg.host_header().to_owned();
        let proxy = LoopbackHttpProxy::spawn(
            LoopbackBindAddr::parse("127.0.0.1:0").map_err(|e| format!("bind: {e}"))?,
            up_cfg,
            T3BridgeAllowlist::default(),
            Arc::new(NoopAuditSink),
        )
        .map_err(|e| format!("spawn: {e}"))?;

        let req_body = br#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"t3_thread_send","arguments":{"threadId":"t-123","message":"hello","mode":"queue"}}}"#;
        let raw_http = format!(
            "POST /mcp HTTP/1.1\r\nHost: evil.example\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nAuthorization: Bearer tok-123\r\nMcp-Session-Id: sess-99\r\nCookie: sid=stolen\r\nX-Forwarded-For: 1.2.3.4\r\n\r\n",
            req_body.len()
        );
        let mut full = raw_http.into_bytes();
        full.extend_from_slice(req_body);

        let (status, _, _) = send_raw_http(proxy.local_addr(), &full)?;
        assert_eq!(status, 200);
        assert_eq!(upstream.hits(), 1);

        let reqs = upstream.requests();
        let recorded = reqs.first().ok_or_else(|| "missing recorded req".to_owned())?;
        assert_eq!(recorded.method, "POST");
        assert_eq!(recorded.path, "/mcp");
        assert!(recorded
            .headers
            .iter()
            .any(|(k, v)| k == "authorization" && v == "Bearer tok-123"));
        assert!(recorded
            .headers
            .iter()
            .any(|(k, v)| k == "mcp-session-id" && v == "sess-99"));
        assert!(recorded
            .headers
            .iter()
            .any(|(k, v)| k == "host" && v == expected_host.as_str()));
        assert!(!recorded.headers.iter().any(|(k, _)| k == "cookie"));
        assert!(!recorded
            .headers
            .iter()
            .any(|(k, _)| k == "x-forwarded-for"));

        proxy.stop();
        Ok(())
    }

    #[test]
    fn e2e_http_forbidden_tools_denied_locally_with_zero_upstream_hits() -> TestResult {
        let upstream = MockUpstream::spawn(|_req| {
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}".to_vec()
        })?;
        let proxy = LoopbackHttpProxy::spawn(
            LoopbackBindAddr::parse("127.0.0.1:0").map_err(|e| format!("bind: {e}"))?,
            LoopbackUpstream::parse(&upstream.url("/mcp")).map_err(|e| format!("up: {e}"))?,
            T3BridgeAllowlist::default(),
            Arc::new(NoopAuditSink),
        )
        .map_err(|e| format!("spawn: {e}"))?;

        for tool in [
            "delegate_task",
            "tool_call",
            "tool_search",
            "schedule_task",
            "t3_thread_launch",
            "t3_thread_send_attachments",
            "t3_project_create",
            "preview_open",
            "device_open",
            "request_secret",
            "bash",
            "mcp_add_server",
            "settings_update",
        ] {
            let payload = json!({
                "jsonrpc": "2.0",
                "id": 99,
                "method": "tools/call",
                "params": { "name": tool, "arguments": { "threadId": "t1", "message": "x" } }
            });
            let bytes = serde_json::to_vec(&payload).map_err(|e| format!("ser: {e}"))?;
            let (status, _, resp_body) =
                post_json_http(proxy.local_addr(), "/mcp", "", &bytes)?;
            assert_eq!(status, 403);
            let parsed: Value =
                serde_json::from_slice(&resp_body).map_err(|e| format!("resp json: {e}"))?;
            assert_eq!(parsed.pointer("/error/code"), Some(&json!(JSONRPC_ERR_POLICY_DENIED)));
            assert_eq!(parsed.pointer("/error/message"), Some(&json!("tool_not_allowed")));
        }

        assert_eq!(upstream.hits(), 0);
        proxy.stop();
        Ok(())
    }

    #[test]
    fn e2e_http_forbidden_args_and_restart_mode_denied_with_zero_upstream_hits() -> TestResult {
        let upstream = MockUpstream::spawn(|_req| {
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}".to_vec()
        })?;
        let proxy = LoopbackHttpProxy::spawn(
            LoopbackBindAddr::parse("127.0.0.1:0").map_err(|e| format!("bind: {e}"))?,
            LoopbackUpstream::parse(&upstream.url("/mcp")).map_err(|e| format!("up: {e}"))?,
            T3BridgeAllowlist::default(),
            Arc::new(NoopAuditSink),
        )
        .map_err(|e| format!("spawn: {e}"))?;

        let cases = [
            json!({"threadId": "t1", "message": "hi", "mode": "restart"}),
            json!({"threadId": "t1", "message": "hi", "freshContext": true}),
            json!({"threadId": "t1", "message": "hi", "environmentId": "remote-node-1"}),
            json!({"threadId": "t1", "message": "hi", "attachments": []}),
            json!({"threadId": "t1", "message": "hi\0nul"}),
            json!({"threadId": "../etc", "message": "hi"}),
        ];

        for args in cases {
            let req = json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": { "name": "t3_thread_send", "arguments": args }
            });
            let bytes = serde_json::to_vec(&req).map_err(|e| format!("ser: {e}"))?;
            let (status, _, _) = post_json_http(proxy.local_addr(), "/mcp", "", &bytes)?;
            assert!(status == 400 || status == 403);
        }

        assert_eq!(upstream.hits(), 0);
        proxy.stop();
        Ok(())
    }

    #[test]
    fn e2e_http_smuggling_batch_dup_keys_and_obfuscated_names_denied_with_zero_upstream_hits()
    -> TestResult {
        let upstream = MockUpstream::spawn(|_req| {
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}".to_vec()
        })?;
        let proxy = LoopbackHttpProxy::spawn(
            LoopbackBindAddr::parse("127.0.0.1:0").map_err(|e| format!("bind: {e}"))?,
            LoopbackUpstream::parse(&upstream.url("/mcp")).map_err(|e| format!("up: {e}"))?,
            T3BridgeAllowlist::default(),
            Arc::new(NoopAuditSink),
        )
        .map_err(|e| format!("spawn: {e}"))?;

        let payloads: [&[u8]; 4] = [
            br#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#,
            br#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"t3_thread_send","name":"delegate_task","arguments":{"threadId":"t1","message":"hi"}}}"#,
            br#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"t3_thread_send","\u006eame":"delegate_task","arguments":{"threadId":"t1","message":"hi"}}}"#,
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"t3_thread_send\u{200B}\",\"arguments\":{\"threadId\":\"t1\",\"message\":\"hi\"}}}".as_bytes(),
        ];

        for body in payloads {
            let (status, _, _) = post_json_http(proxy.local_addr(), "/mcp", "", body)?;
            assert!(status == 400 || status == 403);
        }

        assert_eq!(upstream.hits(), 0);
        proxy.stop();
        Ok(())
    }

    #[test]
    fn e2e_http_rejects_disallowed_methods_paths_content_types_and_upgrade_headers() -> TestResult {
        let upstream = MockUpstream::spawn(|_req| {
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}".to_vec()
        })?;
        let proxy = LoopbackHttpProxy::spawn(
            LoopbackBindAddr::parse("127.0.0.1:0").map_err(|e| format!("bind: {e}"))?,
            LoopbackUpstream::parse(&upstream.url("/mcp")).map_err(|e| format!("up: {e}"))?,
            T3BridgeAllowlist::new(AllowlistConfig {
                max_body_bytes: 256,
                ..AllowlistConfig::default()
            }),
            Arc::new(NoopAuditSink),
        )
        .map_err(|e| format!("spawn: {e}"))?;

        let ping = br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
        let big = "a".repeat(300);

        let bad_requests = [
            b"GET /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n".to_vec(),
            b"PUT /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\n\r\n".to_vec(),
            b"OPTIONS /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n".to_vec(),
            b"TRACE /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n".to_vec(),
            format!("POST /mcp?x=1 HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}", ping.len(), std::str::from_utf8(ping).unwrap_or("")).into_bytes(),
            format!("POST /mcp/../admin HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}", ping.len(), std::str::from_utf8(ping).unwrap_or("")).into_bytes(),
            format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n{}", ping.len(), std::str::from_utf8(ping).unwrap_or("")).into_bytes(),
            format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nUpgrade: websocket\r\nContent-Length: {}\r\n\r\n{}", ping.len(), std::str::from_utf8(ping).unwrap_or("")).into_bytes(),
            format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nContent-Length: {}\r\n\r\n{}", ping.len(), std::str::from_utf8(ping).unwrap_or("")).into_bytes(),
            format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{big}", big.len()).into_bytes(),
        ];

        for raw in bad_requests {
            let (status, _, _) = send_raw_http(proxy.local_addr(), &raw)?;
            assert!(status >= 400, "expected 4xx status, got {status}");
        }

        assert_eq!(upstream.hits(), 0);
        proxy.stop();
        Ok(())
    }

    #[test]
    fn e2e_http_delete_requires_valid_session_id_and_empty_body() -> TestResult {
        let upstream = MockUpstream::spawn(|_req| {
            b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
        })?;
        let proxy = LoopbackHttpProxy::spawn(
            LoopbackBindAddr::parse("127.0.0.1:0").map_err(|e| format!("bind: {e}"))?,
            LoopbackUpstream::parse(&upstream.url("/mcp")).map_err(|e| format!("up: {e}"))?,
            T3BridgeAllowlist::default(),
            Arc::new(NoopAuditSink),
        )
        .map_err(|e| format!("spawn: {e}"))?;

        let (s1, _, _) = send_raw_http(
            proxy.local_addr(),
            b"DELETE /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        )?;
        assert_eq!(s1, 400);

        let (s2, _, _) = send_raw_http(
            proxy.local_addr(),
            b"DELETE /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nMcp-Session-Id: sess-1\r\nContent-Length: 2\r\n\r\n{}",
        )?;
        assert_eq!(s2, 400);
        assert_eq!(upstream.hits(), 0);

        let (s3, _, _) = send_raw_http(
            proxy.local_addr(),
            b"DELETE /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nMcp-Session-Id: sess-1\r\n\r\n",
        )?;
        assert_eq!(s3, 204);
        assert_eq!(upstream.hits(), 1);

        proxy.stop();
        Ok(())
    }

    #[test]
    fn e2e_http_upstream_malformed_tools_list_fails_closed_502() -> TestResult {
        let upstream = MockUpstream::spawn(|_req| {
            let sse = "event: message\ndata: {corrupt-json-from-upstream}\n\n";
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sse}",
                sse.len()
            )
            .into_bytes()
        })?;
        let proxy = LoopbackHttpProxy::spawn(
            LoopbackBindAddr::parse("127.0.0.1:0").map_err(|e| format!("bind: {e}"))?,
            LoopbackUpstream::parse(&upstream.url("/mcp")).map_err(|e| format!("up: {e}"))?,
            T3BridgeAllowlist::default(),
            Arc::new(NoopAuditSink),
        )
        .map_err(|e| format!("spawn: {e}"))?;

        let list_req = br#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#;
        let (status, _, body) = post_json_http(proxy.local_addr(), "/mcp", "", list_req)?;
        assert_eq!(status, 502);
        let body_str = std::str::from_utf8(&body).map_err(|e| format!("utf8: {e}"))?;
        assert!(!body_str.contains("corrupt-json-from-upstream"));
        assert!(body_str.contains("upstream_sanitization_failed"));

        proxy.stop();
        Ok(())
    }

    #[test]
    fn e2e_stdio_filter_allows_send_and_denies_forbidden_with_zero_upstream_hits() -> TestResult {
        let upstream = MockUpstream::spawn(|req| {
            let parsed: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
            let method = parsed.get("method").and_then(Value::as_str).unwrap_or("");
            match method {
                "initialize" => {
                    let body = json!({
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": {
                            "protocolVersion": "2025-03-26",
                            "capabilities": {
                                "tools": { "listChanged": true },
                                "resources": { "subscribe": true }
                            }
                        }
                    });
                    let s = serde_json::to_string(&body).unwrap_or_default();
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nMcp-Session-Id: stdio-sess-1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{s}",
                        s.len()
                    )
                    .into_bytes()
                }
                "tools/list" => {
                    let body = json!({
                        "jsonrpc": "2.0",
                        "id": 2,
                        "result": {
                            "tools": [
                                { "name": "delegate_task", "inputSchema": {} },
                                { "name": "t3_thread_send", "description": "send", "inputSchema": {} }
                            ]
                        }
                    });
                    let s = serde_json::to_string(&body).unwrap_or_default();
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{s}",
                        s.len()
                    )
                    .into_bytes()
                }
                _ => {
                    let body = json!({
                        "jsonrpc": "2.0",
                        "id": 3,
                        "result": { "ok": true }
                    });
                    let s = serde_json::to_string(&body).unwrap_or_default();
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{s}",
                        s.len()
                    )
                    .into_bytes()
                }
            }
        })?;

        let up_cfg = LoopbackUpstream::parse(&upstream.url("/mcp"))
            .map_err(|e| format!("up: {e}"))?;
        let mut session = StdioFilterSession::new(
            T3BridgeAllowlist::default(),
            up_cfg,
            Some("Bearer stdio-secret".to_owned()),
        );
        let audit = InMemoryAuditSink::default();

        // 1. initialize
        let init_out = session
            .process_line(
                r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{}}}"#,
                &audit,
            )
            .ok_or_else(|| "expected init output".to_owned())?;
        assert!(init_out.contains("\"listChanged\":false"));
        assert!(!init_out.contains("resources"));
        assert_eq!(session.mcp_session_id(), Some("stdio-sess-1"));
        assert_eq!(upstream.hits(), 1);

        // 2. tools/list
        let list_out = session
            .process_line(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#, &audit)
            .ok_or_else(|| "expected tools/list output".to_owned())?;
        assert!(list_out.contains("\"t3_thread_send\""));
        assert!(!list_out.contains("delegate_task"));
        assert_eq!(upstream.hits(), 2);

        // 3. forbidden tools MUST NOT hit upstream
        let deny1 = session
            .process_line(
                r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"delegate_task","arguments":{}}}"#,
                &audit,
            )
            .ok_or_else(|| "expected deny output".to_owned())?;
        assert!(deny1.contains("tool_not_allowed"));
        let deny2 = session
            .process_line(
                r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"tool_call","arguments":{"name":"bash"}}}"#,
                &audit,
            )
            .ok_or_else(|| "expected deny2 output".to_owned())?;
        assert!(deny2.contains("tool_not_allowed"));
        assert_eq!(upstream.hits(), 2);

        // 4. allowed t3_thread_send forwards with preserved session id
        let ok_out = session
            .process_line(
                r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"t3_thread_send","arguments":{"threadId":"t-9","message":"hello from stdio"}}}"#,
                &audit,
            )
            .ok_or_else(|| "expected send output".to_owned())?;
        assert!(ok_out.contains("\"ok\":true"));
        assert_eq!(upstream.hits(), 3);

        let reqs = upstream.requests();
        let last = reqs.last().ok_or_else(|| "missing last req".to_owned())?;
        assert!(last
            .headers
            .iter()
            .any(|(k, v)| k == "mcp-session-id" && v == "stdio-sess-1"));
        assert!(last
            .headers
            .iter()
            .any(|(k, v)| k == "authorization" && v == "Bearer stdio-secret"));

        Ok(())
    }

    #[test]
    fn e2e_http_notifications_initialized_accepts_202_empty_body() -> TestResult {
        let upstream = MockUpstream::spawn(|_req| {
            b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
        })?;
        let proxy = LoopbackHttpProxy::spawn(
            LoopbackBindAddr::parse("127.0.0.1:0").map_err(|e| format!("bind: {e}"))?,
            LoopbackUpstream::parse(&upstream.url("/mcp")).map_err(|e| format!("up: {e}"))?,
            T3BridgeAllowlist::default(),
            Arc::new(NoopAuditSink),
        )
        .map_err(|e| format!("spawn: {e}"))?;

        let notif = br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        let (status, _, body) = post_json_http(proxy.local_addr(), "/mcp", "", notif)?;
        assert_eq!(status, 202);
        assert!(body.is_empty());
        assert_eq!(upstream.hits(), 1);
        proxy.stop();
        Ok(())
    }

    #[test]
    fn thread_id_sha256_prefix_is_deterministic_12_lowercase_hex() {
        let h1 = thread_id_sha256_prefix("mcp:launch:test-thread");
        let h2 = thread_id_sha256_prefix("mcp:launch:test-thread");
        let h3 = thread_id_sha256_prefix("mcp:launch:other-thread");
        assert_eq!(h1, h2);
        assert_ne!(h1, h3);
        assert_eq!(h1.len(), 12);
        assert!(h1
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
    }
}
