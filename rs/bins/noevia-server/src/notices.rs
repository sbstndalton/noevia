//! Phone push notices ("Novie wrote"), off by default behind `NOEVIA_FEATURE_NOTICES=1`.
//!
//! Sends standard Web Push (VAPID RFC 8292 ES256 + RFC 8291/8188 `aes128gcm`), always padded to
//! [`crypto::ENCRYPTED_BODY_BYTES`]. Payloads are fixed JSON tags only (`{"v":1,"kind":"novie-wrote"}`
//! or `{"v":1,"kind":"test"}`); never words, names, or titles.
//!
//! Logs record only kind, outcome word, and device count (or door state change); never endpoints,
//! device names, keys, or message content.

pub mod crypto;
pub mod endpoint;
pub mod store;

use crate::{identity, reply, App};
use axum::body::Body;
use axum::http::{header, HeaderMap, Method, Request, Response, StatusCode};
use axum::response::IntoResponse;
use chrono::{DateTime, Utc};
use crypto::VapidKey;
use endpoint::Policy;
use serde::Deserialize;
use serde_json::{json, Value};
use server_auth::{Credential, Creds, Role};
use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock, Weak};
use std::time::{Duration, Instant};
use store::{Device, DeviceState, Store, StoreErr};
use tokio::sync::{mpsc, Notify};

/// `1` turns notices on; unset, empty or `0` is off.
pub const ENABLE_ENV: &str = "NOEVIA_FEATURE_NOTICES";
/// Path to the raw 32-byte P-256 VAPID private key file (mode 0600 or 0400).
/// Defaults to `UI_DATA_DIR/notices-vapid.key`.
pub const KEY_FILE_ENV: &str = "NOEVIA_NOTICES_KEY_FILE";
/// Optional VAPID JWT `sub` claim (`mailto:` or `https:` URL). Defaults to `PUBLIC_ORIGIN` if https.
pub const SUBJECT_ENV: &str = "NOEVIA_NOTICES_SUBJECT";
/// Default VAPID key file name inside `UI_DATA_DIR`.
pub const DEFAULT_KEY_FILE_NAME: &str = "notices-vapid.key";

/// Route prefix.
pub const PREFIX: &str = "/api/notices";
/// Flag in `GET /api/features` when notices are enabled.
pub const FLAG: &str = "notices";

/// Quiet window after `POST /api/notices/here` (ms).
pub const QUIET_AFTER_HERE_MS: i64 = 60_000;
/// Cooldown after a notice is sent when he has not looked at her page since (ms).
pub const COOLDOWN_MS: i64 = 10 * 60_000;
/// Bounded in-memory queue for `notices::tell`.
pub const QUEUE_CAPACITY: usize = 64;
/// Maximum HTTP attempts per device per notice (initial try + 1 retry).
pub const MAX_ATTEMPTS: usize = 2;
/// Maximum request body size accepted on `/api/notices/*`.
const MAX_BODY_BYTES: usize = 16 * 1024;
/// Maximum trimmed device name length (chars).
const MAX_NAME_CHARS: usize = 64;
/// How long to wait on her door's `news` long-poll (door holds up to 50 s).
pub const DOOR_NEWS_WAIT: Duration = Duration::from_secs(70);
/// Door listener backoff: initial pause and cap (5 minutes).
pub const DOOR_BACKOFF_INITIAL: Duration = Duration::from_secs(5);
pub const DOOR_BACKOFF_MAX: Duration = Duration::from_secs(300);
/// Minimum pause between consecutive door `news` calls so a fast-returning door never spins.
pub const DOOR_MIN_LOOP_GAP: Duration = Duration::from_secs(2);
/// Periodic recheck while idle (no device wants `novie-wrote`) in case sessions expire silently.
const DOOR_IDLE_RECHECK: Duration = Duration::from_secs(60);

/// Notice kinds this server can send.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    NovieWrote,
    Test,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::NovieWrote => "novie-wrote",
            Kind::Test => "test",
        }
    }

    pub fn topic(self) -> &'static str {
        match self {
            Kind::NovieWrote => "novie",
            Kind::Test => "novie-test",
        }
    }

    pub fn ttl_secs(self) -> u32 {
        match self {
            Kind::NovieWrote => 24 * 3600,
            Kind::Test => 60,
        }
    }

    pub fn payload_json(self) -> String {
        json!({"v": 1, "kind": self.as_str()}).to_string()
    }

    /// Kinds a browser may subscribe to (excludes `Test`).
    pub fn from_subscribable(s: &str) -> Option<Self> {
        match s {
            "novie-wrote" => Some(Kind::NovieWrote),
            _ => None,
        }
    }
}

/// Operator settings loaded from the environment at startup.
#[derive(Clone)]
pub struct Settings {
    key: VapidKey,
    subject: String,
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("notices::Settings(..)")
    }
}

impl Settings {
    /// `Ok(None)` when off. When on, a missing or invalid key file or subject refuses startup.
    pub fn read(
        get: impl Fn(&str) -> Option<String>,
        data_dir: Option<&Path>,
    ) -> Result<Option<Settings>, String> {
        let value = |name: &str| get(name).unwrap_or_default().trim().to_owned();
        match value(ENABLE_ENV).as_str() {
            "" | "0" => return Ok(None),
            "1" => {}
            _ => return Err(format!("{ENABLE_ENV}: expected 0, 1 or empty")),
        }
        let key_path = match value(KEY_FILE_ENV) {
            s if !s.is_empty() => PathBuf::from(s),
            _ => {
                let dir = data_dir.ok_or_else(|| {
                    format!("{ENABLE_ENV}=1 requires UI_DATA_DIR or {KEY_FILE_ENV}")
                })?;
                dir.join(DEFAULT_KEY_FILE_NAME)
            }
        };
        let key =
            VapidKey::load_from_file(&key_path).map_err(|why| format!("{KEY_FILE_ENV}: {why}"))?;
        let subject = match value(SUBJECT_ENV) {
            s if !s.is_empty() => {
                if !crypto::valid_subject(&s) {
                    return Err(format!("{SUBJECT_ENV}: want mailto: or https: URL"));
                }
                s
            }
            _ => {
                let origin = value("PUBLIC_ORIGIN");
                if crypto::valid_subject(&origin) && origin.starts_with("https://") {
                    origin
                } else {
                    "mailto:notices@noevia.invalid".to_owned()
                }
            }
        };
        Ok(Some(Settings { key, subject }))
    }

    pub fn key(&self) -> &VapidKey {
        &self.key
    }

    pub fn subject(&self) -> &str {
        &self.subject
    }

    #[cfg(test)]
    pub fn for_test(key: VapidKey, subject: &str) -> Self {
        Settings {
            key,
            subject: subject.to_owned(),
        }
    }
}

/// Internal queued notification request.
#[derive(Clone, Debug)]
pub(crate) struct Job {
    account: String,
    kind: Kind,
    at_ms: i64,
}

#[derive(Default)]
struct Presence {
    /// Last `POST /api/notices/here` timestamp (ms) per `(account, kind)`.
    here: HashMap<(String, Kind), i64>,
    /// Last sent timestamp (ms) per `(account, kind)`; cleared when `here` arrives.
    last_sent: HashMap<(String, Kind), i64>,
}

/// Outcome of attempting to deliver a notice to one device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendOutcome {
    Ok,
    Gone,
    BadEndpoint,
    Failed,
}

/// Timing knobs for the door listener (shortened in tests).
#[derive(Clone, Copy, Debug)]
pub struct DoorTiming {
    pub wait: Duration,
    pub backoff_initial: Duration,
    pub backoff_max: Duration,
    pub min_loop_gap: Duration,
    pub idle_recheck: Duration,
}

impl Default for DoorTiming {
    fn default() -> Self {
        DoorTiming {
            wait: DOOR_NEWS_WAIT,
            backoff_initial: DOOR_BACKOFF_INITIAL,
            backoff_max: DOOR_BACKOFF_MAX,
            min_loop_gap: DOOR_MIN_LOOP_GAP,
            idle_recheck: DOOR_IDLE_RECHECK,
        }
    }
}

/// Runtime state of the phone notice subsystem.
pub struct Service {
    settings: Settings,
    store: Store,
    policy: Policy,
    presence: Mutex<Presence>,
    queue_tx: mpsc::Sender<Job>,
    queue_rx: Mutex<Option<mpsc::Receiver<Job>>>,
    wake_door: Arc<Notify>,
    retry_delay: Duration,
}

static GLOBAL_SERVICE: OnceLock<RwLock<Option<Weak<Service>>>> = OnceLock::new();

fn global_slot() -> &'static RwLock<Option<Weak<Service>>> {
    GLOBAL_SERVICE.get_or_init(|| RwLock::new(None))
}

fn register_global(svc: &Arc<Service>) {
    if let Ok(mut slot) = global_slot().write() {
        *slot = Some(Arc::downgrade(svc));
    }
}

/// Enqueue a notice for `account` without blocking. No-op when notices are off or uninitialized.
pub fn tell(account: &str, kind: Kind, at_ms: i64) {
    let svc = global_slot()
        .read()
        .ok()
        .and_then(|s| s.as_ref().and_then(Weak::upgrade));
    if let Some(svc) = svc {
        svc.tell_now(account, kind, at_ms);
    }
}

impl Service {
    /// Construct a new notices service and ensure its table exists in `UI_DATA_DIR/cowork.db`.
    pub fn new(settings: Settings, data_dir: &Path) -> Result<Arc<Self>, StoreErr> {
        Self::new_with_policy(settings, data_dir, Policy::standard(), Duration::from_millis(500))
    }

    pub fn new_with_policy(
        settings: Settings,
        data_dir: &Path,
        policy: Policy,
        retry_delay: Duration,
    ) -> Result<Arc<Self>, StoreErr> {
        let store = Store::new(data_dir, settings.key.fingerprint().to_owned());
        store.ensure()?;
        let (queue_tx, queue_rx) = mpsc::channel(QUEUE_CAPACITY);
        let svc = Arc::new(Service {
            settings,
            store,
            policy,
            presence: Mutex::new(Presence::default()),
            queue_tx,
            queue_rx: Mutex::new(Some(queue_rx)),
            wake_door: Arc::new(Notify::new()),
            retry_delay,
        });
        Ok(svc)
    }

    /// Start the background send worker (and register [`tell`]). Call once from `App::new`.
    pub fn start(self: &Arc<Self>) {
        register_global(self);
        let rx = self.queue_rx.lock().ok().and_then(|mut s| s.take());
        if let Some(rx) = rx {
            let svc = Arc::clone(self);
            crate::egress::spawn_in_context(async move {
                svc.run_worker(rx).await;
            });
        }
    }

    /// Start the door `news` listener (only when `novie_tab` is configured).
    pub fn start_door_listener(self: &Arc<Self>, novie_tab: crate::novie_tab::Settings) {
        let svc = Arc::clone(self);
        let account = novie_tab.account().to_owned();
        let timing = DoorTiming::default();
        crate::egress::spawn_in_context(async move {
            run_door_listener(
                svc,
                account,
                timing,
                move |after| {
                    let s = novie_tab.clone();
                    let wait = timing.wait;
                    async move {
                        let news = crate::novie_tab::door::news(&s, after.as_ref(), wait).await?;
                        Ok((
                            news.mark,
                            news.at.and_then(|t| t.timestamp_ms()),
                        ))
                    }
                },
            )
            .await;
        });
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn wake_door(&self) {
        self.wake_door.notify_one();
    }

    /// Enqueue a notice immediately without blocking.
    pub fn tell_now(&self, account: &str, kind: Kind, at_ms: i64) {
        let job = Job {
            account: account.to_owned(),
            kind,
            at_ms,
        };
        if self.queue_tx.try_send(job).is_err() {
            note_log(kind, "queue_full", 0);
        }
    }

    /// Record that the owner is currently looking at `kind` (quiet for 60 s and resets the
    /// 10-minute cooldown).
    pub fn mark_here(&self, account: &str, kind: Kind, now_ms: i64) {
        if let Ok(mut p) = self.presence.lock() {
            let key = (account.to_owned(), kind);
            p.here.insert(key.clone(), now_ms);
            p.last_sent.remove(&key);
        }
    }

    fn should_suppress(&self, account: &str, kind: Kind, now_ms: i64) -> Option<&'static str> {
        let Ok(mut p) = self.presence.lock() else {
            return None;
        };
        let key = (account.to_owned(), kind);
        if let Some(&here_at) = p.here.get(&key) {
            if now_ms.saturating_sub(here_at) < QUIET_AFTER_HERE_MS {
                return Some("quiet");
            }
        }
        if kind != Kind::Test {
            if let Some(&sent_at) = p.last_sent.get(&key) {
                if now_ms.saturating_sub(sent_at) < COOLDOWN_MS {
                    return Some("cooldown");
                }
            }
            p.last_sent.insert(key, now_ms);
        }
        None
    }

    /// Run the worker loop until the sender channel is dropped.
    pub(crate) async fn run_worker(self: Arc<Self>, mut rx: mpsc::Receiver<Job>) {
        while let Some(job) = rx.recv().await {
            self.process_job(job, identity::now_ms()).await;
        }
    }

    /// Process a single queued job (exposed for deterministic tests with explicit `now_ms`).
    pub(crate) async fn process_job(&self, job: Job, now_ms: i64) {
        let _ = job.at_ms;
        if let Some(reason) = self.should_suppress(&job.account, job.kind, now_ms) {
            note_log(job.kind, reason, 0);
            return;
        }
        let devices = match self
            .store
            .active_for_kind(&job.account, job.kind.as_str(), now_ms)
        {
            Ok(list) => list,
            Err(_) => {
                note_log(job.kind, "store_error", 0);
                return;
            }
        };
        if devices.is_empty() {
            return;
        }
        let total = devices.len();
        let (mut ok, mut gone, mut failing, mut bad_ep) = (0usize, 0usize, 0usize, 0usize);
        for device in &devices {
            match self.send_to_device(device, job.kind, now_ms).await {
                SendOutcome::Ok => ok += 1,
                SendOutcome::Gone => gone += 1,
                SendOutcome::BadEndpoint => bad_ep += 1,
                SendOutcome::Failed => failing += 1,
            }
        }
        let outcome = if bad_ep == total {
            "bad_endpoint"
        } else if ok == total {
            "ok"
        } else if gone == total {
            "gone"
        } else if failing + bad_ep == total {
            "failing"
        } else {
            "partial"
        };
        note_log(job.kind, outcome, total);
    }

    /// Deliver one notice to one device: validate endpoint, resolve ONCE and pin checked address,
    /// encrypt with fixed-length `aes128gcm`, sign VAPID ES256, at most [`MAX_ATTEMPTS`] tries,
    /// zero redirects.
    pub async fn send_to_device(
        &self,
        device: &Device,
        kind: Kind,
        now_ms: i64,
    ) -> SendOutcome {
        let Ok(url) = self.policy.parse(&device.endpoint) else {
            let _ = self.store.mark_failing(&device.id, now_ms);
            return SendOutcome::BadEndpoint;
        };
        let host = match url.host_str() {
            Some(h) => h.trim_start_matches('[').trim_end_matches(']').to_owned(),
            None => {
                let _ = self.store.mark_failing(&device.id, now_ms);
                return SendOutcome::BadEndpoint;
            }
        };
        let Ok(addrs) = self.policy.resolve_checked(&url).await else {
            let _ = self.store.mark_failing(&device.id, now_ms);
            return SendOutcome::BadEndpoint;
        };
        let Ok(client) = self.policy.client_pinned(&host, &addrs) else {
            let _ = self.store.mark_failing(&device.id, now_ms);
            return SendOutcome::Failed;
        };
        let (Ok(ua_pub), Ok(auth)) = (
            crypto::decode_p256dh(&device.p256dh),
            crypto::decode_auth(&device.auth),
        ) else {
            let _ = self.store.mark_failing(&device.id, now_ms);
            return SendOutcome::Failed;
        };
        let payload = kind.payload_json();
        let Ok(body) = crypto::encrypt_aes128gcm(&ua_pub, &auth, payload.as_bytes()) else {
            let _ = self.store.mark_failing(&device.id, now_ms);
            return SendOutcome::Failed;
        };
        let audience = endpoint::audience_of(&url);
        let now_unix = (now_ms.max(0) / 1000) as u64;
        let auth_header =
            self.settings
                .key
                .authorization_header(&audience, &self.settings.subject, now_unix);
        let ttl = kind.ttl_secs().to_string();
        let topic = kind.topic();

        for attempt in 0..MAX_ATTEMPTS {
            let req = client
                .post(url.as_str())
                .header(header::AUTHORIZATION, &auth_header)
                .header(header::CONTENT_ENCODING, "aes128gcm")
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .header("ttl", &ttl)
                .header("topic", topic)
                .body(body.clone());
            match req.send().await {
                Ok(res) => {
                    let status = res.status().as_u16();
                    if (200..300).contains(&status) {
                        let _ = self.store.mark_ok(&device.id);
                        return SendOutcome::Ok;
                    }
                    if status == 404 || status == 410 {
                        let _ = self.store.delete_by_id(&device.id);
                        self.wake_door();
                        return SendOutcome::Gone;
                    }
                    // Redirects are never followed; 3xx and non-429 4xx are not retried.
                    if (300..500).contains(&status) && status != 429 {
                        let _ = self.store.mark_failing(&device.id, now_ms);
                        return SendOutcome::Failed;
                    }
                }
                Err(_) => {}
            }
            if attempt + 1 < MAX_ATTEMPTS {
                tokio::time::sleep(self.retry_delay).await;
            }
        }
        let _ = self.store.mark_failing(&device.id, now_ms);
        SendOutcome::Failed
    }
}

/// One sequential `news` listener against her door.
///
/// - Idle (zero lines open) whenever no live device wants `novie-wrote`.
/// - First answer after start/resume only records `mark`, never emits a notice.
/// - Exponential backoff up to `timing.backoff_max` on errors, logging only state transitions.
pub async fn run_door_listener<F, Fut>(
    svc: Arc<Service>,
    account: String,
    timing: DoorTiming,
    mut ask_news: F,
) where
    F: FnMut(Option<crate::novie_tab::door::Id>) -> Fut,
    Fut: Future<Output = Result<(Option<crate::novie_tab::door::Id>, Option<i64>), crate::novie_tab::door::Refusal>>,
{
    let mut mark: Option<crate::novie_tab::door::Id> = None;
    let mut door_down = false;
    let mut backoff_step: u32 = 0;

    loop {
        let now_ms = identity::now_ms();
        let wanted = svc
            .store
            .has_any_for_kind(&account, Kind::NovieWrote.as_str(), now_ms)
            .unwrap_or(false);
        if !wanted {
            mark = None;
            backoff_step = 0;
            if door_down {
                eprintln!("[notices] door idle");
                door_down = false;
            }
            tokio::select! {
                _ = svc.wake_door.notified() => {}
                _ = tokio::time::sleep(timing.idle_recheck) => {}
            }
            continue;
        }

        let started = Instant::now();
        match ask_news(mark.clone()).await {
            Ok((new_mark, at_ms)) => {
                if door_down {
                    eprintln!("[notices] door up");
                    door_down = false;
                }
                backoff_step = 0;
                match (&mark, &new_mark) {
                    // First answer after start/resume: only record mark, never send.
                    (None, Some(m)) => {
                        mark = Some(m.clone());
                    }
                    (None, None) => {}
                    // Subsequent answer with a new mark: tell!
                    (Some(prev), Some(next)) if prev != next => {
                        mark = Some(next.clone());
                        let still_wanted = svc
                            .store
                            .has_any_for_kind(&account, Kind::NovieWrote.as_str(), identity::now_ms())
                            .unwrap_or(false);
                        if still_wanted {
                            svc.tell_now(&account, Kind::NovieWrote, at_ms.unwrap_or_else(identity::now_ms));
                        }
                    }
                    // Same mark (50 s timeout heartbeat) or no mark yet.
                    _ => {}
                }
                let elapsed = started.elapsed();
                if elapsed < timing.min_loop_gap {
                    tokio::time::sleep(timing.min_loop_gap - elapsed).await;
                }
            }
            Err(_) => {
                if !door_down {
                    eprintln!("[notices] door down");
                    door_down = true;
                }
                let shift = backoff_step.min(10);
                let delay = timing
                    .backoff_initial
                    .saturating_mul(1u32 << shift)
                    .min(timing.backoff_max);
                backoff_step = backoff_step.saturating_add(1);
                tokio::time::sleep(delay).await;
            }
        }
    }
}

fn format_log_line(kind: Kind, outcome: &str, devices: usize) -> String {
    format!(
        "[notices] kind={} outcome={outcome} devices={devices}",
        kind.as_str()
    )
}

/// Exact log format: kind, outcome code, device count. Never endpoint, name, key, or text.
fn note_log(kind: Kind, outcome: &str, devices: usize) {
    eprintln!("{}", format_log_line(kind, outcome, devices));
}

// ---------------------------------------------------------------------------
// HTTP routing & authentication
// ---------------------------------------------------------------------------

/// `Some(creds)` if notices are enabled AND path is `/api/notices` or `/api/notices/...`.
pub fn knock(app: &App, req: &Request<Body>) -> Option<Creds> {
    app.notices.as_ref()?;
    let path = req.uri().path();
    let matches = path == PREFIX || path.strip_prefix(PREFIX).is_some_and(|r| r.starts_with('/'));
    matches.then(|| creds(req.method(), req.headers()))
}

pub fn creds(method: &Method, headers: &HeaderMap) -> Creds {
    Creds::from_headers(
        method.as_str(),
        headers.iter().map(|(k, v)| (k.as_str(), v.as_bytes())),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RegisterBody {
    endpoint: String,
    p256dh: String,
    auth: String,
    name: String,
    kinds: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HereBody {
    kind: String,
}

fn offered_kinds(app: &App, user_id: &str, user_role: Role, account_role: Role) -> Vec<&'static str> {
    let may_novie = user_role == Role::Admin
        && account_role == Role::Admin
        && app
            .config
            .novie_tab
            .as_ref()
            .is_some_and(|nt| nt.is_for(user_id));
    if may_novie {
        vec![Kind::NovieWrote.as_str()]
    } else {
        Vec::new()
    }
}

fn sanitize_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let clean: String = trimmed
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME_CHARS)
        .collect();
    let clean = clean.trim().to_owned();
    (!clean.is_empty()).then_some(clean)
}

fn fmt_rfc3339(ms: i64) -> String {
    DateTime::<Utc>::from_timestamp_millis(ms)
        .unwrap_or_else(|| DateTime::<Utc>::from_timestamp(0, 0).unwrap_or_default())
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn is_valid_device_id(id: &str) -> bool {
    id.strip_prefix("nd_")
        .is_some_and(|rest| rest.len() == 24 && rest.bytes().all(|b| b.is_ascii_hexdigit()))
}

async fn read_json<T: serde::de::DeserializeOwned>(body: Body) -> Result<T, StatusCode> {
    let read = crate::account_routes::read_body(body, MAX_BODY_BYTES)
        .await
        .map_err(|()| StatusCode::BAD_REQUEST)?;
    if read.over {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    serde_json::from_slice(&read.bytes).map_err(|_| StatusCode::BAD_REQUEST)
}

fn empty(status: StatusCode) -> Response<Body> {
    let mut res = Response::new(Body::empty());
    *res.status_mut() = status;
    reply::security_headers(res.headers_mut(), true);
    res.headers_mut()
        .insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
    res
}

/// Serve one request under `/api/notices`. Browser session only; writes require CSRF + Origin.
pub async fn serve(app: &Arc<App>, creds: Creds, req: Request<Body>) -> Response<Body> {
    let Some(svc) = app.notices.clone() else {
        return reply::error(StatusCode::NOT_FOUND, "Not found", true);
    };
    let (parts, body) = req.into_parts();
    let path = parts.uri.path().to_owned();
    let method = parts.method.clone();
    let is_write = method != Method::GET && method != Method::HEAD;

    // Reads must not be cross-site either.
    if !is_write && !matches!(creds.sec_fetch_site.as_deref(), None | Some("same-origin")) {
        return reply::error(StatusCode::FORBIDDEN, "Forbidden", true);
    }

    let layer = Arc::clone(&app.identity);
    let gate_creds = creds.clone();
    let gate_path = path.clone();
    let authn = match tokio::task::spawn_blocking(move || {
        layer.gate_current_blocking(&gate_creds, &gate_path)
    })
    .await
    {
        Ok(Ok(id)) => id,
        Ok(Err(rej)) => return rej.into_response(),
        Err(_) => return identity::Rejection::Unavailable.into_response(),
    };

    // Browser session only (no device tokens, service tokens, or legacy bearer).
    let Credential::Session { id_hash, .. } = &authn.credential else {
        return reply::error(StatusCode::FORBIDDEN, "Browser session required", true);
    };
    let user_id = authn.user.id.clone();
    let session_hash = id_hash.clone();
    let offered = offered_kinds(app, &user_id, authn.user.role, authn.account_role);
    let now_ms = identity::now_ms();
    let sub = path.strip_prefix(PREFIX).unwrap_or_default();

    match (method.as_str(), sub) {
        ("GET", "" | "/") => {
            let devices = match svc.store.list_devices(&user_id, now_ms) {
                Ok(d) => d,
                Err(_) => return reply::error(StatusCode::INTERNAL_SERVER_ERROR, "Store error", true),
            };
            let list: Vec<Value> = devices
                .into_iter()
                .map(|d| {
                    let (state_str, since) = match d.state {
                        DeviceState::Ok => ("ok", None),
                        DeviceState::Failing { since_ms } => ("failing", Some(fmt_rfc3339(since_ms))),
                    };
                    let mut obj = json!({
                        "id": d.id,
                        "name": d.name,
                        "added": fmt_rfc3339(d.created_at),
                        "this": d.session_hash == session_hash,
                        "kinds": d.kinds,
                        "state": state_str,
                    });
                    if let (Some(since), Some(map)) = (since, obj.as_object_mut()) {
                        map.insert("since".into(), Value::String(since));
                    }
                    obj
                })
                .collect();
            reply::json(
                StatusCode::OK,
                &json!({
                    "key": svc.settings.key.public_key_b64(),
                    "kinds": offered,
                    "devices": list,
                }),
                true,
            )
        }
        ("POST", "/devices") => {
            let input: RegisterBody = match read_json(body).await {
                Ok(v) => v,
                Err(status) => return reply::error(status, "bad_request", true),
            };
            let Some(name) = sanitize_name(&input.name) else {
                return reply::error(StatusCode::BAD_REQUEST, "bad_request", true);
            };
            if input.kinds.is_empty() || input.kinds.len() > 8 {
                return reply::error(StatusCode::BAD_REQUEST, "bad_request", true);
            }
            let mut clean_kinds = Vec::with_capacity(input.kinds.len());
            for k in &input.kinds {
                let Some(kind) = Kind::from_subscribable(k) else {
                    return reply::error(StatusCode::BAD_REQUEST, "bad_request", true);
                };
                if !offered.contains(&kind.as_str()) {
                    return reply::error(StatusCode::BAD_REQUEST, "bad_request", true);
                }
                if !clean_kinds.iter().any(|existing| existing == k) {
                    clean_kinds.push(k.clone());
                }
            }
            if crypto::decode_p256dh(&input.p256dh).is_err()
                || crypto::decode_auth(&input.auth).is_err()
            {
                return reply::error(StatusCode::BAD_REQUEST, "bad_request", true);
            }
            let url = match svc.policy.check_for_save(&input.endpoint).await {
                Ok(u) => u,
                Err(_) => return reply::error(StatusCode::BAD_REQUEST, "not_a_push_service", true),
            };
            let normalized_endpoint = url.to_string();
            match svc.store.upsert_device(
                &user_id,
                &session_hash,
                &normalized_endpoint,
                &input.p256dh,
                &input.auth,
                &name,
                &clean_kinds,
                now_ms,
            ) {
                Ok(id) => {
                    svc.wake_door();
                    reply::json(StatusCode::CREATED, &json!({"id": id}), true)
                }
                Err(StoreErr::TooMany) => reply::error(StatusCode::CONFLICT, "too_many", true),
                Err(_) => reply::error(StatusCode::INTERNAL_SERVER_ERROR, "Store error", true),
            }
        }
        ("POST", "/here") => {
            let input: HereBody = match read_json(body).await {
                Ok(v) => v,
                Err(status) => return reply::error(status, "bad_request", true),
            };
            let Some(kind) = Kind::from_subscribable(&input.kind) else {
                return reply::error(StatusCode::BAD_REQUEST, "bad_request", true);
            };
            if !offered.contains(&kind.as_str()) {
                return reply::error(StatusCode::BAD_REQUEST, "bad_request", true);
            }
            svc.mark_here(&user_id, kind, now_ms);
            empty(StatusCode::NO_CONTENT)
        }
        ("DELETE", rest) if rest.starts_with("/devices/") => {
            let id = &rest["/devices/".len()..];
            if !is_valid_device_id(id) {
                return reply::error(StatusCode::NOT_FOUND, "not_found", true);
            }
            match svc.store.delete_device(&user_id, id) {
                Ok(true) => {
                    svc.wake_door();
                    empty(StatusCode::NO_CONTENT)
                }
                Ok(false) => reply::error(StatusCode::NOT_FOUND, "not_found", true),
                Err(_) => reply::error(StatusCode::INTERNAL_SERVER_ERROR, "Store error", true),
            }
        }
        ("POST", rest) if rest.starts_with("/devices/") && rest.ends_with("/test") => {
            let id = &rest["/devices/".len()..rest.len() - "/test".len()];
            if !is_valid_device_id(id) {
                return reply::error(StatusCode::NOT_FOUND, "not_found", true);
            }
            match svc.store.claim_test_send(&user_id, id, now_ms) {
                Ok(device) => {
                    let svc_bg = Arc::clone(&svc);
                    crate::egress::spawn_in_context(async move {
                        let outcome = svc_bg.send_to_device(&device, Kind::Test, now_ms).await;
                        let code = match outcome {
                            SendOutcome::Ok => "ok",
                            SendOutcome::Gone => "gone",
                            SendOutcome::BadEndpoint => "bad_endpoint",
                            SendOutcome::Failed => "failing",
                        };
                        note_log(Kind::Test, code, 1);
                    });
                    empty(StatusCode::ACCEPTED)
                }
                Err(StoreErr::NotFound) => reply::error(StatusCode::NOT_FOUND, "not_found", true),
                Err(StoreErr::RateLimited { retry_after_s }) => {
                    let mut res = reply::error(StatusCode::TOO_MANY_REQUESTS, "rate_limited", true);
                    if let Ok(v) = header::HeaderValue::from_str(&retry_after_s.to_string()) {
                        res.headers_mut().insert(header::RETRY_AFTER, v);
                    }
                    res
                }
                Err(_) => reply::error(StatusCode::INTERNAL_SERVER_ERROR, "Store error", true),
            }
        }
        _ => reply::error(StatusCode::NOT_FOUND, "Not found", true),
    }
}

// ---------------------------------------------------------------------------
// Session-end hooks
// ---------------------------------------------------------------------------

/// Remove subscriptions bound to `session_hash` (called on sign-out, session delete, or expiry).
pub fn on_session_ended(app: &App, session_hash: &str) {
    if let Some(svc) = app.notices.as_ref() {
        if svc.store.delete_by_session(session_hash).unwrap_or(0) > 0 {
            svc.wake_door();
        }
    }
}

/// Remove all subscriptions of `user_id` (called on account disable or delete).
pub fn on_user_ended(app: &App, user_id: &str) {
    if let Some(svc) = app.notices.as_ref() {
        if svc.store.delete_by_user(user_id).unwrap_or(0) > 0 {
            svc.wake_door();
        }
    }
}

/// Sweep dead subscriptions (called after password recovery completes).
pub fn sweep_dead(app: &App, now_ms: i64) {
    if let Some(svc) = app.notices.as_ref() {
        if svc.store.sweep(now_ms).unwrap_or(0) > 0 {
            svc.wake_door();
        }
    }
}

#[cfg(test)]
#[path = "notices/tests.rs"]
mod tests;
