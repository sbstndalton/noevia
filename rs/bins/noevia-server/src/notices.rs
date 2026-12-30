//! Phone push notices ("Novie wrote"), off by default behind `NOEVIA_FEATURE_NOTICES=1`.
//!
//! Sends standard Web Push (VAPID RFC 8292 ES256 + RFC 8291/8188 `aes128gcm`), always padded to
//! [`crypto::ENCRYPTED_BODY_BYTES`]. Payloads are fixed JSON tags only (`{"v":1,"kind":"novie-wrote"}`,
//! one of the three [`ALARMS`], or `{"v":1,"kind":"test"}`); never words, names, or titles.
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
use store::{Device, DeviceState, Owed, Store, StoreErr};
use tokio::sync::{mpsc, oneshot, Notify};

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
/// The first pause before an alarm that didn't arrive is tried again, in steps of the pause between two tries of one sending; it doubles.
const OWED_FIRST: u32 = 30;
const OWED_MOST: u32 = 30 * 64;
/// How long a page waits to hear whether notices leave this server at all.
const ASKED: Duration = Duration::from_secs(5);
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
/// Pause between door `news` calls when the door reported no proactive message yet (`mark: null`,
/// so no `after` parameter is sent and the door replies immediately).
pub const DOOR_NONE_RECHECK: Duration = Duration::from_secs(30);
/// Periodic recheck while idle (no device wants `novie-wrote`) in case sessions expire silently.
const DOOR_IDLE_RECHECK: Duration = Duration::from_secs(60);
/// Per-device backoff after delivery failure (ms), doubling up to [`DEVICE_BACKOFF_MAX_MS`].
pub const DEVICE_BACKOFF_INITIAL_MS: i64 = 60_000;
pub const DEVICE_BACKOFF_MAX_MS: i64 = 30 * 60_000;

/// Notice kinds this server can send.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    NovieWrote,
    /// The password has opened her on a device her door didn't know.
    NewDevice,
    /// Her password was changed or removed.
    PasswordChanged,
    /// Too many wrong passwords: her door has shut that way in for a while.
    WrongTries,
    Test,
}

/// What must reach him also while he has her page open somewhere, and right after another notice: it may not be him who sits there.
/// In the order of `door::News::counts`.
pub const ALARMS: [Kind; 3] = [Kind::NewDevice, Kind::PasswordChanged, Kind::WrongTries];
/// Every kind a browser can switch on, all by one switch.
pub const SUBSCRIBABLE: [Kind; 4] = [
    Kind::NovieWrote,
    Kind::NewDevice,
    Kind::PasswordChanged,
    Kind::WrongTries,
];

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::NovieWrote => "novie-wrote",
            Kind::NewDevice => "new-device",
            Kind::PasswordChanged => "password-changed",
            Kind::WrongTries => "wrong-tries",
            Kind::Test => "test",
        }
    }

    /// The push service reads this one, and a later notice replaces an undelivered one of the same topic. So each kind has its own,
    /// and an alarm's says nothing.
    pub fn topic(self) -> &'static str {
        match self {
            Kind::NovieWrote => "novie",
            Kind::NewDevice => "novie-2",
            Kind::PasswordChanged => "novie-3",
            Kind::WrongTries => "novie-4",
            Kind::Test => "novie-test",
        }
    }

    pub fn ttl_secs(self) -> u32 {
        match self {
            Kind::Test => 60,
            _ => 24 * 3600,
        }
    }

    pub fn payload_json(self) -> String {
        json!({"v": 1, "kind": self.as_str()}).to_string()
    }

    /// Kinds a browser may subscribe to (excludes `Test`).
    pub fn from_subscribable(s: &str) -> Option<Self> {
        SUBSCRIBABLE.into_iter().find(|k| k.as_str() == s)
    }

    pub fn is_alarm(self) -> bool {
        ALARMS.contains(&self)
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
    /// Per-device failure backoff: `(consecutive_failures, retry_at_ms)`.
    device_backoff: HashMap<String, (u32, i64)>,
}

/// What a page asks of the one that sends. It is done there and nowhere else, so a test goes exactly the way every other notice goes.
enum Errand {
    Test(Device),
    /// Whether notices can leave at all.
    Sends(oneshot::Sender<bool>),
}

/// When what is owed is tried again: how often it has failed, and not before.
type Pauses = HashMap<(String, Kind, u32), (u32, Instant)>;

/// Outcome of attempting to deliver a notice to one device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendOutcome {
    Ok,
    Gone,
    BadEndpoint,
    Tainted,
    Failed,
}

impl SendOutcome {
    fn word(self) -> &'static str {
        match self {
            SendOutcome::Ok => "ok",
            SendOutcome::Gone => "gone",
            SendOutcome::BadEndpoint => "bad_endpoint",
            SendOutcome::Tainted => "tainted",
            SendOutcome::Failed => "failing",
        }
    }
}

/// Timing knobs for the door listener (shortened in tests).
#[derive(Clone, Copy, Debug)]
pub struct DoorTiming {
    pub wait: Duration,
    pub backoff_initial: Duration,
    pub backoff_max: Duration,
    pub min_loop_gap: Duration,
    pub none_recheck: Duration,
    pub idle_recheck: Duration,
}

impl Default for DoorTiming {
    fn default() -> Self {
        DoorTiming {
            wait: DOOR_NEWS_WAIT,
            backoff_initial: DOOR_BACKOFF_INITIAL,
            backoff_max: DOOR_BACKOFF_MAX,
            min_loop_gap: DOOR_MIN_LOOP_GAP,
            none_recheck: DOOR_NONE_RECHECK,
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
    errands_tx: mpsc::Sender<Errand>,
    errands_rx: Mutex<Option<mpsc::Receiver<Errand>>>,
    /// Something is owed to a device.
    owed: Notify,
    wake_door: Arc<Notify>,
    retry_delay: Duration,
    #[cfg(test)]
    test_logs: Mutex<Vec<String>>,
    #[cfg(test)]
    test_held: std::sync::atomic::AtomicBool,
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
        Self::new_with_policy(
            settings,
            data_dir,
            Policy::standard(),
            Duration::from_millis(500),
        )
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
        let (errands_tx, errands_rx) = mpsc::channel(QUEUE_CAPACITY);
        let svc = Arc::new(Service {
            settings,
            store,
            policy,
            presence: Mutex::new(Presence::default()),
            queue_tx,
            queue_rx: Mutex::new(Some(queue_rx)),
            errands_tx,
            errands_rx: Mutex::new(Some(errands_rx)),
            owed: Notify::new(),
            wake_door: Arc::new(Notify::new()),
            retry_delay,
            #[cfg(test)]
            test_logs: Mutex::new(Vec::new()),
            #[cfg(test)]
            test_held: std::sync::atomic::AtomicBool::new(false),
        });
        Ok(svc)
    }

    /// Start what sends in the background (and register [`tell`]). Call once from `App::new`.
    pub fn start(self: &Arc<Self>) {
        register_global(self);
        let rx = self.queue_rx.lock().ok().and_then(|mut s| s.take());
        if let Some(rx) = rx {
            crate::egress::spawn_in_context(Arc::clone(self).run_worker(rx));
        }
        let rx = self.errands_rx.lock().ok().and_then(|mut s| s.take());
        if let Some(rx) = rx {
            crate::egress::spawn_in_context(Arc::clone(self).run_errands(rx));
            crate::egress::spawn_in_context(Arc::clone(self).run_owed());
        }
    }

    /// Whether notices leave this server, as the ones that send see it. No answer is a no.
    pub async fn sends(&self) -> bool {
        let (tell, told) = oneshot::channel();
        if self.errands_tx.try_send(Errand::Sends(tell)).is_err() {
            return false;
        }
        matches!(tokio::time::timeout(ASKED, told).await, Ok(Ok(true)))
    }

    #[cfg(not(test))]
    async fn held(&self) -> bool {
        crate::egress::is_current_context_tainted_async().await
    }
    /// The other tests in this process must not decide it.
    #[cfg(test)]
    async fn held(&self) -> bool {
        self.test_held.load(std::sync::atomic::Ordering::SeqCst)
    }

    async fn run_errands(self: Arc<Self>, mut rx: mpsc::Receiver<Errand>) {
        while let Some(errand) = rx.recv().await {
            let svc = Arc::clone(&self);
            // One slow device keeps nobody waiting.
            crate::egress::spawn_in_context(async move {
                match errand {
                    Errand::Sends(tell) => {
                        let _ = tell.send(!svc.held().await);
                    }
                    Errand::Test(device) => {
                        let now = identity::now_ms();
                        let outcome = svc.send_to_device(&device, Kind::Test, now).await;
                        if matches!(outcome, SendOutcome::Ok | SendOutcome::Gone) {
                            svc.clear_device_backoff(&device.id);
                        }
                        svc.emit_log(Kind::Test, outcome.word(), 1);
                    }
                }
            });
        }
    }

    /// Alarms are owed to each device until its push service has taken them (store.rs, `notice_owed`): over a network that is gone, a
    /// restart, and whatever else holds a notice up. Tried again with a growing pause.
    async fn run_owed(self: Arc<Self>) {
        let mut pauses = Pauses::new();
        loop {
            let wait = self.pay_owed(&mut pauses).await;
            tokio::select! {
                _ = self.owed.notified() => {}
                _ = tokio::time::sleep(wait) => {}
            }
        }
    }

    /// Sends once whatever is owed and due, to all devices beside each other. How long until something is due again.
    async fn pay_owed(&self, pauses: &mut Pauses) -> Duration {
        let now_ms = identity::now_ms();
        let Ok(all) = self.store_op(move |s| s.owed(now_ms)).await else {
            return self.retry_delay * OWED_FIRST;
        };
        let key = |o: &Owed| (o.device.id.clone(), o.kind, o.count);
        let there: std::collections::HashSet<_> = all.iter().map(key).collect();
        pauses.retain(|k, _| there.contains(k));
        let at = Instant::now();
        let due: Vec<Owed> = all
            .into_iter()
            .filter(|o| pauses.get(&key(o)).is_none_or(|(_, until)| *until <= at))
            .collect();
        let sending = due.iter().map(|o| async move {
            let outcome = self.send_to_device(&o.device, o.kind, now_ms).await;
            if outcome == SendOutcome::Ok {
                let (id, kind, count) = key(o);
                // Not crossed off: it comes once more rather than never.
                let _ = self
                    .store_op(move |s| s.settle(&id, kind.as_str(), count))
                    .await;
                self.clear_device_backoff(&o.device.id);
            }
            outcome
        });
        let sending: Vec<_> = sending.collect();
        let sent = futures_util::future::join_all(sending).await;
        for (o, outcome) in due.iter().zip(sent) {
            self.emit_log(o.kind, outcome.word(), 1);
            let tries = pauses.get(&key(o)).map_or(0, |(n, _)| *n);
            let pause = OWED_FIRST
                .saturating_mul(1 << tries.min(10))
                .min(OWED_MOST);
            let until = Instant::now() + self.retry_delay * pause;
            pauses.insert(key(o), (tries + 1, until));
        }
        let next = pauses.values().map(|(_, until)| *until).min();
        next.map_or(DOOR_IDLE_RECHECK * 60, |at| {
            at.saturating_duration_since(Instant::now())
        })
    }

    /// Start the door `news` listener (only when `novie_tab` is configured).
    pub fn start_door_listener(self: &Arc<Self>, novie_tab: crate::novie_tab::Settings) {
        let svc = Arc::clone(self);
        let account = novie_tab.account().to_owned();
        let timing = DoorTiming::default();
        crate::egress::spawn_in_context(async move {
            run_door_listener(svc, account, timing, move |after| {
                let s = novie_tab.clone();
                let wait = timing.wait;
                async move {
                    let news = crate::novie_tab::door::news(&s, after.as_ref(), wait).await?;
                    let at_ms = news.at.and_then(|t| t.timestamp_ms());
                    Ok((news.mark, at_ms, news.counts))
                }
            })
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

    /// Run a synchronous [`Store`] call off Tokio's async worker threads.
    pub(crate) async fn store_op<T: Send + 'static>(
        &self,
        f: impl FnOnce(Store) -> Result<T, StoreErr> + Send + 'static,
    ) -> Result<T, StoreErr> {
        let store = self.store.clone();
        tokio::task::spawn_blocking(move || f(store))
            .await
            .unwrap_or(Err(StoreErr::Unavailable))
    }

    fn emit_log(&self, kind: Kind, outcome: &str, devices: usize) {
        let line = format_log_line(kind, outcome, devices);
        #[cfg(test)]
        if let Ok(mut logs) = self.test_logs.lock() {
            logs.push(line.clone());
        }
        eprintln!("{line}");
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

    /// Read-only suppression check: never stamps `last_sent` before a push actually succeeds.
    fn check_suppressed(
        &self,
        account: &str,
        kind: Kind,
        now_ms: i64,
    ) -> (Option<&'static str>, Option<i64>) {
        let Ok(p) = self.presence.lock() else {
            return (None, None);
        };
        let key = (account.to_owned(), kind);
        let here_at = p.here.get(&key).copied();
        if let Some(h) = here_at {
            if now_ms.saturating_sub(h) < QUIET_AFTER_HERE_MS {
                return (Some("quiet"), here_at);
            }
        }
        if kind != Kind::Test {
            if let Some(&sent_at) = p.last_sent.get(&key) {
                if now_ms.saturating_sub(sent_at) < COOLDOWN_MS {
                    return (Some("cooldown"), here_at);
                }
            }
        }
        (None, here_at)
    }

    /// Stamp `last_sent` only after at least one push service accepted the notice, and only if
    /// `mark_here` did not arrive while sending was in flight.
    fn record_sent_if_unchanged(
        &self,
        account: &str,
        kind: Kind,
        now_ms: i64,
        here_before: Option<i64>,
    ) {
        if kind == Kind::Test {
            return;
        }
        if let Ok(mut p) = self.presence.lock() {
            let key = (account.to_owned(), kind);
            if p.here.get(&key).copied() == here_before {
                p.last_sent.insert(key, now_ms);
            }
        }
    }

    fn device_in_backoff(&self, device_id: &str, now_ms: i64) -> bool {
        self.presence
            .lock()
            .ok()
            .and_then(|p| p.device_backoff.get(device_id).copied())
            .is_some_and(|(_, retry_at_ms)| now_ms < retry_at_ms)
    }

    fn clear_device_backoff(&self, device_id: &str) {
        if let Ok(mut p) = self.presence.lock() {
            p.device_backoff.remove(device_id);
        }
    }

    fn record_device_failure(&self, device_id: &str, now_ms: i64) {
        if let Ok(mut p) = self.presence.lock() {
            let prev = p
                .device_backoff
                .get(device_id)
                .map_or(0, |(count, _)| *count);
            let failures = prev.saturating_add(1);
            let shift = prev.min(10);
            let delay = DEVICE_BACKOFF_INITIAL_MS
                .saturating_mul(1i64 << shift)
                .min(DEVICE_BACKOFF_MAX_MS);
            p.device_backoff.insert(
                device_id.to_owned(),
                (failures, now_ms.saturating_add(delay)),
            );
        }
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
        let (suppressed, here_before) = self.check_suppressed(&job.account, job.kind, now_ms);
        if let Some(reason) = suppressed {
            self.emit_log(job.kind, reason, 0);
            return;
        }
        let account = job.account.clone();
        let kind_str = job.kind.as_str().to_owned();
        let devices = match self
            .store_op(move |s| s.active_for_kind(&account, &kind_str, now_ms))
            .await
        {
            Ok(list) => list,
            Err(_) => {
                self.emit_log(job.kind, "store_error", 0);
                return;
            }
        };
        if devices.is_empty() {
            return;
        }
        let all = devices.len();
        let due: Vec<Device> = devices
            .into_iter()
            .filter(|d| !self.device_in_backoff(&d.id, now_ms))
            .collect();
        let (attempted, backed_off) = (due.len(), all - due.len());
        // Beside each other: one slow device doesn't hold the others up.
        let sending: Vec<_> = due
            .iter()
            .map(|d| self.send_to_device(d, job.kind, now_ms))
            .collect();
        let sent = futures_util::future::join_all(sending).await;
        let (mut ok, mut gone, mut failing, mut bad_ep, mut tainted) =
            (0usize, 0usize, 0usize, 0usize, 0usize);
        for (device, outcome) in due.iter().zip(sent) {
            match outcome {
                SendOutcome::Ok => {
                    self.clear_device_backoff(&device.id);
                    ok += 1;
                }
                SendOutcome::Gone => {
                    self.clear_device_backoff(&device.id);
                    gone += 1;
                }
                SendOutcome::BadEndpoint => {
                    self.record_device_failure(&device.id, now_ms);
                    bad_ep += 1;
                }
                SendOutcome::Tainted => {
                    // Not the device's fault: never mark it failing or advance its backoff.
                    tainted += 1;
                }
                SendOutcome::Failed => {
                    self.record_device_failure(&device.id, now_ms);
                    failing += 1;
                }
            }
        }
        if ok > 0 {
            self.record_sent_if_unchanged(&job.account, job.kind, now_ms, here_before);
        }
        let outcome = if attempted == 0 && backed_off > 0 {
            "backoff"
        } else if tainted == attempted && attempted > 0 {
            "tainted"
        } else if bad_ep == attempted && attempted > 0 {
            "bad_endpoint"
        } else if ok == attempted && backed_off == 0 {
            "ok"
        } else if gone == attempted && backed_off == 0 {
            "gone"
        } else if failing + bad_ep == attempted && attempted > 0 {
            "failing"
        } else {
            "partial"
        };
        self.emit_log(job.kind, outcome, attempted);
    }

    async fn mark_failing_async(&self, device_id: &str, now_ms: i64) {
        let id = device_id.to_owned();
        let _ = self.store_op(move |s| s.mark_failing(&id, now_ms)).await;
    }

    async fn mark_ok_async(&self, device_id: &str) {
        let id = device_id.to_owned();
        let _ = self.store_op(move |s| s.mark_ok(&id)).await;
    }

    async fn delete_by_id_async(&self, device_id: &str) {
        let id = device_id.to_owned();
        let _ = self.store_op(move |s| s.delete_by_id(&id)).await;
    }

    /// Deliver one notice to one device: validate endpoint, resolve ONCE and pin checked address,
    /// encrypt with fixed-length `aes128gcm`, sign VAPID ES256, at most [`MAX_ATTEMPTS`] tries,
    /// zero redirects.
    pub async fn send_to_device(&self, device: &Device, kind: Kind, now_ms: i64) -> SendOutcome {
        let Ok(url) = self.policy.parse(&device.endpoint) else {
            self.mark_failing_async(&device.id, now_ms).await;
            return SendOutcome::BadEndpoint;
        };
        let host = match url.host_str() {
            Some(h) => h.trim_start_matches('[').trim_end_matches(']').to_owned(),
            None => {
                self.mark_failing_async(&device.id, now_ms).await;
                return SendOutcome::BadEndpoint;
            }
        };
        let addrs = match self.policy.resolve_checked(&url).await {
            Ok(a) => a,
            Err(endpoint::ResolveErr::Tainted) => return SendOutcome::Tainted,
            Err(endpoint::ResolveErr::Refused) => {
                self.mark_failing_async(&device.id, now_ms).await;
                return SendOutcome::BadEndpoint;
            }
        };
        let Ok(client) = self.policy.client_pinned(&host, &addrs) else {
            self.mark_failing_async(&device.id, now_ms).await;
            return SendOutcome::Failed;
        };
        let (Ok(ua_pub), Ok(auth)) = (
            crypto::decode_p256dh(&device.p256dh),
            crypto::decode_auth(&device.auth),
        ) else {
            self.mark_failing_async(&device.id, now_ms).await;
            return SendOutcome::Failed;
        };
        let payload = kind.payload_json();
        let Ok(body) = crypto::encrypt_aes128gcm(&ua_pub, &auth, payload.as_bytes()) else {
            self.mark_failing_async(&device.id, now_ms).await;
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
                // The same for every kind, so it tells the push service nothing: a phone that sleeps is woken.
                .header("urgency", "high")
                .body(body.clone());
            match req.send().await {
                Ok(res) => {
                    let status = res.status().as_u16();
                    if (200..300).contains(&status) {
                        self.mark_ok_async(&device.id).await;
                        return SendOutcome::Ok;
                    }
                    if status == 404 || status == 410 {
                        self.delete_by_id_async(&device.id).await;
                        self.wake_door();
                        return SendOutcome::Gone;
                    }
                    // Redirects are never followed; 3xx and non-429 4xx are not retried.
                    if (300..500).contains(&status) && status != 429 {
                        self.mark_failing_async(&device.id, now_ms).await;
                        return SendOutcome::Failed;
                    }
                }
                Err(err) => {
                    if crate::egress::is_diary_tainted_error(&err) {
                        return SendOutcome::Tainted;
                    }
                }
            }
            if attempt + 1 < MAX_ATTEMPTS {
                tokio::time::sleep(self.retry_delay).await;
            }
        }
        self.mark_failing_async(&device.id, now_ms).await;
        SendOutcome::Failed
    }
}

/// Separate "never asked yet" from "asked, she has no proactive message yet (`mark: null`)".
#[derive(Clone, PartialEq, Eq)]
enum DoorMark {
    Unasked,
    NoneYet,
    At(crate::novie_tab::door::Id),
}

/// One sequential `news` listener against her door.
///
/// - Idle (zero lines open) whenever no live device wants a notice.
/// - A count of [`ALARMS`] that is another one than before is owed to every device as an alarm ([`Store::count`]), in the same step in
///   which it is kept. So what happened while this server was down is told too; with no device the counts are forgotten, and the next
///   answer only sets them. One that the door leaves out says nothing.
/// - First answer after start/resume only records `Unasked -> NoneYet | At(mark)`, never sends.
/// - `NoneYet -> At(mark)` and `At(prev) -> At(next)` (where `prev != next`) notify him.
/// - While `NoneYet`, the door answers immediately (no `after`), so sleep `timing.none_recheck`
///   (30 s default) instead of `timing.min_loop_gap` (2 s).
/// - Exponential backoff up to `timing.backoff_max` on errors, logging only state transitions.
pub async fn run_door_listener<F, Fut>(
    svc: Arc<Service>,
    account: String,
    timing: DoorTiming,
    mut ask_news: F,
) where
    F: FnMut(Option<crate::novie_tab::door::Id>) -> Fut,
    Fut: Future<
        Output = Result<
            (
                Option<crate::novie_tab::door::Id>,
                Option<i64>,
                [Option<u32>; 3],
            ),
            crate::novie_tab::door::Refusal,
        >,
    >,
{
    let mut state = DoorMark::Unasked;
    let mut door_down = false;
    let mut backoff_step: u32 = 0;

    loop {
        let now_ms = identity::now_ms();
        let acc = account.clone();
        let wanted = svc
            .store_op(move |s| {
                let wanted = s.has_any(&acc, now_ms)?;
                if !wanted {
                    s.forget_counts(&acc)?;
                }
                Ok(wanted)
            })
            .await;
        // Nobody can say: what is known stays, and it is asked again.
        let Ok(wanted) = wanted else {
            tokio::time::sleep(timing.backoff_initial).await;
            continue;
        };
        if !wanted {
            state = DoorMark::Unasked;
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

        let after = match &state {
            DoorMark::At(id) => Some(id.clone()),
            DoorMark::Unasked | DoorMark::NoneYet => None,
        };
        let started = Instant::now();
        match ask_news(after).await {
            Ok((new_mark, at_ms, counts)) => {
                if door_down {
                    eprintln!("[notices] door up");
                    door_down = false;
                }
                backoff_step = 0;
                let should_tell = match (&state, &new_mark) {
                    // First answer after start/resume: only record state, never send.
                    (DoorMark::Unasked, Some(m)) => {
                        state = DoorMark::At(m.clone());
                        false
                    }
                    (DoorMark::Unasked, None) => {
                        state = DoorMark::NoneYet;
                        false
                    }
                    // Known "none", then a mark appears: tell him!
                    (DoorMark::NoneYet, Some(m)) => {
                        state = DoorMark::At(m.clone());
                        true
                    }
                    // Subsequent answer with a different mark: tell him!
                    (DoorMark::At(prev), Some(next)) if prev != next => {
                        state = DoorMark::At(next.clone());
                        true
                    }
                    // Same mark (50 s timeout heartbeat), still none, or mark cleared.
                    _ => false,
                };
                if should_tell {
                    let acc = account.clone();
                    let now = identity::now_ms();
                    let still_wanted = svc
                        .store_op(move |s| s.has_any_for_kind(&acc, Kind::NovieWrote.as_str(), now))
                        .await
                        .unwrap_or(false);
                    if still_wanted {
                        svc.tell_now(
                            &account,
                            Kind::NovieWrote,
                            at_ms.unwrap_or_else(identity::now_ms),
                        );
                    }
                }
                let acc = account.clone();
                let now = identity::now_ms();
                // Not kept: the next answer says the same once more.
                let owes = svc.store_op(move |s| s.count(&acc, counts, now)).await;
                if owes == Ok(true) {
                    svc.owed.notify_one();
                }
                let min_gap = if matches!(state, DoorMark::NoneYet) {
                    timing.none_recheck
                } else {
                    timing.min_loop_gap
                };
                let elapsed = started.elapsed();
                if elapsed < min_gap {
                    tokio::time::sleep(min_gap - elapsed).await;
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
    let matches = path == PREFIX
        || path
            .strip_prefix(PREFIX)
            .is_some_and(|r| r.starts_with('/'));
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

fn offered_kinds(
    app: &App,
    user_id: &str,
    user_role: Role,
    account_role: Role,
) -> Vec<&'static str> {
    let may_novie = user_role == Role::Admin
        && account_role == Role::Admin
        && app
            .config
            .novie_tab
            .as_ref()
            .is_some_and(|nt| nt.is_for(user_id));
    if may_novie {
        SUBSCRIBABLE.map(Kind::as_str).to_vec()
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
    res.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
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
            let uid = user_id.clone();
            let devices = match svc.store_op(move |s| s.list_devices(&uid, now_ms)).await {
                Ok(d) => d,
                Err(_) => {
                    return reply::error(StatusCode::INTERNAL_SERVER_ERROR, "Store error", true)
                }
            };
            let list: Vec<Value> = devices
                .into_iter()
                .map(|d| {
                    let (state_str, since) = match d.state {
                        DeviceState::Ok => ("ok", None),
                        DeviceState::Failing { since_ms } => {
                            ("failing", Some(fmt_rfc3339(since_ms)))
                        }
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
            let mut said = json!({
                "key": svc.settings.key.public_key_b64(),
                "kinds": offered,
                "devices": list,
            });
            // Then the page doesn't say that notices are on.
            if !offered.is_empty() && !svc.sends().await {
                if let Some(said) = said.as_object_mut() {
                    said.insert("held".into(), Value::Bool(true));
                }
            }
            reply::json(StatusCode::OK, &said, true)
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
                Err(endpoint::ResolveErr::Tainted) => {
                    return reply::error(
                        StatusCode::FORBIDDEN,
                        crate::egress::TAINTED_ERR_CODE,
                        true,
                    );
                }
                Err(endpoint::ResolveErr::Refused) => {
                    return reply::error(StatusCode::BAD_REQUEST, "not_a_push_service", true);
                }
            };
            let normalized_endpoint = url.to_string();
            let uid = user_id.clone();
            let sh = session_hash.clone();
            let p256dh = input.p256dh;
            let auth = input.auth;
            match svc
                .store_op(move |s| {
                    s.upsert_device(
                        &uid,
                        &sh,
                        &normalized_endpoint,
                        &p256dh,
                        &auth,
                        &name,
                        &clean_kinds,
                        now_ms,
                    )
                })
                .await
            {
                Ok(id) => {
                    svc.clear_device_backoff(&id);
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
            // Being here answers for what she wrote, never for an alarm.
            let Some(kind) = Kind::from_subscribable(&input.kind).filter(|k| !k.is_alarm()) else {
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
            let uid = user_id.clone();
            let id_owned = id.to_owned();
            match svc
                .store_op(move |s| s.delete_device(&uid, &id_owned))
                .await
            {
                Ok(true) => {
                    svc.clear_device_backoff(id);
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
            if !svc.sends().await {
                return reply::error(StatusCode::SERVICE_UNAVAILABLE, "held", true);
            }
            let uid = user_id.clone();
            let id_owned = id.to_owned();
            match svc
                .store_op(move |s| s.claim_test_send(&uid, &id_owned, now_ms))
                .await
            {
                Ok(device) => {
                    if svc.errands_tx.try_send(Errand::Test(device)).is_err() {
                        return reply::error(StatusCode::SERVICE_UNAVAILABLE, "held", true);
                    }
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

/// The session a request names, as the store has it. `old_names`: whether this install still takes the old cookie names.
pub fn session_of(creds: &Creds, old_names: bool) -> Option<String> {
    match creds.session_cookie(old_names) {
        server_auth::request::AuthCookie::Value { value, .. } if !value.is_empty() => {
            Some(server_auth::js::digest(&value))
        }
        _ => None,
    }
}

/// Remove subscriptions bound to `session_hash` (called on sign-out, session delete, or expiry).
pub fn on_session_ended(app: &App, session_hash: &str) {
    if let Some(svc) = app.notices.as_ref() {
        if svc.store.delete_by_session(session_hash).unwrap_or(0) > 0 {
            svc.wake_door();
        }
    }
}

/// Async version of [`on_session_ended`] for async handlers (runs SQLite on `spawn_blocking`).
pub async fn on_session_ended_async(app: &App, session_hash: String) {
    if let Some(svc) = app.notices.as_ref() {
        if svc
            .store_op(move |s| s.delete_by_session(&session_hash))
            .await
            .unwrap_or(0)
            > 0
        {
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

/// Async version of [`on_user_ended`] for async handlers (runs SQLite on `spawn_blocking`).
pub async fn on_user_ended_async(app: &App, user_id: String) {
    if let Some(svc) = app.notices.as_ref() {
        if svc
            .store_op(move |s| s.delete_by_user(&user_id))
            .await
            .unwrap_or(0)
            > 0
        {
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

/// Async version of [`sweep_dead`] for async handlers (runs SQLite on `spawn_blocking`).
pub async fn sweep_dead_async(app: &App, now_ms: i64) {
    if let Some(svc) = app.notices.as_ref() {
        if svc.store_op(move |s| s.sweep(now_ms)).await.unwrap_or(0) > 0 {
            svc.wake_door();
        }
    }
}

#[cfg(test)]
#[path = "notices/tests.rs"]
mod tests;
