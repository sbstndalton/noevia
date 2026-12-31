//! Unix-socket client for the isolated mail service (`MAIL-PLAN.md`, section "final").
//!
//! One JSON line each way, one fresh connection per request, strict size and time limits
//! (at most 20 s). Before sending any bytes, verifies the path is a non-symlink Unix socket
//! (parent walk with `O_NOFOLLOW`) and that `SO_PEERCRED` matches [`MAIL_SERVICE_UID`].
//! Every answer object denies unknown and duplicate fields; any unexpected word, shape,
//! type, extra field, or unterminated line drops the entire answer and returns only a fixed code.
//!
//! The long-lived key and client secret never reach this server. Response bytes and serde
//! error strings (which can quote input) are never logged or returned.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use zeroize::Zeroizing;

/// UID of the isolated mail service process that must own the peer end of the control socket.
/// Checked via `SO_PEERCRED` (`stream.peer_cred()`) after connecting and before sending any bytes.
pub const MAIL_SERVICE_UID: u32 = 10101;

/// Hard cap on the serialized request line sent to the mail service.
pub const MAX_REQUEST_BYTES: usize = 16 * 1024;
/// Hard cap on a single JSON response line (content bytes, excluding the trailing `\n`).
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
    BadSocket,
    PeerRefused,
    Timeout,
    Oversized,
    BadAnswer,
}

impl ServiceError {
    pub fn code(self) -> &'static str {
        match self {
            Self::IoError => "io_error",
            Self::BadSocket => "bad_socket",
            Self::PeerRefused => "peer_refused",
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
    let text = std::str::from_utf8(line).map_err(|_| ServiceError::BadAnswer)?;
    let trimmed = text.trim_end_matches(['\r', '\n']);
    if trimmed.is_empty()
        || trimmed.len() > MAX_RESPONSE_BYTES
        || trimmed.contains('\n')
        || trimmed.contains('\r')
    {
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
    !v.is_empty() && v.len() <= 256 && v.bytes().all(|b| b.is_ascii_graphic())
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
    let mut seen_ids: Vec<MailboxId> = Vec::new();
    for row in &parsed.accounts {
        if seen_ids.contains(&row.id) {
            return Err(ServiceError::BadAnswer);
        }
        seen_ids.push(row.id);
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
        if matches!(row.rights.as_slice(), [a, b] if a == b) {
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

/// Walks every parent directory with `O_DIRECTORY | O_NOFOLLOW` and checks with `SYMLINK_NOFOLLOW`
/// that the leaf is a real Unix socket (not a symlink, regular file, FIFO, or directory).
fn check_socket_path_nofollow(path: &std::path::Path) -> Result<(), ServiceError> {
    use rustix::fs::{open, openat, statat, AtFlags, FileType, Mode, OFlags};
    use std::path::Component;

    let mut comps: Vec<&std::ffi::OsStr> = Vec::new();
    for c in path.components() {
        match c {
            Component::RootDir => {}
            Component::Normal(seg) => comps.push(seg),
            _ => return Err(ServiceError::BadSocket),
        }
    }
    let Some((leaf, parents)) = comps.split_last() else {
        return Err(ServiceError::BadSocket);
    };
    let mut dir_fd = open(
        "/",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|_| ServiceError::BadSocket)?;
    for seg in parents {
        dir_fd = openat(
            &dir_fd,
            *seg,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|_| ServiceError::BadSocket)?;
    }
    let st = statat(&dir_fd, *leaf, AtFlags::SYMLINK_NOFOLLOW)
        .map_err(|_| ServiceError::BadSocket)?;
    if FileType::from_raw_mode(st.st_mode) != FileType::Socket {
        return Err(ServiceError::BadSocket);
    }
    Ok(())
}

/// Sends one JSON line over a fresh Unix socket connection and reads one `\n`-terminated JSON
/// line back. Verifies path type/no-symlink and `SO_PEERCRED` UID before sending any bytes.
/// Bounded by `timeout` (clamped to [`MAX_TIMEOUT`]) and [`MAX_RESPONSE_BYTES`].
async fn exchange(
    socket_path: &std::path::Path,
    expected_peer_uid: u32,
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
        let path_owned = socket_path.to_path_buf();
        tokio::task::spawn_blocking(move || check_socket_path_nofollow(&path_owned))
            .await
            .map_err(|_| ServiceError::BadSocket)??;

        let mut stream = UnixStream::connect(socket_path)
            .await
            .map_err(|_| ServiceError::IoError)?;

        // Check peer credentials BEFORE writing a single byte (authoritative over path checks).
        let cred = stream.peer_cred().map_err(|_| ServiceError::PeerRefused)?;
        if cred.uid() != expected_peer_uid {
            return Err(ServiceError::PeerRefused);
        }

        stream
            .write_all(&payload)
            .await
            .map_err(|_| ServiceError::IoError)?;
        stream.flush().await.map_err(|_| ServiceError::IoError)?;
        // Signal end of request so line-or-EOF servers respond cleanly.
        let _ = stream.shutdown().await;

        let mut reader = BufReader::new(stream);
        let mut buf = Zeroizing::new(Vec::with_capacity(512));
        let mut saw_nl = false;
        loop {
            let available = reader.fill_buf().await.map_err(|_| ServiceError::IoError)?;
            if available.is_empty() {
                break;
            }
            // Two parts only when there is a newline: the line before it, and the rest.
            let mut parts = available.splitn(2, |&b| b == b'\n');
            if let (Some(head), Some(_)) = (parts.next(), parts.next()) {
                if buf.len() + head.len() > MAX_RESPONSE_BYTES {
                    return Err(ServiceError::Oversized);
                }
                let used = head.len() + 1;
                buf.extend_from_slice(head);
                reader.consume(used);
                saw_nl = true;
                break;
            }
            if buf.len() + available.len() > MAX_RESPONSE_BYTES {
                return Err(ServiceError::Oversized);
            }
            let len = available.len();
            buf.extend_from_slice(available);
            reader.consume(len);
        }
        if !saw_nl {
            return Err(ServiceError::BadAnswer);
        }
        if buf.last() == Some(&b'\r') {
            buf.pop();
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
    expected_peer_uid: u32,
    timeout: Duration,
) -> Result<Vec<AccountRow>, ServiceError> {
    let raw = exchange(
        socket_path,
        expected_peer_uid,
        timeout,
        &RequestWire::Accounts {},
    )
    .await?;
    validate_accounts_json(&raw)
}

pub async fn connect_mailbox(
    socket_path: &std::path::Path,
    expected_peer_uid: u32,
    timeout: Duration,
    id: MailboxId,
    code: &str,
    verifier: &str,
    redirect: &str,
) -> Result<ConnectOutcome, ServiceError> {
    let raw = exchange(
        socket_path,
        expected_peer_uid,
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
    expected_peer_uid: u32,
    timeout: Duration,
    id: MailboxId,
) -> Result<DisconnectReply, ServiceError> {
    let raw = exchange(
        socket_path,
        expected_peer_uid,
        timeout,
        &RequestWire::Disconnect { id },
    )
    .await?;
    validate_disconnect_json(&raw)
}
