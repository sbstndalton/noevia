//! H68 Slice A: Revocable trusted-device stay-signed-in (up to 90 days absolute, 30 days idle),
//! strictly OFF by default behind `NOEVIA_TRUSTED_DEVICE=0`.
//!
//! Security invariants:
//! - Strict flag parser: unset / `""` / `"0"` => OFF (`404` on every route, unchanged login/logout);
//!   `"1"` => ON; anything else => fail-closed error (never echoes the raw value).
//! - Separate `trusted_devices` table storing only SHA-256 hex digests of 32-byte CSPRNG tokens.
//! - Host-locked cookie `__Host-noevia_device=<canonical-b64url-32B>` with
//!   `Path=/; HttpOnly; SameSite=Lax; Max-Age=7776000; Secure` and NO `Domain=` attribute.
//! - Hard absolute cap (`created_at + 90d`) is immutable across rotations; idle cutoff is `30d`.
//! - Single-use rotation with `prev_token_hash` replay detection: replaying a rotated token
//!   immediately revokes the device (`replay_detected`), deletes linked sessions, clears cookie,
//!   and returns `401`.
//! - Silently renewed sessions carry `trusted_device_id = Some(row.id)` and `reauth_at = NULL`, so
//!   they NEVER satisfy fresh step-up (`<= 5 min`) required for approval, single revoke, or
//!   revoke-all.

use crate::users::{self, audit};
use crate::util;
use crate::{read_object, Account, Fault, Handled, Outcome, Reply, Request};
use js_json::JValue;
use server_auth::request::CookieState;
use server_auth::{Credential, CurrentOrigin, Identity};
use server_store::rusqlite::types::Value;
use server_store::{NewTrustedDevice, Reader, RustTrustedDevices, StoreError, WriteTx};
use zeroize::Zeroizing;

pub const ENV: &str = "NOEVIA_TRUSTED_DEVICE";
pub const DEVICE_COOKIE: &str = "__Host-noevia_device";

pub const TRUST_MAX_AGE_SECS: i64 = 90 * 86_400;
pub const TRUST_MAX_MS: i64 = TRUST_MAX_AGE_SECS * 1000;
pub const TRUST_IDLE_MS: i64 = 30 * 86_400_000;
pub const STEP_UP_MAX_AGE_MS: i64 = 5 * 60 * 1000;
pub const MAX_TRUSTED_DEVICES_PER_USER: i64 = 20;
pub const MAX_LABEL_CHARS: usize = 80;
pub const MAX_UA_CHARS: usize = 256;

pub const LIST_PATH: &str = "/api/auth/trusted-devices";
pub const APPROVE_PATH: &str = "/api/auth/trusted-devices/approve";
pub const REVOKE_ALL_PATH: &str = "/api/auth/trusted-devices/revoke-all";
pub const DEVICES_PREFIX: &str = "/api/auth/trusted-devices/";
pub const DEVICE_TRUST_ROOT: &str = "/api/auth/device-trust";
pub const DEVICE_TRUST_PREFIX: &str = "/api/auth/device-trust/";
pub const REFRESH_PATH: &str = "/api/auth/device-trust/refresh";

const TOKEN_RAW_BYTES: usize = 32;
const TOKEN_B64_LEN: usize = 43;
const REFRESH_LIMIT_PER_IP: u64 = 60;
const REFRESH_WINDOW_MS: i64 = 15 * 60 * 1000;

/// Strict parser for `NOEVIA_TRUSTED_DEVICE`: unset, `""`, or `"0"` is off; `"1"` is on;
/// any other value fails closed without echoing the raw value.
pub fn parse_switch(raw: Option<&str>) -> Result<bool, String> {
    match raw {
        None | Some("") | Some("0") => Ok(false),
        Some("1") => Ok(true),
        Some(_) => Err("NOEVIA_TRUSTED_DEVICE must be unset, empty, 0, or 1".into()),
    }
}

/// True for any `/api/auth/trusted-devices*` or `/api/auth/device-trust*` route owned by Slice A.
pub fn owns(path: &str) -> bool {
    path == LIST_PATH
        || path.starts_with(DEVICES_PREFIX)
        || path == DEVICE_TRUST_ROOT
        || path.starts_with(DEVICE_TRUST_PREFIX)
}

/// True only for canonical unpadded base64url encoding of exactly 32 bytes.
pub fn is_canonical_device_token(token: &str) -> bool {
    if token.len() != TOKEN_B64_LEN {
        return false;
    }
    let bytes = token.as_bytes();
    if !bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'_')
    {
        return false;
    }
    // 32 bytes = 256 bits; 43 base64url chars = 258 bits, so the final 2 bits must be zero.
    let Some(last) = bytes.last() else {
        return false;
    };
    if !b"AEIMQUYcgkosw048".contains(last) {
        return false;
    }
    let decoded = util::node_base64url_decode(token);
    decoded.len() == TOKEN_RAW_BYTES && passkey::b64::from_buffer(&decoded) == token
}

/// Host-locked `Set-Cookie` for `__Host-noevia_device` (NO `Domain` attribute).
pub fn device_cookie(raw_token: &str) -> String {
    format!(
        "{DEVICE_COOKIE}={raw_token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={TRUST_MAX_AGE_SECS}; Secure"
    )
}

/// Clearing `Set-Cookie` for `__Host-noevia_device` (NO `Domain` attribute).
pub fn clear_device_cookie() -> String {
    format!("{DEVICE_COOKIE}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0; Secure")
}

fn no_store(mut reply: Reply) -> Reply {
    if !reply
        .headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("cache-control"))
    {
        reply.headers.push(("Cache-Control".into(), "no-store".into()));
    }
    reply
}

fn method_not_allowed(allow: &str) -> Reply {
    let mut r = no_store(Reply::error(405, "method not allowed"));
    r.headers.push(("Allow".into(), allow.into()));
    r
}

fn step_up_required() -> Reply {
    no_store(Reply::json(
        403,
        &JValue::obj([
            ("error", JValue::from("Recent sign-in required.")),
            ("code", JValue::from("step_up_required")),
        ]),
    ))
}

fn browser_session_required() -> Reply {
    no_store(Reply::json(
        403,
        &JValue::obj([
            (
                "error",
                JValue::from("This needs a signed-in browser session."),
            ),
            ("code", JValue::from("browser_session_required")),
        ]),
    ))
}

fn strip_controls_and_bound(input: &str, max_chars: usize) -> String {
    let mut cleaned = String::with_capacity(input.len().min(max_chars.saturating_mul(4)));
    let mut in_space = false;
    for c in input.chars() {
        if c.is_control() || crate::unicode::is_other_or_separator(c) {
            if !in_space && !cleaned.is_empty() {
                cleaned.push(' ');
                in_space = true;
            }
            continue;
        }
        if server_auth::js::is_space(c) {
            if !in_space && !cleaned.is_empty() {
                cleaned.push(' ');
                in_space = true;
            }
            continue;
        }
        cleaned.push(c);
        in_space = false;
    }
    let trimmed = util::js_trim(&cleaned);
    let mut out = String::new();
    for ch in trimmed.chars().take(max_chars) {
        out.push(ch);
    }
    let sliced = util::slice16(&out, max_chars);
    util::js_trim(&sliced).to_string()
}

/// Sanitizes an optional user-provided label (<= 80 chars, control chars stripped).
pub fn sanitize_label(raw: Option<&str>, user_agent: &str) -> String {
    if let Some(s) = raw {
        let cleaned = strip_controls_and_bound(s, MAX_LABEL_CHARS);
        if !cleaned.is_empty() {
            return cleaned;
        }
    }
    let ua = strip_controls_and_bound(user_agent, MAX_LABEL_CHARS);
    if !ua.is_empty() {
        return ua;
    }
    "Trusted device".into()
}

fn sanitize_ua(user_agent: &str) -> Option<String> {
    let s = strip_controls_and_bound(user_agent, MAX_UA_CHARS);
    (!s.is_empty()).then_some(s)
}

fn new_device_token() -> Zeroizing<String> {
    Zeroizing::new(util::random_token(TOKEN_RAW_BYTES))
}

fn token_digest(token: &str) -> String {
    util::digest(token)
}

pub fn table_exists(r: &Reader<'_>) -> Result<bool, StoreError> {
    Ok(r.row(
        "SELECT 1 FROM sqlite_master WHERE type='table' AND name='trusted_devices'",
        [],
        |row| row.get::<_, i64>(0),
    )?
    .is_some())
}

/// True only when `authn` is a live browser `Credential::Session` whose `reauth_at` is an integer
/// within `[now - STEP_UP_MAX_AGE_MS, now]`. Silently renewed sessions have `reauth_at = NULL`.
pub fn has_fresh_step_up(
    r: &Reader<'_>,
    authn: &Identity,
    now: i64,
) -> Result<bool, StoreError> {
    let Credential::Session { id_hash, .. } = &authn.credential else {
        return Ok(false);
    };
    let reauth = r.row(
        "SELECT reauth_at FROM sessions WHERE id_hash=?1 AND user_id=?2",
        (id_hash.as_str(), authn.user.id.as_str()),
        |row| row.get::<_, Value>(0),
    )?;
    Ok(matches!(
        reauth,
        Some(Value::Integer(t)) if t <= now && now.saturating_sub(t) <= STEP_UP_MAX_AGE_MS
    ))
}

/// Reads the opt-in `trustDevice` field on interactive sign-in bodies (default `false`).
pub fn parse_trust_device_opt_in(body: &JValue) -> Result<bool, Fault> {
    match body.get("trustDevice") {
        JValue::Undefined | JValue::Null | JValue::Bool(false) => Ok(false),
        JValue::Bool(true) => Ok(true),
        _ => Err(Fault::Status(400, "trustDevice must be a boolean".into())),
    }
}

/// Outcome of creating a trusted-device row inside an existing write transaction.
pub enum ApproveOutcome {
    Approved {
        id: String,
        label: String,
        created_at: i64,
        expires_at: i64,
        cookie: String,
    },
    CapReached,
    Insecure,
    UserUnavailable,
}

fn active_count(r: &Reader<'_>, user_id: &str, now: i64) -> Result<i64, StoreError> {
    Ok(r.row(
        "SELECT count(*) FROM trusted_devices WHERE user_id=?1 AND revoked_at IS NULL AND expires_at>?2 AND last_used_at+?3>?2",
        (user_id, now, TRUST_IDLE_MS),
        |row| row.get::<_, i64>(0),
    )?
    .unwrap_or(0))
}

/// Inserts a new `trusted_devices` row (enforcing HTTPS, active user, and per-user cap 20).
/// Shared by `POST /api/auth/trusted-devices/approve` and interactive sign-in `trustDevice: true`.
pub(crate) fn approve_in_tx(
    acct: &Account,
    tx: &WriteTx<'_>,
    req: &Request,
    user_id: &str,
    expected_epoch: i64,
    label_override: Option<&str>,
    now: i64,
) -> Result<ApproveOutcome, StoreError> {
    if !acct.auth.is_https(&tx.reader(), &req.creds)? {
        return Ok(ApproveOutcome::Insecure);
    }
    let user_row = tx.reader().row(
        "SELECT disabled_at, credential_epoch FROM users WHERE id=?1",
        [user_id],
        |row| Ok((row.get::<_, Value>(0)?, row.get::<_, Value>(1)?)),
    )?;
    let Some((disabled, epoch)) = user_row else {
        return Ok(ApproveOutcome::UserUnavailable);
    };
    if server_auth::js::truthy(&disabled) || !matches!(epoch, Value::Integer(e) if e == expected_epoch)
    {
        return Ok(ApproveOutcome::UserUnavailable);
    }
    if active_count(&tx.reader(), user_id, now)? >= MAX_TRUSTED_DEVICES_PER_USER {
        return Ok(ApproveOutcome::CapReached);
    }
    let id = util::uuid();
    let raw = new_device_token();
    let hash = token_digest(raw.as_str());
    let label = sanitize_label(label_override, &req.user_agent);
    let expires_at = now.saturating_add(TRUST_MAX_MS);
    let ua = sanitize_ua(&req.user_agent);
    let ip = (!req.client_ip.is_empty()).then_some(req.client_ip.as_str());
    tx.insert_trusted_device(
        RustTrustedDevices::owned(),
        NewTrustedDevice {
            id: &id,
            user_id,
            token_hash: &hash,
            credential_epoch: expected_epoch,
            label: &label,
            created_at: now,
            expires_at,
            last_ip: ip,
            user_agent: ua.as_deref(),
        },
    )?;
    audit(
        tx,
        "device_trust_approved",
        Some(user_id),
        Some(user_id),
        &JValue::obj([
            ("deviceId", JValue::from(id.as_str())),
            ("expiresAt", JValue::from(expires_at)),
            ("ip", JValue::from(req.client_ip.as_str())),
        ]),
        now,
    )?;
    let cookie = device_cookie(raw.as_str());
    Ok(ApproveOutcome::Approved {
        id,
        label,
        created_at: now,
        expires_at,
        cookie,
    })
}

/// Revokes all active trusted devices for `user_id` if the `trusted_devices` table exists.
/// Used by recovery completion and admin disable so previously issued devices die immediately.
pub(crate) fn revoke_all_if_table_exists(
    tx: &WriteTx<'_>,
    user_id: &str,
    now: i64,
    reason: &str,
) -> Result<usize, StoreError> {
    if !table_exists(&tx.reader())? {
        return Ok(0);
    }
    tx.revoke_all_trusted_devices_for_user(RustTrustedDevices::owned(), user_id, now, reason)
}

/// Revokes the current browser's trusted-device row on explicit logout (only when flag is ON).
/// Returns a clearing `Set-Cookie` when a `__Host-noevia_device` cookie was present.
pub(crate) fn revoke_current_on_logout(
    acct: &Account,
    tx: &WriteTx<'_>,
    req: &Request,
    user_id: &str,
    now: i64,
) -> Result<Option<String>, StoreError> {
    if !acct.trusted_device {
        return Ok(None);
    }
    match req.creds.cookie_state(DEVICE_COOKIE) {
        CookieState::Absent => Ok(None),
        CookieState::Duplicate => Ok(Some(clear_device_cookie())),
        CookieState::Value(raw) => {
            let raw = Zeroizing::new(raw);
            if is_canonical_device_token(raw.as_str()) && table_exists(&tx.reader())? {
                let hash = token_digest(raw.as_str());
                let n = tx.revoke_trusted_device_by_token_hash(
                    RustTrustedDevices::owned(),
                    user_id,
                    &hash,
                    now,
                    "user_revoke",
                )?;
                if n > 0 {
                    audit(
                        tx,
                        "device_trust_revoked",
                        Some(user_id),
                        Some(user_id),
                        &JValue::obj([("reason", JValue::from("logout"))]),
                        now,
                    )?;
                }
            }
            Ok(Some(clear_device_cookie()))
        }
    }
}

/// Handles unauthenticated `/api/auth/device-trust/*` requests (before the session gate).
pub(crate) fn open(acct: &Account, req: &Request, now: i64) -> Result<Option<Outcome>, Fault> {
    let p = req.path.as_str();
    if p != DEVICE_TRUST_ROOT && !p.starts_with(DEVICE_TRUST_PREFIX) {
        return Ok(None);
    }
    if !acct.trusted_device || p != REFRESH_PATH {
        return Ok(Some(no_store(Reply::error(404, "not found")).into()));
    }
    if req.method != "POST" {
        return Ok(Some(method_not_allowed("POST").into()));
    }
    Ok(Some(refresh(acct, req, now)?))
}

fn clear_unauthorized() -> Reply {
    no_store(Reply::error(401, "unauthorized").with_cookies(vec![clear_device_cookie()]))
}

struct DeviceRow {
    id: String,
    user_id: String,
    token_hash: String,
    prev_token_hash: Option<String>,
    credential_epoch: i64,
    last_used_at: i64,
    expires_at: i64,
    revoked_at: Option<i64>,
}

fn exact_origin_matches(origin: &CurrentOrigin, supplied: Option<&str>) -> bool {
    match (origin, supplied) {
        (CurrentOrigin::Exact(expected), Some(actual)) => {
            !expected.is_empty() && actual == expected.as_str()
        }
        _ => false,
    }
}

fn refresh(acct: &Account, req: &Request, now: i64) -> Handled {
    // Strict Origin == PUBLIC_ORIGIN AND Sec-Fetch-Site == same-origin.
    let (origin, is_https) = acct
        .writer
        .read(|r| Ok((acct.auth.current_origin(r)?, acct.auth.is_https(r, &req.creds)?)))?;
    let origin_ok = exact_origin_matches(&origin, req.creds.origin.as_deref());
    let fetch_site_ok = req.creds.sec_fetch_site.as_deref() == Some("same-origin");
    if !origin_ok || !fetch_site_ok {
        return Ok(no_store(Reply::error(403, "origin not allowed")).into());
    }
    if !is_https {
        return Ok(no_store(Reply::error(400, "HTTPS required for device trust")).into());
    }
    // Reject duplicate or malformed __Host-noevia_device cookie.
    let presented = match req.creds.cookie_state(DEVICE_COOKIE) {
        CookieState::Value(v) => Zeroizing::new(v),
        CookieState::Absent | CookieState::Duplicate => {
            return Ok(clear_unauthorized().into());
        }
    };
    if !is_canonical_device_token(presented.as_str()) {
        return Ok(clear_unauthorized().into());
    }
    let limited = acct.rate.lock().map_err(|_| Fault::Internal)?.limited(
        &format!("device-trust-refresh:{}", req.client_ip),
        REFRESH_LIMIT_PER_IP,
        REFRESH_WINDOW_MS,
        now,
    );
    if limited {
        return Ok(no_store(Reply::error(429, "try again later")).into());
    }

    let presented_hash = token_digest(presented.as_str());
    let outcome = acct.writer.write(|tx| {
        let rows = tx.reader().rows(
            "SELECT id, user_id, token_hash, prev_token_hash, credential_epoch, last_used_at, expires_at, revoked_at FROM trusted_devices WHERE token_hash=?1 OR prev_token_hash=?1",
            [presented_hash.as_str()],
            |row| {
                Ok(DeviceRow {
                    id: row.get(0)?,
                    user_id: row.get(1)?,
                    token_hash: row.get(2)?,
                    prev_token_hash: row.get(3)?,
                    credential_epoch: row.get(4)?,
                    last_used_at: row.get(5)?,
                    expires_at: row.get(6)?,
                    revoked_at: row.get(7)?,
                })
            },
        )?;
        // Prefer exact current-token match if multiple rows were ever returned.
        let found = rows
            .iter()
            .find(|r| r.token_hash == presented_hash)
            .or_else(|| rows.first());
        let Some(row) = found else {
            return Ok(None);
        };
        if row.revoked_at.is_some() {
            return Ok(None);
        }
        // Replay detection: presenting a previously rotated token immediately revokes the device
        // and deletes all sessions linked to it.
        if row.prev_token_hash.as_deref() == Some(presented_hash.as_str()) {
            tx.revoke_trusted_device_by_id(
                RustTrustedDevices::owned(),
                &row.id,
                now,
                "replay_detected",
            )?;
            tx.execute(
                "DELETE FROM sessions WHERE trusted_device_id=?1",
                [row.id.as_str()],
            )?;
            audit(
                tx,
                "device_trust_replay_detected",
                Some(&row.user_id),
                Some(&row.user_id),
                &JValue::obj([("deviceId", JValue::from(row.id.as_str()))]),
                now,
            )?;
            return Ok(None);
        }
        // Hard 90-day absolute cap (never extended).
        if row.expires_at <= now {
            tx.revoke_trusted_device_by_id(
                RustTrustedDevices::owned(),
                &row.id,
                now,
                "expired",
            )?;
            tx.execute(
                "DELETE FROM sessions WHERE trusted_device_id=?1",
                [row.id.as_str()],
            )?;
            return Ok(None);
        }
        // 30-day idle cutoff.
        if row.last_used_at.saturating_add(TRUST_IDLE_MS) <= now {
            tx.revoke_trusted_device_by_id(
                RustTrustedDevices::owned(),
                &row.id,
                now,
                "idle_expired",
            )?;
            tx.execute(
                "DELETE FROM sessions WHERE trusted_device_id=?1",
                [row.id.as_str()],
            )?;
            return Ok(None);
        }
        // Check account is still enabled and credential_epoch still matches.
        let user_state = tx.reader().row(
            "SELECT disabled_at, credential_epoch FROM users WHERE id=?1",
            [row.user_id.as_str()],
            |r| Ok((r.get::<_, Value>(0)?, r.get::<_, Value>(1)?)),
        )?;
        let Some((disabled, epoch_val)) = user_state else {
            tx.revoke_trusted_device_by_id(
                RustTrustedDevices::owned(),
                &row.id,
                now,
                "disabled",
            )?;
            tx.execute(
                "DELETE FROM sessions WHERE trusted_device_id=?1",
                [row.id.as_str()],
            )?;
            return Ok(None);
        };
        if server_auth::js::truthy(&disabled) {
            tx.revoke_trusted_device_by_id(
                RustTrustedDevices::owned(),
                &row.id,
                now,
                "disabled",
            )?;
            tx.execute(
                "DELETE FROM sessions WHERE trusted_device_id=?1",
                [row.id.as_str()],
            )?;
            return Ok(None);
        }
        let epoch_matches = matches!(epoch_val, Value::Integer(e) if e == row.credential_epoch);
        if !epoch_matches {
            tx.revoke_trusted_device_by_id(
                RustTrustedDevices::owned(),
                &row.id,
                now,
                "epoch_bump",
            )?;
            tx.execute(
                "DELETE FROM sessions WHERE trusted_device_id=?1",
                [row.id.as_str()],
            )?;
            return Ok(None);
        }
        // Rotate token (expires_at is NEVER modified!).
        let new_raw = new_device_token();
        let new_hash = token_digest(new_raw.as_str());
        let ua = sanitize_ua(&req.user_agent);
        let ip = (!req.client_ip.is_empty()).then_some(req.client_ip.as_str());
        let rotated = tx.rotate_trusted_device_token(
            RustTrustedDevices::owned(),
            &row.id,
            &presented_hash,
            &new_hash,
            now,
            ip,
            ua.as_deref(),
        )?;
        if rotated != 1 {
            return Ok(None);
        }
        // Mint a normal bounded session (30d max / 7d idle) with trusted_device_id set and
        // reauth_at = NULL (silently renewed sessions NEVER satisfy fresh step-up).
        let Some(user) = users::public_user_by_id(&tx.reader(), &row.user_id)? else {
            return Ok(None);
        };
        let mut issued =
            users::issue_trusted_refresh_session(acct, tx, req, &row.user_id, &row.id, now)
                .map_err(|_| StoreError::Sqlite("trusted session".into()))?;
        issued.cookies.push(device_cookie(new_raw.as_str()));
        audit(
            tx,
            "device_trust_refreshed",
            Some(&row.user_id),
            Some(&row.user_id),
            &JValue::obj([("deviceId", JValue::from(row.id.as_str()))]),
            now,
        )?;
        Ok(Some((user, issued)))
    })?;
    match outcome {
        Some((user, issued)) => Ok(no_store(
            Reply::json(
                200,
                &JValue::obj([("user", user), ("csrfToken", JValue::from(issued.csrf))]),
            )
            .with_cookies(issued.cookies),
        )
        .into()),
        None => Ok(clear_unauthorized().into()),
    }
}

/// Handles authenticated `/api/auth/trusted-devices*` routes (after session + CSRF + Origin checks).
pub(crate) fn handle(
    acct: &Account,
    req: &Request,
    authn: &Identity,
    now: i64,
) -> Result<Option<Outcome>, Fault> {
    let (p, m) = (req.path.as_str(), req.method.as_str());
    if p != LIST_PATH && !p.starts_with(DEVICES_PREFIX) {
        return Ok(None);
    }
    if !acct.trusted_device {
        return Ok(Some(no_store(Reply::error(404, "not found")).into()));
    }
    if p == LIST_PATH {
        if m != "GET" {
            return Ok(Some(method_not_allowed("GET").into()));
        }
        if !matches!(authn.credential, Credential::Session { .. }) {
            return Ok(Some(browser_session_required().into()));
        }
        return Ok(Some(list_devices(acct, req, authn, now)?));
    }
    if p == APPROVE_PATH {
        if m != "POST" {
            return Ok(Some(method_not_allowed("POST").into()));
        }
        if !matches!(authn.credential, Credential::Session { .. }) {
            return Ok(Some(browser_session_required().into()));
        }
        return Ok(Some(approve_device(acct, req, authn, now)?));
    }
    if p == REVOKE_ALL_PATH {
        if m != "POST" {
            return Ok(Some(method_not_allowed("POST").into()));
        }
        if !matches!(authn.credential, Credential::Session { .. }) {
            return Ok(Some(browser_session_required().into()));
        }
        return Ok(Some(revoke_all_devices(acct, req, authn, now)?));
    }
    let Some(raw_id) = p
        .strip_prefix(DEVICES_PREFIX)
        .filter(|rest| !rest.is_empty() && !rest.contains('/'))
    else {
        return Ok(Some(no_store(Reply::error(404, "not found")).into()));
    };
    if m != "DELETE" {
        return Ok(Some(method_not_allowed("DELETE").into()));
    }
    if !matches!(authn.credential, Credential::Session { .. }) {
        return Ok(Some(browser_session_required().into()));
    }
    let Some(id) = crate::decode_segment(raw_id) else {
        return Ok(Some(no_store(Reply::error(400, "invalid device id")).into()));
    };
    Ok(Some(revoke_device(acct, req, authn, &id, now)?))
}

fn current_device_hash(req: &Request) -> Option<String> {
    match req.creds.cookie_state(DEVICE_COOKIE) {
        CookieState::Value(raw) => {
            let raw = Zeroizing::new(raw);
            is_canonical_device_token(raw.as_str()).then(|| token_digest(raw.as_str()))
        }
        CookieState::Absent | CookieState::Duplicate => None,
    }
}

fn list_devices(acct: &Account, req: &Request, authn: &Identity, now: i64) -> Handled {
    let uid = authn.user.id.as_str();
    let current_hash = current_device_hash(req);
    let rows = acct.writer.read(|r| {
        r.rows(
            "SELECT id, label, created_at, last_used_at, expires_at, token_hash FROM trusted_devices WHERE user_id=?1 AND revoked_at IS NULL AND expires_at>?2 AND last_used_at+?3>?2 ORDER BY last_used_at DESC, created_at DESC",
            (uid, now, TRUST_IDLE_MS),
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, String>(5)?,
                ))
            },
        )
    })?;
    let devices: Vec<JValue> = rows
        .into_iter()
        .map(|(id, label, created_at, last_used_at, expires_at, th)| {
            let is_current = current_hash
                .as_deref()
                .is_some_and(|ch| server_auth::js::ct_eq(ch, &th));
            // NEVER return token_hash or prev_token_hash.
            JValue::obj([
                ("id", JValue::from(id)),
                ("label", JValue::from(label)),
                ("createdAt", JValue::from(created_at)),
                ("lastUsedAt", JValue::from(last_used_at)),
                ("expiresAt", JValue::from(expires_at)),
                ("current", JValue::from(is_current)),
            ])
        })
        .collect();
    Ok(no_store(Reply::json(
        200,
        &JValue::obj([("devices", JValue::Arr(devices))]),
    ))
    .into())
}

fn approve_device(acct: &Account, req: &Request, authn: &Identity, now: i64) -> Handled {
    let body = read_object(req)?;
    let label_override = match body.get("label") {
        JValue::Undefined | JValue::Null => None,
        JValue::Str(s) => Some(s.as_str()),
        _ => {
            return Ok(no_store(Reply::error(400, "label must be a string")).into());
        }
    };
    let uid = authn.user.id.as_str();
    let epoch = match authn.credential {
        Credential::Session {
            credential_epoch: Some(e),
            ..
        } => e,
        _ => return Ok(step_up_required().into()),
    };
    let result = acct.writer.write(|tx| {
        if !has_fresh_step_up(&tx.reader(), authn, now)? {
            return Ok(Err("step_up"));
        }
        Ok(Ok(approve_in_tx(
            acct,
            tx,
            req,
            uid,
            epoch,
            label_override,
            now,
        )?))
    })?;
    match result {
        Err(_) => Ok(step_up_required().into()),
        Ok(ApproveOutcome::Approved {
            id,
            label,
            created_at,
            expires_at,
            cookie,
        }) => Ok(no_store(
            Reply::json(
                201,
                &JValue::obj([
                    ("id", JValue::from(id)),
                    ("label", JValue::from(label)),
                    ("createdAt", JValue::from(created_at)),
                    ("expiresAt", JValue::from(expires_at)),
                ]),
            )
            .with_cookies(vec![cookie]),
        )
        .into()),
        Ok(ApproveOutcome::CapReached) => Ok(no_store(Reply::error(
            409,
            "Maximum of 20 active trusted devices reached.",
        ))
        .into()),
        Ok(ApproveOutcome::Insecure) => {
            Ok(no_store(Reply::error(400, "HTTPS required for device trust")).into())
        }
        Ok(ApproveOutcome::UserUnavailable) => {
            Ok(no_store(Reply::error(401, "unauthorized")).into())
        }
    }
}

fn revoke_device(acct: &Account, req: &Request, authn: &Identity, id: &str, now: i64) -> Handled {
    let uid = authn.user.id.as_str();
    let current_hash = current_device_hash(req);
    let result = acct.writer.write(|tx| {
        if !has_fresh_step_up(&tx.reader(), authn, now)? {
            return Ok(Err(()));
        }
        let target_hash = tx.reader().row(
            "SELECT token_hash FROM trusted_devices WHERE id=?1 AND user_id=?2 AND revoked_at IS NULL",
            (id, uid),
            |r| r.get::<_, String>(0),
        )?;
        let Some(target_hash) = target_hash else {
            return Ok(Ok(None));
        };
        let n = tx.revoke_trusted_device_by_id_and_user(
            RustTrustedDevices::owned(),
            id,
            uid,
            now,
            "user_revoke",
        )?;
        if n == 0 {
            return Ok(Ok(None));
        }
        tx.execute(
            "DELETE FROM sessions WHERE user_id=?1 AND trusted_device_id=?2",
            (uid, id),
        )?;
        audit(
            tx,
            "device_trust_revoked",
            Some(uid),
            Some(uid),
            &JValue::obj([("deviceId", JValue::from(id))]),
            now,
        )?;
        let clear_current = current_hash
            .as_deref()
            .is_some_and(|ch| server_auth::js::ct_eq(ch, &target_hash));
        Ok(Ok(Some(clear_current)))
    })?;
    match result {
        Err(()) => Ok(step_up_required().into()),
        Ok(None) => Ok(no_store(Reply::error(404, "trusted device not found")).into()),
        Ok(Some(clear_current)) => {
            let mut reply = no_store(Reply::json(200, &JValue::obj([("ok", JValue::from(true))])));
            if clear_current {
                reply.cookies.push(clear_device_cookie());
            }
            Ok(reply.into())
        }
    }
}

fn revoke_all_devices(acct: &Account, req: &Request, authn: &Identity, now: i64) -> Handled {
    let uid = authn.user.id.as_str();
    let result = acct.writer.write(|tx| {
        if !has_fresh_step_up(&tx.reader(), authn, now)? {
            return Ok(None);
        }
        let revoked = tx.revoke_all_trusted_devices_for_user(
            RustTrustedDevices::owned(),
            uid,
            now,
            "revoke_all",
        )?;
        let sessions_deleted = tx.execute("DELETE FROM sessions WHERE user_id=?1", [uid])?;
        tx.execute(
            "UPDATE users SET credential_epoch=credential_epoch+1, updated_at=?1 WHERE id=?2",
            (now, uid),
        )?;
        audit(
            tx,
            "device_trust_revoke_all",
            Some(uid),
            Some(uid),
            &JValue::obj([
                ("revoked", JValue::from(revoked as i64)),
                ("sessionsDeleted", JValue::from(sessions_deleted as i64)),
            ]),
            now,
        )?;
        let secure = acct.auth.is_https(&tx.reader(), &req.creds)?;
        Ok(Some((revoked, secure)))
    })?;
    let Some((revoked, secure)) = result else {
        return Ok(step_up_required().into());
    };
    let mut cookies = util::cleared_cookies(secure);
    cookies.push(clear_device_cookie());
    Ok(no_store(
        Reply::json(
            200,
            &JValue::obj([
                ("ok", JValue::from(true)),
                ("revoked", JValue::from(revoked as i64)),
            ]),
        )
        .with_cookies(cookies),
    )
    .into())
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod tests {
    use super::*;
    use server_auth::{AuthConfig, Authenticator, Creds};
    use server_store::rusqlite::Connection;
    use server_store::{RustAuth, Writer};
    use std::sync::Arc;

    const SCHEMA: &str = include_str!("../../server-store/tests/fixtures/node-schema.sql");
    const ORIGIN: &str = "https://noevia.example.test";
    const T0: i64 = 1_800_000_000_000;
    const UID_A: &str = "11111111-1111-4111-8111-111111111111";
    const UID_B: &str = "22222222-2222-4222-8222-222222222222";
    const DAY_MS: i64 = 86_400_000;

    fn make_world(enabled: bool) -> (tempfile::TempDir, Connection, Account) {
        let dir = tempfile::tempdir().unwrap();
        let db = Connection::open(server_store::db_path(dir.path())).unwrap();
        db.execute_batch(SCHEMA).unwrap();
        if enabled {
            server_store::ensure_trusted_device_schema(dir.path()).unwrap();
        }
        for (id, name) in [(UID_A, "alice"), (UID_B, "bob")] {
            db.execute(
                "INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,created_at,updated_at,credential_epoch) VALUES(?1,?2,?2,?2,'member','unused',?3,?4,?4,0)",
                (id, name, format!("wa-{name}"), T0),
            )
            .unwrap();
        }
        let writer = Arc::new(Writer::open(dir.path(), RustAuth::owned()).unwrap());
        let auth = Arc::new(Authenticator::new(AuthConfig {
            public_origin: ORIGIN.into(),
            additional_origins: vec![],
            legacy_token: String::new(),
            legacy_compat: false,
            trust_proxy: false,
            native_client_auth_env: Some(false),
            origin_from_settings: true,
            old_cookie_names: false,
        }));
        let settings = crate::Settings {
            public_origin: ORIGIN.into(),
            webauthn_rp_id: String::new(),
            trust_proxy: false,
            data_dir: dir.path().to_path_buf(),
            dav_available: false,
            dav: crate::DavEnv::default(),
        };
        let acct = Account::new(writer, auth, settings, RustAuth::owned(), T0)
            .with_trusted_device(enabled);
        (dir, db, acct)
    }

    fn insert_session(db: &Connection, uid: &str, raw: &str, csrf: &str, reauth_at: Option<i64>, td_id: Option<&str>, now: i64) {
        let has_col: bool = db
            .query_row(
                "SELECT 1 FROM pragma_table_info('sessions') WHERE name='reauth_at'",
                [],
                |_| Ok(true),
            )
            .unwrap_or(false);
        if has_col {
            db.execute(
                "INSERT INTO sessions(id_hash,user_id,csrf_hash,created_at,last_seen_at,expires_at,user_agent,ip,trusted_device_id,reauth_at) VALUES(?1,?2,?3,?4,?4,?5,'ua','127.0.0.1',?6,?7)",
                (util::digest(raw), uid, util::digest(csrf), now, now + util::ABSOLUTE_MS, td_id, reauth_at),
            )
            .unwrap();
        } else {
            db.execute(
                "INSERT INTO sessions(id_hash,user_id,csrf_hash,created_at,last_seen_at,expires_at,user_agent,ip) VALUES(?1,?2,?3,?4,?4,?5,'ua','127.0.0.1')",
                (util::digest(raw), uid, util::digest(csrf), now, now + util::ABSOLUTE_MS),
            )
            .unwrap();
        }
    }

    fn req(method: &str, path: &str, cookie: &str, csrf: Option<&str>, sec_fetch_site: Option<&str>, body: &str) -> Request {
        let mut headers: Vec<(&str, &[u8])> = vec![
            ("origin", ORIGIN.as_bytes()),
            ("content-type", b"application/json"),
            ("user-agent", b"TestBrowser/1.0"),
        ];
        if !cookie.is_empty() {
            headers.push(("cookie", cookie.as_bytes()));
        }
        if let Some(c) = csrf {
            headers.push(("x-csrf-token", c.as_bytes()));
        }
        if let Some(s) = sec_fetch_site {
            headers.push(("sec-fetch-site", s.as_bytes()));
        }
        Request {
            method: method.into(),
            path: path.into(),
            creds: Creds::from_headers(method, headers),
            user_agent: "TestBrowser/1.0".into(),
            content_type: "application/json".into(),
            client_ip: "203.0.113.10".into(),
            body: crate::Body {
                bytes: body.as_bytes().to_vec(),
                over: false,
            },
        }
    }

    fn extract_cookie_val(cookies: &[String], name: &str) -> Option<String> {
        let prefix = format!("{name}=");
        cookies.iter().find_map(|c| {
            let rest = c.strip_prefix(&prefix)?;
            Some(rest.split(';').next().unwrap_or("").to_string())
        })
    }

    fn reply_of(o: Outcome) -> Reply {
        match o {
            Outcome::Reply(r) => r,
            Outcome::Pass => panic!("expected Reply, got Pass"),
        }
    }

    #[test]
    fn invariant_1_off_by_default_and_strict_flag_parser() {
        assert_eq!(parse_switch(None), Ok(false));
        assert_eq!(parse_switch(Some("")), Ok(false));
        assert_eq!(parse_switch(Some("0")), Ok(false));
        assert_eq!(parse_switch(Some("1")), Ok(true));
        for bad in ["true", "false", "yes", "on", " 1", "1 ", "2", "TRUE", "secret-val"] {
            let err = parse_switch(Some(bad)).unwrap_err();
            assert_eq!(
                err, "NOEVIA_TRUSTED_DEVICE must be unset, empty, 0, or 1",
                "error must be static constant for {bad:?}"
            );
        }

        let (_dir, db, acct) = make_world(false);
        insert_session(&db, UID_A, "sess-a", "csrf-a", None, None, T0);
        let ck = "__Host-noevia_session=sess-a; __Host-noevia_csrf=csrf-a";
        for (method, path) in [
            ("GET", LIST_PATH),
            ("POST", APPROVE_PATH),
            ("DELETE", "/api/auth/trusted-devices/some-id"),
            ("POST", REVOKE_ALL_PATH),
            ("POST", REFRESH_PATH),
        ] {
            let r = reply_of(acct.handle(&req(method, path, ck, Some("csrf-a"), Some("same-origin"), "{}"), T0));
            assert_eq!(r.status, 404, "{method} {path} must be 404 when OFF");
        }
        // Logout when OFF must NOT emit __Host-noevia_device cookie.
        let lo = reply_of(acct.handle(&req("POST", "/api/auth/logout", ck, Some("csrf-a"), Some("same-origin"), "{}"), T0));
        assert_eq!(lo.status, 200);
        assert!(lo.cookies.iter().all(|c| !c.contains(DEVICE_COOKIE)));
    }

    #[test]
    fn invariant_2_and_7_hard_90d_cap_idle_30d_and_cookie_attributes() {
        let (_dir, db, acct) = make_world(true);
        insert_session(&db, UID_A, "sess-a", "csrf-a", Some(T0), None, T0);
        let ck = "__Host-noevia_session=sess-a; __Host-noevia_csrf=csrf-a";
        let approve = reply_of(acct.handle(
            &req("POST", APPROVE_PATH, ck, Some("csrf-a"), Some("same-origin"), r#"{"label":"My\nMac\u0007Book"}"#),
            T0,
        ));
        assert_eq!(approve.status, 201, "{}", approve.body);
        let dev_cookie_hdr = approve
            .cookies
            .iter()
            .find(|c| c.starts_with(&format!("{DEVICE_COOKIE}=")))
            .expect("device cookie set");
        assert!(dev_cookie_hdr.contains("HttpOnly"), "{dev_cookie_hdr}");
        assert!(dev_cookie_hdr.contains("Secure"), "{dev_cookie_hdr}");
        assert!(dev_cookie_hdr.contains("SameSite=Lax"), "{dev_cookie_hdr}");
        assert!(dev_cookie_hdr.contains("Path=/"), "{dev_cookie_hdr}");
        assert!(dev_cookie_hdr.contains("Max-Age=7776000"), "{dev_cookie_hdr}");
        assert!(!dev_cookie_hdr.contains("Domain="), "{dev_cookie_hdr}");

        let body: serde_json::Value = serde_json::from_str(&approve.body).unwrap();
        let dev_id = body["id"].as_str().unwrap().to_string();
        assert_eq!(body["expiresAt"].as_i64().unwrap(), T0 + 90 * DAY_MS);
        let label = body["label"].as_str().unwrap();
        assert!(label.len() <= MAX_LABEL_CHARS && !label.chars().any(char::is_control));

        // Refresh at day 25: expires_at MUST stay T0 + 90d.
        let tok0 = extract_cookie_val(&approve.cookies, DEVICE_COOKIE).unwrap();
        assert!(is_canonical_device_token(&tok0));
        let ref1 = reply_of(acct.handle(
            &req("POST", REFRESH_PATH, &format!("{DEVICE_COOKIE}={tok0}"), None, Some("same-origin"), "{}"),
            T0 + 25 * DAY_MS,
        ));
        assert_eq!(ref1.status, 200, "{}", ref1.body);
        let tok1 = extract_cookie_val(&ref1.cookies, DEVICE_COOKIE).unwrap();
        assert_ne!(tok0, tok1);
        let db_exp: i64 = db
            .query_row("SELECT expires_at FROM trusted_devices WHERE id=?1", [&dev_id], |r| r.get(0))
            .unwrap();
        assert_eq!(db_exp, T0 + 90 * DAY_MS, "expires_at must NEVER extend");

        // Refresh at day 50 (25d idle): still works, expires_at STILL T0 + 90d.
        let ref2 = reply_of(acct.handle(
            &req("POST", REFRESH_PATH, &format!("{DEVICE_COOKIE}={tok1}"), None, Some("same-origin"), "{}"),
            T0 + 50 * DAY_MS,
        ));
        assert_eq!(ref2.status, 200);
        let tok2 = extract_cookie_val(&ref2.cookies, DEVICE_COOKIE).unwrap();
        let db_exp2: i64 = db
            .query_row("SELECT expires_at FROM trusted_devices WHERE id=?1", [&dev_id], |r| r.get(0))
            .unwrap();
        assert_eq!(db_exp2, T0 + 90 * DAY_MS);

        // Idle expiry check: +30d idle fails closed with 401.
        let idle_fail = reply_of(acct.handle(
            &req("POST", REFRESH_PATH, &format!("{DEVICE_COOKIE}={tok2}"), None, Some("same-origin"), "{}"),
            T0 + 80 * DAY_MS,
        ));
        assert_eq!(idle_fail.status, 401);
        let reason: String = db
            .query_row("SELECT revoked_reason FROM trusted_devices WHERE id=?1", [&dev_id], |r| r.get(0))
            .unwrap();
        assert_eq!(reason, "idle_expired");

        // Absolute 90d expiry check (refresh every 20d until day 90).
        insert_session(&db, UID_A, "sess-a2", "csrf-a2", Some(T0), None, T0);
        let approve2 = reply_of(acct.handle(
            &req("POST", APPROVE_PATH, "__Host-noevia_session=sess-a2; __Host-noevia_csrf=csrf-a2", Some("csrf-a2"), Some("same-origin"), "{}"),
            T0,
        ));
        let mut tok = extract_cookie_val(&approve2.cookies, DEVICE_COOKIE).unwrap();
        for d in [20, 40, 60, 80] {
            let r = reply_of(acct.handle(
                &req("POST", REFRESH_PATH, &format!("{DEVICE_COOKIE}={tok}"), None, Some("same-origin"), "{}"),
                T0 + d * DAY_MS,
            ));
            assert_eq!(r.status, 200, "day {d}");
            tok = extract_cookie_val(&r.cookies, DEVICE_COOKIE).unwrap();
        }
        let abs_fail = reply_of(acct.handle(
            &req("POST", REFRESH_PATH, &format!("{DEVICE_COOKIE}={tok}"), None, Some("same-origin"), "{}"),
            T0 + 90 * DAY_MS,
        ));
        assert_eq!(abs_fail.status, 401, "must expire at hard 90d cap");
        assert!(abs_fail.cookies.iter().any(|c| c.contains("Max-Age=0")));
    }

    #[test]
    fn invariant_3_and_4_replay_revokes_and_silent_session_lacks_step_up() {
        let (_dir, db, acct) = make_world(true);
        insert_session(&db, UID_A, "sess-init", "csrf-init", Some(T0), None, T0);
        let init_ck = "__Host-noevia_session=sess-init; __Host-noevia_csrf=csrf-init";
        let approve = reply_of(acct.handle(
            &req("POST", APPROVE_PATH, init_ck, Some("csrf-init"), Some("same-origin"), r#"{"label":"Laptop"}"#),
            T0,
        ));
        assert_eq!(approve.status, 201);
        let dev_id = serde_json::from_str::<serde_json::Value>(&approve.body).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let tok0 = extract_cookie_val(&approve.cookies, DEVICE_COOKIE).unwrap();

        // First refresh rotates tok0 -> tok1 and mints silent session (reauth_at = NULL).
        let ref1 = reply_of(acct.handle(
            &req("POST", REFRESH_PATH, &format!("{DEVICE_COOKIE}={tok0}"), None, Some("same-origin"), "{}"),
            T0 + 1000,
        ));
        assert_eq!(ref1.status, 200);
        let tok1 = extract_cookie_val(&ref1.cookies, DEVICE_COOKIE).unwrap();
        let sess1 = extract_cookie_val(&ref1.cookies, "__Host-noevia_session").unwrap();
        let csrf1 = extract_cookie_val(&ref1.cookies, "__Host-noevia_csrf").unwrap();

        let reauth_val: Option<i64> = db
            .query_row("SELECT reauth_at FROM sessions WHERE id_hash=?1", [util::digest(&sess1)], |r| r.get(0))
            .unwrap();
        assert!(reauth_val.is_none(), "silently refreshed session MUST have reauth_at = NULL");

        // Invariant 4: silent session MUST be refused with 403 step_up_required on DELETE & revoke-all.
        let silent_ck = format!("__Host-noevia_session={sess1}; __Host-noevia_csrf={csrf1}; {DEVICE_COOKIE}={tok1}");
        let del_denied = reply_of(acct.handle(
            &req("DELETE", &format!("{DEVICES_PREFIX}{dev_id}"), &silent_ck, Some(&csrf1), Some("same-origin"), ""),
            T0 + 2000,
        ));
        assert_eq!(del_denied.status, 403);
        assert!(del_denied.body.contains("step_up_required"));

        let revall_denied = reply_of(acct.handle(
            &req("POST", REVOKE_ALL_PATH, &silent_ck, Some(&csrf1), Some("same-origin"), "{}"),
            T0 + 2000,
        ));
        assert_eq!(revall_denied.status, 403);
        assert!(revall_denied.body.contains("step_up_required"));

        // GET list still works on silent session and never exposes token hashes.
        let list = reply_of(acct.handle(
            &req("GET", LIST_PATH, &silent_ck, None, Some("same-origin"), ""),
            T0 + 2000,
        ));
        assert_eq!(list.status, 200);
        assert!(!list.body.contains("token_hash") && !list.body.contains(&util::digest(&tok1)));
        assert!(list.body.contains("\"current\":true"));

        // Duplicate __Host-noevia_device cookie is refused.
        let dup = reply_of(acct.handle(
            &req("POST", REFRESH_PATH, &format!("{DEVICE_COOKIE}={tok1}; {DEVICE_COOKIE}={tok1}"), None, Some("same-origin"), "{}"),
            T0 + 3000,
        ));
        assert_eq!(dup.status, 401);

        // Invariant 3: replaying rotated tok0 triggers replay_detected + deletes linked sessions!
        let replay = reply_of(acct.handle(
            &req("POST", REFRESH_PATH, &format!("{DEVICE_COOKIE}={tok0}"), None, Some("same-origin"), "{}"),
            T0 + 4000,
        ));
        assert_eq!(replay.status, 401);
        assert!(replay.cookies.iter().any(|c| c.starts_with(&format!("{DEVICE_COOKIE}=;")) && c.contains("Max-Age=0")));

        let reason: String = db
            .query_row("SELECT revoked_reason FROM trusted_devices WHERE id=?1", [&dev_id], |r| r.get(0))
            .unwrap();
        assert_eq!(reason, "replay_detected");

        let linked_sessions: i64 = db
            .query_row("SELECT count(*) FROM sessions WHERE trusted_device_id=?1", [&dev_id], |r| r.get(0))
            .unwrap();
        assert_eq!(linked_sessions, 0, "replay must delete linked sessions");

        // Even the newer tok1 is now dead!
        let after = reply_of(acct.handle(
            &req("POST", REFRESH_PATH, &format!("{DEVICE_COOKIE}={tok1}"), None, Some("same-origin"), "{}"),
            T0 + 5000,
        ));
        assert_eq!(after.status, 401);
    }

    #[test]
    fn invariant_5_and_6_cap_20_and_epoch_disable_recovery_and_logout() {
        let (_dir, db, acct) = make_world(true);
        insert_session(&db, UID_A, "sess-a", "csrf-a", Some(T0), None, T0);
        let ck = "__Host-noevia_session=sess-a; __Host-noevia_csrf=csrf-a";
        let mut last_tok = String::new();
        for i in 0..20 {
            let r = reply_of(acct.handle(
                &req("POST", APPROVE_PATH, ck, Some("csrf-a"), Some("same-origin"), &format!(r#"{{"label":"Dev {i}"}}"#)),
                T0,
            ));
            assert_eq!(r.status, 201, "device {i}");
            last_tok = extract_cookie_val(&r.cookies, DEVICE_COOKIE).unwrap();
        }
        // 21st MUST fail closed with 409.
        let cap_fail = reply_of(acct.handle(
            &req("POST", APPROVE_PATH, ck, Some("csrf-a"), Some("same-origin"), r#"{"label":"Dev 21"}"#),
            T0,
        ));
        assert_eq!(cap_fail.status, 409);

        // User B cannot delete User A's device.
        let first_id: String = db
            .query_row("SELECT id FROM trusted_devices WHERE user_id=?1 LIMIT 1", [UID_A], |r| r.get(0))
            .unwrap();
        insert_session(&db, UID_B, "sess-b", "csrf-b", Some(T0), None, T0);
        let cross = reply_of(acct.handle(
            &req("DELETE", &format!("{DEVICES_PREFIX}{first_id}"), "__Host-noevia_session=sess-b; __Host-noevia_csrf=csrf-b", Some("csrf-b"), Some("same-origin"), ""),
            T0 + 1000,
        ));
        assert_eq!(cross.status, 404);

        // Logout revokes only the current browser's trusted device and clears its cookie.
        let lo = reply_of(acct.handle(
            &req("POST", "/api/auth/logout", &format!("{ck}; {DEVICE_COOKIE}={last_tok}"), Some("csrf-a"), Some("same-origin"), "{}"),
            T0 + 1000,
        ));
        assert_eq!(lo.status, 200);
        assert!(lo.cookies.iter().any(|c| c.starts_with(&format!("{DEVICE_COOKIE}=;")) && c.contains("Max-Age=0")));

        let remaining_after_logout: i64 = db
            .query_row("SELECT count(*) FROM trusted_devices WHERE user_id=?1 AND revoked_at IS NULL", [UID_A], |r| r.get(0))
            .unwrap();
        assert_eq!(remaining_after_logout, 19);

        // credential_epoch bump immediately invalidates device on refresh.
        let (tok_id, tok_val) = {
            insert_session(&db, UID_A, "sess-ep", "csrf-ep", Some(T0 + 2000), None, T0 + 2000);
            let r = reply_of(acct.handle(
                &req("POST", APPROVE_PATH, "__Host-noevia_session=sess-ep; __Host-noevia_csrf=csrf-ep", Some("csrf-ep"), Some("same-origin"), r#"{"label":"EpochDev"}"#),
                T0 + 2000,
            ));
            assert_eq!(r.status, 201);
            let id = serde_json::from_str::<serde_json::Value>(&r.body).unwrap()["id"].as_str().unwrap().to_string();
            let tv = extract_cookie_val(&r.cookies, DEVICE_COOKIE).unwrap();
            (id, tv)
        };
        db.execute("UPDATE users SET credential_epoch=credential_epoch+1 WHERE id=?1", [UID_A]).unwrap();
        let ep_fail = reply_of(acct.handle(
            &req("POST", REFRESH_PATH, &format!("{DEVICE_COOKIE}={tok_val}"), None, Some("same-origin"), "{}"),
            T0 + 3000,
        ));
        assert_eq!(ep_fail.status, 401);
        let ep_reason: String = db
            .query_row("SELECT revoked_reason FROM trusted_devices WHERE id=?1", [&tok_id], |r| r.get(0))
            .unwrap();
        assert_eq!(ep_reason, "epoch_bump");

        // revoke-all with fresh step-up revokes all remaining devices, deletes sessions, bumps epoch.
        insert_session(&db, UID_A, "sess-ra", "csrf-ra", Some(T0 + 4000), None, T0 + 4000);
        let ra = reply_of(acct.handle(
            &req("POST", REVOKE_ALL_PATH, "__Host-noevia_session=sess-ra; __Host-noevia_csrf=csrf-ra", Some("csrf-ra"), Some("same-origin"), "{}"),
            T0 + 4000,
        ));
        assert_eq!(ra.status, 200);
        let active_left: i64 = db
            .query_row("SELECT count(*) FROM trusted_devices WHERE user_id=?1 AND revoked_at IS NULL", [UID_A], |r| r.get(0))
            .unwrap();
        assert_eq!(active_left, 0);
        let sess_left: i64 = db
            .query_row("SELECT count(*) FROM sessions WHERE user_id=?1", [UID_A], |r| r.get(0))
            .unwrap();
        assert_eq!(sess_left, 0);
        let new_epoch: i64 = db
            .query_row("SELECT credential_epoch FROM users WHERE id=?1", [UID_A], |r| r.get(0))
            .unwrap();
        assert_eq!(new_epoch, 2);
    }

    #[test]
    fn refresh_origin_fetch_site_methods_and_wipes() {
        let (dir, db, acct) = make_world(true);
        // Schema migration is idempotent.
        server_store::ensure_trusted_device_schema(dir.path()).unwrap();

        insert_session(&db, UID_A, "sess-a", "csrf-a", Some(T0), None, T0);
        let ck = "__Host-noevia_session=sess-a; __Host-noevia_csrf=csrf-a";
        let approve = reply_of(acct.handle(
            &req("POST", APPROVE_PATH, ck, Some("csrf-a"), Some("same-origin"), "{}"),
            T0,
        ));
        assert_eq!(approve.status, 201);
        let tok = extract_cookie_val(&approve.cookies, DEVICE_COOKIE).unwrap();

        // Missing or cross-site Sec-Fetch-Site MUST fail closed (403).
        let no_sfs = reply_of(acct.handle(
            &req("POST", REFRESH_PATH, &format!("{DEVICE_COOKIE}={tok}"), None, None, "{}"),
            T0 + 1000,
        ));
        assert_eq!(no_sfs.status, 403);
        let xsite = reply_of(acct.handle(
            &req("POST", REFRESH_PATH, &format!("{DEVICE_COOKIE}={tok}"), None, Some("cross-site"), "{}"),
            T0 + 1000,
        ));
        assert_eq!(xsite.status, 403);

        // Missing or foreign Origin MUST fail closed (403).
        let mut no_origin = req("POST", REFRESH_PATH, &format!("{DEVICE_COOKIE}={tok}"), None, Some("same-origin"), "{}");
        no_origin.creds.origin = None;
        assert_eq!(reply_of(acct.handle(&no_origin, T0 + 1000)).status, 403);
        let mut bad_origin = req("POST", REFRESH_PATH, &format!("{DEVICE_COOKIE}={tok}"), None, Some("same-origin"), "{}");
        bad_origin.creds.origin = Some("https://evil.example.test".into());
        assert_eq!(reply_of(acct.handle(&bad_origin, T0 + 1000)).status, 403);

        // Wrong methods on fixed routes yield 405.
        assert_eq!(reply_of(acct.handle(&req("GET", REFRESH_PATH, "", None, Some("same-origin"), ""), T0)).status, 405);
        assert_eq!(reply_of(acct.handle(&req("DELETE", APPROVE_PATH, ck, Some("csrf-a"), Some("same-origin"), ""), T0)).status, 405);
        assert_eq!(reply_of(acct.handle(&req("DELETE", REVOKE_ALL_PATH, ck, Some("csrf-a"), Some("same-origin"), ""), T0)).status, 405);

        // Admin disable revokes all trusted devices for target.
        db.execute("UPDATE users SET role='admin' WHERE id=?1", [UID_B]).unwrap();
        insert_session(&db, UID_B, "sess-admin", "csrf-admin", Some(T0), None, T0);
        let disable = reply_of(acct.handle(
            &req(
                "PUT",
                &format!("/api/admin/users/{UID_A}/disabled"),
                "__Host-noevia_session=sess-admin; __Host-noevia_csrf=csrf-admin",
                Some("csrf-admin"),
                Some("same-origin"),
                r#"{"disabled":true}"#,
            ),
            T0 + 2000,
        ));
        assert_eq!(disable.status, 200);
        let disabled_reason: String = db
            .query_row("SELECT revoked_reason FROM trusted_devices WHERE user_id=?1", [UID_A], |r| r.get(0))
            .unwrap();
        assert_eq!(disabled_reason, "disabled");

        // Recovery completion revokes all active trusted devices for target.
        let rec_tok = "synthetic-recovery-token-0001";
        db.execute("UPDATE users SET disabled_at=NULL WHERE id=?1", [UID_A]).unwrap();
        insert_session(&db, UID_A, "sess-a2", "csrf-a2", Some(T0 + 3000), None, T0 + 3000);
        let approve2 = reply_of(acct.handle(
            &req("POST", APPROVE_PATH, "__Host-noevia_session=sess-a2; __Host-noevia_csrf=csrf-a2", Some("csrf-a2"), Some("same-origin"), "{}"),
            T0 + 3000,
        ));
        assert_eq!(approve2.status, 201);
        let dev2_id = serde_json::from_str::<serde_json::Value>(&approve2.body).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        db.execute(
            "INSERT INTO recoveries(token_hash,user_id,created_by,expires_at,created_at) VALUES(?1,?2,?3,?4,?5)",
            (util::digest(rec_tok), UID_A, UID_B, T0 + 60_000, T0 + 3000),
        )
        .unwrap();
        let rec = reply_of(acct.handle(
            &req(
                "POST",
                "/api/auth/recovery/complete",
                "",
                None,
                Some("same-origin"),
                &format!(r#"{{"token":"{rec_tok}","password":"new synthetic password 1234"}}"#),
            ),
            T0 + 4000,
        ));
        assert_eq!(rec.status, 200, "{}", rec.body);
        let rec_reason: String = db
            .query_row("SELECT revoked_reason FROM trusted_devices WHERE id=?1", [&dev2_id], |r| r.get(0))
            .unwrap();
        assert_eq!(rec_reason, "epoch_bump");
    }

    #[test]
    fn password_login_trust_device_opt_in_and_default_false() {
        let (_dir, db, acct) = make_world(true);
        let pw_hash = crate::open::hash_password("synthetic password 0001").unwrap();
        db.execute("UPDATE users SET password_hash=?1 WHERE id=?2", (&pw_hash, UID_A)).unwrap();

        // Default (omitted trustDevice): no trusted-device cookie, but reauth_at IS set.
        let r1 = reply_of(acct.handle(
            &req(
                "POST",
                "/api/auth/login/password",
                "",
                None,
                Some("same-origin"),
                r#"{"username":"alice","password":"synthetic password 0001"}"#,
            ),
            T0,
        ));
        assert_eq!(r1.status, 200, "{}", r1.body);
        assert!(r1.cookies.iter().all(|c| !c.contains(DEVICE_COOKIE)));
        let s1 = extract_cookie_val(&r1.cookies, "__Host-noevia_session").unwrap();
        let reauth: Option<i64> = db
            .query_row("SELECT reauth_at FROM sessions WHERE id_hash=?1", [util::digest(&s1)], |r| r.get(0))
            .unwrap();
        assert_eq!(reauth, Some(T0));

        // Opt-in trustDevice: true: issues __Host-noevia_device cookie.
        let r2 = reply_of(acct.handle(
            &req(
                "POST",
                "/api/auth/login/password",
                "",
                None,
                Some("same-origin"),
                r#"{"username":"alice","password":"synthetic password 0001","trustDevice":true}"#,
            ),
            T0 + 1000,
        ));
        assert_eq!(r2.status, 200, "{}", r2.body);
        let dev_cookie = r2
            .cookies
            .iter()
            .find(|c| c.starts_with(&format!("{DEVICE_COOKIE}=")))
            .expect("opt-in login sets device cookie");
        assert!(dev_cookie.contains("HttpOnly") && dev_cookie.contains("Secure") && !dev_cookie.contains("Domain="));
    }
}
