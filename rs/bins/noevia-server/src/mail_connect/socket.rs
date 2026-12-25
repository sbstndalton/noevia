//! Unix-socket client for the isolated mail service (`MAIL-PLAN.md`, section "final").
//!
//! One JSON line each way, one fresh connection per request, strict size and time limits
//! (at most 20 s). Every answer object denies unknown and duplicate fields; any unexpected
//! word, shape, type, or extra field drops the entire answer and returns only a fixed code.
//!
//! The long-lived key and client secret never reach this server. Response bytes and serde
//! error strings (which can quote input) are never logged or returned.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use zeroize::Zeroizing;

/// Hard cap on the serialized request line sent to the mail service.
pub const MAX_REQUEST_BYTES: usize = 16 * 1024;
/// Hard cap on a single JSON response line from the mail service.
pub const MAX_RESPONSE_BYTES: usize = 64 * 1024;
/// Maximum allowed timeout for any single mail-service request.
pub const MAX_TIMEOUT: Duration = Duration::from_secs(20);

/// Closed list of mailbox ids.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MailboxId {
    His,
    Novie,
}

impl MailboxId {
    pub const ALL: [MailboxId; 2] = [MailboxId::His, MailboxId::Novie];

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "his" => Some(Self::His),
            "novie" => Some(Self::Novie),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::His => "his",
            Self::Novie => "novie",
        }
    }

    /// The OAuth scope requested from Google, fixed in code per mailbox.
    pub fn google_scope(self) -> &'static str {
        match self {
            Self::His => "https://www.googleapis.com/auth/gmail.readonly",
            Self::Novie => "https://www.googleapis.com/auth/gmail.modify",
        }
    }

    pub fn index(self) -> usize {
        match self {
            Self::His => 0,
            Self::Novie => 1,
        }
    }
}

/// Closed list of mailbox states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MailState {
    None,
    Waiting,
    Connected,
    Ended,
    Unknown,
}

impl MailState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Waiting => "waiting",
            Self::Connected => "connected",
            Self::Ended => "ended",
            Self::Unknown => "unknown",
        }
    }
}

/// Closed list of reasons for `ended`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndReason {
    Refused,
    Project,
    Rights,
    SwitchedOff,
    Us,
}

/// Closed list of granted Gmail rights.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Right {
    Read,
    Modify,
}

/// Fixed error codes returned by the socket client (never contains response data).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceError {
    IoError,
    Timeout,
    Oversized,
    BadAnswer,
}

impl ServiceError {
    pub fn code(self) -> &'static str {
        match self {
            Self::IoError => "io_error",
            Self::Timeout => "timeout",
            Self::Oversized => "oversized",
            Self::BadAnswer => "bad_answer",
        }
    }
}

/// One row from `{"do":"accounts"}`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountRow {
    pub id: MailboxId,
    pub state: MailState,
    pub address: Option<String>,
    pub since: Option<String>,
    #[serde(rename = "lastRead")]
    pub last_read: Option<String>,
    #[serde(rename = "endedAt")]
    pub ended_at: Option<String>,
    pub reason: Option<EndReason>,
    pub rights: Vec<Right>,
    pub client: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AccountsReply {
    accounts: Vec<AccountRow>,
}

/// Validated answer from `{"do":"connect", ...}`.
#[derive(Debug, PartialEq, Eq)]
pub enum ConnectOutcome {
    Connected,
    OtherAccount { address: String },
    Rights,
    Failed { code: ConnectFailCode },
}

/// Mapped codes from `{"result":"failed","code":"..."}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectFailCode {
    TooOld,
    Project,
    SwitchedOff,
    Away,
    ConnectedAlready,
    BadRequest,
    Unknown,
}

impl ConnectFailCode {
    fn from_wire(code: &str) -> Option<Self> {
        // Must be a short lowercase word; reject junk/control chars/spaces.
        if code.is_empty()
            || code.len() > 64
            || !code
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        {
            return None;
        }
        Some(match code {
            "too_old" => Self::TooOld,
            "project" => Self::Project,
            "switched_off" => Self::SwitchedOff,
            "away" => Self::Away,
            "connected_already" => Self::ConnectedAlready,
            "bad_request" => Self::BadRequest,
            _ => Self::Unknown,
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case", deny_unknown_fields)]
enum ConnectReplyWire {
    Connected {},
    OtherAccount { address: String },
    Rights {},
    Failed { code: String },
}

/// Validated answer from `{"do":"disconnect","id":"..."}`.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DisconnectReply {
    pub disconnected: bool,
    #[serde(rename = "revokedAtGoogle")]
    pub revoked_at_google: bool,
}

#[derive(Serialize)]
#[serde(tag = "do", rename_all = "lowercase")]
enum RequestWire<'a> {
    Accounts {},
    Connect {
        id: MailboxId,
        code: &'a str,
        verifier: &'a str,
        redirect: &'a str,
    },
    Disconnect {
        id: MailboxId,
    },
}

/// Rejects any JSON input that contains duplicate keys in any object, invalid JSON, or
/// non-UTF-8 bytes. Runs before typed deserialization so duplicate keys like
/// `{"result":"rights","result":"connected"}` can never slip through.
struct NoDupKeys;

impl<'de> serde::de::DeserializeSeed<'de> for NoDupKeys {
    type Value = ();

    fn deserialize<D>(self, deserializer: D) -> Result<(), D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct V;

        impl<'de> serde::de::Visitor<'de> for V {
            type Value = ();

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("strict JSON with unique object keys")
            }

            fn visit_bool<E>(self, _: bool) -> Result<(), E> {
                Ok(())
            }

            fn visit_i64<E>(self, _: i64) -> Result<(), E> {
                Ok(())
            }

            fn visit_u64<E>(self, _: u64) -> Result<(), E> {
                Ok(())
            }

            fn visit_f64<E>(self, _: f64) -> Result<(), E> {
                Ok(())
            }

            fn visit_str<E>(self, _: &str) -> Result<(), E> {
                Ok(())
            }

            fn visit_string<E>(self, _: String) -> Result<(), E> {
                Ok(())
            }

            fn visit_unit<E>(self) -> Result<(), E> {
                Ok(())
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<(), A::Error>
            where
                A: serde::de::SeqAccess<'de>,
            {
                while seq.next_element_seed(NoDupKeys)?.is_some() {}
                Ok(())
            }

            fn visit_map<A>(self, mut map: A) -> Result<(), A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                let mut seen: std::collections::BTreeSet<String> =
                    std::collections::BTreeSet::new();
                while let Some(key) = map.next_key::<String>()? {
                    if !seen.insert(key) {
                        return Err(serde::de::Error::custom("duplicate key"));
                    }
                    map.next_value_seed(NoDupKeys)?;
                }
                Ok(())
            }
        }

        deserializer.deserialize_any(V)
    }
}

fn parse_strict<T: serde::de::DeserializeOwned>(line: &[u8]) -> Result<T, ServiceError> {
    if line.is_empty() || line.len() > MAX_RESPONSE_BYTES {
        return Err(ServiceError::BadAnswer);
    }
    let text = std::str::from_utf8(line).map_err(|_| ServiceError::BadAnswer)?;
    let trimmed = text.trim_end_matches(['\r', '\n']);
    if trimmed.is_empty() || trimmed.contains('\n') || trimmed.contains('\r') {
        return Err(ServiceError::BadAnswer);
    }
    // Check unique keys across the entire JSON document first.
    let mut de = serde_json::Deserializer::from_str(trimmed);
    serde::de::DeserializeSeed::deserialize(NoDupKeys, &mut de)
        .map_err(|_| ServiceError::BadAnswer)?;
    de.end().map_err(|_| ServiceError::BadAnswer)?;
    serde_json::from_str::<T>(trimmed).map_err(|_| ServiceError::BadAnswer)
}

fn valid_text(v: &str, max_len: usize) -> bool {
    !v.is_empty() && v.len() <= max_len && !v.chars().any(|c| c.is_control())
}

fn valid_client_id(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 256
        && v.bytes().all(|b| b.is_ascii_graphic())
}

fn valid_address(v: &str) -> bool {
    valid_text(v, 254) && !v.chars().any(char::is_whitespace)
}

fn valid_timestamp(v: &str) -> bool {
    valid_text(v, 64)
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-:.+Z".contains(&b))
}

pub fn validate_accounts_json(line: &[u8]) -> Result<Vec<AccountRow>, ServiceError> {
    let parsed: AccountsReply = parse_strict(line)?;
    if parsed.accounts.len() > MailboxId::ALL.len() {
        return Err(ServiceError::BadAnswer);
    }
    let mut seen_ids = [false; 2];
    for row in &parsed.accounts {
        if seen_ids[row.id.index()] {
            return Err(ServiceError::BadAnswer);
        }
        seen_ids[row.id.index()] = true;
        if let Some(addr) = row.address.as_deref() {
            if !valid_address(addr) {
                return Err(ServiceError::BadAnswer);
            }
        }
        if let Some(ts) = row.since.as_deref() {
            if !valid_timestamp(ts) {
                return Err(ServiceError::BadAnswer);
            }
        }
        if let Some(ts) = row.last_read.as_deref() {
            if !valid_timestamp(ts) {
                return Err(ServiceError::BadAnswer);
            }
        }
        if let Some(ts) = row.ended_at.as_deref() {
            if !valid_timestamp(ts) {
                return Err(ServiceError::BadAnswer);
            }
        }
        if row.rights.len() > 2 {
            return Err(ServiceError::BadAnswer);
        }
        if row.rights.len() == 2 && row.rights[0] == row.rights[1] {
            return Err(ServiceError::BadAnswer);
        }
        if let Some(client) = row.client.as_deref() {
            if !valid_client_id(client) {
                return Err(ServiceError::BadAnswer);
            }
        }
    }
    Ok(parsed.accounts)
}

pub fn validate_connect_json(line: &[u8]) -> Result<ConnectOutcome, ServiceError> {
    let parsed: ConnectReplyWire = parse_strict(line)?;
    match parsed {
        ConnectReplyWire::Connected {} => Ok(ConnectOutcome::Connected),
        ConnectReplyWire::OtherAccount { address } => {
            if !valid_address(&address) {
                return Err(ServiceError::BadAnswer);
            }
            Ok(ConnectOutcome::OtherAccount { address })
        }
        ConnectReplyWire::Rights {} => Ok(ConnectOutcome::Rights),
        ConnectReplyWire::Failed { code } => {
            let mapped = ConnectFailCode::from_wire(&code).ok_or(ServiceError::BadAnswer)?;
            Ok(ConnectOutcome::Failed { code: mapped })
        }
    }
}

pub fn validate_disconnect_json(line: &[u8]) -> Result<DisconnectReply, ServiceError> {
    parse_strict(line)
}

/// Sends one JSON line over a fresh Unix socket connection and reads one JSON line back.
/// Bounded by `timeout` (clamped to [`MAX_TIMEOUT`]) and [`MAX_RESPONSE_BYTES`].
async fn exchange(
    socket_path: &std::path::Path,
    timeout: Duration,
    req: &RequestWire<'_>,
) -> Result<Zeroizing<Vec<u8>>, ServiceError> {
    let limit = timeout.min(MAX_TIMEOUT);
    let mut payload = Zeroizing::new(serde_json::to_vec(req).map_err(|_| ServiceError::BadAnswer)?);
    if payload.len() + 1 > MAX_REQUEST_BYTES {
        return Err(ServiceError::BadAnswer);
    }
    payload.push(b'\n');

    let io_fut = async {
        let mut stream = UnixStream::connect(socket_path)
            .await
            .map_err(|_| ServiceError::IoError)?;
        stream
            .write_all(&payload)
            .await
            .map_err(|_| ServiceError::IoError)?;
        stream.flush().await.map_err(|_| ServiceError::IoError)?;
        // Signal end of request so line-or-EOF servers respond cleanly.
        let _ = stream.shutdown().await;

        let mut reader = BufReader::new(stream);
        let mut buf = Zeroizing::new(Vec::with_capacity(512));
        loop {
            let available = reader.fill_buf().await.map_err(|_| ServiceError::IoError)?;
            if available.is_empty() {
                break;
            }
            if let Some(pos) = available.iter().position(|&b| b == b'\n') {
                let take = pos + 1;
                if buf.len() + take > MAX_RESPONSE_BYTES + 1 {
                    return Err(ServiceError::Oversized);
                }
                buf.extend_from_slice(&available[..take]);
                reader.consume(take);
                break;
            }
            if buf.len() + available.len() > MAX_RESPONSE_BYTES {
                return Err(ServiceError::Oversized);
            }
            let len = available.len();
            buf.extend_from_slice(available);
            reader.consume(len);
        }
        if buf.is_empty() {
            return Err(ServiceError::BadAnswer);
        }
        Ok(buf)
    };

    tokio::time::timeout(limit, io_fut)
        .await
        .map_err(|_| ServiceError::Timeout)?
}

pub async fn fetch_accounts(
    socket_path: &std::path::Path,
    timeout: Duration,
) -> Result<Vec<AccountRow>, ServiceError> {
    let raw = exchange(socket_path, timeout, &RequestWire::Accounts {}).await?;
    validate_accounts_json(&raw)
}

pub async fn connect_mailbox(
    socket_path: &std::path::Path,
    timeout: Duration,
    id: MailboxId,
    code: &str,
    verifier: &str,
    redirect: &str,
) -> Result<ConnectOutcome, ServiceError> {
    let raw = exchange(
        socket_path,
        timeout,
        &RequestWire::Connect {
            id,
            code,
            verifier,
            redirect,
        },
    )
    .await?;
    validate_connect_json(&raw)
}

pub async fn disconnect_mailbox(
    socket_path: &std::path::Path,
    timeout: Duration,
    id: MailboxId,
) -> Result<DisconnectReply, ServiceError> {
    let raw = exchange(socket_path, timeout, &RequestWire::Disconnect { id }).await?;
    validate_disconnect_json(&raw)
}
