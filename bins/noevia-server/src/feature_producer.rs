//! The front as its own feature-runtime producer, for a front that runs without Node
//! (`NOEVIA_RUST_FEATURE_PRODUCER=1`, off by default; unset changes nothing).
//!
//! Today the front owns every feature value, but the facts that decide availability come from
//! Node: at boot core features.cjs `createReadOnlyFeatures` captures its `bootFacts` and
//! feature-runtime.cjs `createFeatureRuntime` hands them, with a snapshot of the two availability
//! sources (`createContextCollector`), to the front's feature-context op (`hello`, `register`, then
//! `renew` every 5 s, `release` at shutdown). Until a session is Ready every feature read answers
//! 503. A front with no Node beside it therefore never gets a session, and every flag is
//! unavailable. This module builds the same registration in the front and keeps it alive through
//! the same [`Controller`] (no wire, no store token: the controller is this process's own):
//!
//! - [`boot_facts`]: features.cjs `bootFacts`, read once: the parsed operator env choices in
//!   catalog order (config.rs already parses them exactly as `parseEnv`), the boot values of the
//!   two restart features (`diaryMcpWrite`, `kiwix`: env, else the typed admin row, else its legacy
//!   row, else the catalog default; a flag value only, nothing of the Diary is read), the browser
//!   fact, whether the code sandbox is configured, and `TRUST_PROXY`;
//! - [`snapshot`]: feature-runtime.cjs `collect()`: the content fingerprints of
//!   `decision:configuration` and `inference:machines`, the choice reason (decision-settings.cjs
//!   `unavailable('choice')` over core's `get()`, which is decision_settings_routes.rs's view), and
//!   whether system-one routing is unconfigured (`unavailable() && systemOneConfiguration(env)`);
//! - [`Producer`]: `ready()` / `renew()` / `release()`, one boot id per process, at most 1024
//!   sessions, every call bounded by 2.5 s, a renew every [`TICK`].
//!
//! **The browser fact.** Node's `browserExecutor` reason is the front's engine reason when the
//! front owns Browser tasks (`NOEVIA_RUST_BROWSER=1`: `NOEVIA_BROWSER_ENGINE` set is available,
//! else the Chromium reason), else Node's own Playwright probe. A front alone has no Playwright, so
//! without `NOEVIA_RUST_BROWSER=1` the fact is the Playwright one, which is what Node's probe
//! answers in an image without it.
//!
//! **Never beside Node.** The controller holds one current session. With the switch on and Node
//! present, Node's registration is refused, Node's `readyFeatures()` fails and Node exits 1, so the
//! pair stops (fails closed, never two producers). The supervisor pairing for the switch (refuse it
//! unless the front runs alone) is a later step.
//!
//! **Fixed on purpose against Node:** after a failed renew Node drops the session and waits for the
//! next tick to register a new one, which the controller refuses while the old session is still
//! current, so features stay unavailable until that lease runs out (up to 15 s). Here a failed renew
//! registers a new session at once when the controller allows it, and otherwise keeps the old one
//! and renews it again on the next tick.
use crate::decision_settings_routes::{self, js_trim, Deployment};
use crate::upkeep::WriterLayer;
use server_account::feature_context::{
    source_fingerprint, startup, BootFacts, BrowserFact, Cancellation, ChoiceReason,
    ContextSource, Control, Controller, Registration, Reply, Snapshot,
};
use server_features::Feature;
use server_store::{Reader, StoreError, Writer};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The switch. Unset, empty or `0`: off (Node produces, as today); `1`: on; anything else refuses
/// the start, so a typo never silently leaves a front alone without features.
pub const SWITCH: &str = "NOEVIA_RUST_FEATURE_PRODUCER";
/// feature-runtime.cjs `maintain()`: one renew (or a new registration) every 5 s.
pub const TICK: Duration = Duration::from_secs(5);
/// feature-runtime.cjs `LEASE_MS`, counted from before the call (Node's `first + LEASE_MS`).
pub const LEASE: Duration = Duration::from_secs(15);
/// feature-runtime.cjs `logical()`: 2.5 s for one logical call.
const CALL_DEADLINE: Duration = Duration::from_millis(2500);
/// feature-runtime.cjs `sessions >= 1024`.
const MAX_SESSIONS: usize = 1024;
/// core system-one-router.cjs `configuration`: `parseServiceUrl(..., {paths})`, link-local refused.
const SYSTEM_ONE_PATHS: &[&str] = &["/", "/v1", "/v1/"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switch {
    Off,
    On,
}

impl Switch {
    pub fn parse(raw: Option<&str>) -> Result<Self, String> {
        match raw {
            None | Some("") | Some("0") => Ok(Switch::Off),
            Some("1") => Ok(Switch::On),
            Some(_) => Err(format!("{SWITCH} must be 1, 0 or unset")),
        }
    }
}

fn unavailable() -> StoreError {
    StoreError::NotReady("feature runtime is unavailable".into())
}

/// What Node reads from its environment at boot for the facts, read here from the same names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// config.rs `feature_context_env`: every catalog feature's env choice (features.cjs `parseEnv`).
    pub env: [Option<bool>; 23],
    /// rust-browser-executor.cjs `frontOwnsBrowser`: `NOEVIA_RUST_BROWSER === '1'`.
    pub rust_browser: bool,
    /// rust-browser-executor.cjs `nativeBrowserReason`: `String(NOEVIA_BROWSER_ENGINE || '').trim()`.
    pub browser_engine: bool,
    /// features.cjs `codeSandboxReason`: `String(CODE_HARNESS_ENDPOINT || '').trim()`.
    pub code_harness: bool,
    /// features.cjs `nativeClientAuth`: `TRUST_PROXY === 'true'`.
    pub trust_proxy: bool,
    /// `COWORK_SYSTEM_ONE_URL` as set ('' when unset: `String(undefined ?? '')`).
    pub system_one_url: String,
    /// `COWORK_DECISION_URL`, the decision view's fallback.
    pub decision: Deployment,
}

impl Settings {
    pub fn from_lookup(get: &impl Fn(&str) -> Option<String>, env: [Option<bool>; 23]) -> Self {
        let set = |name: &str| get(name).is_some_and(|v| !js_trim(&v).is_empty());
        Settings {
            env,
            rust_browser: get("NOEVIA_RUST_BROWSER").as_deref() == Some("1"),
            browser_engine: set("NOEVIA_BROWSER_ENGINE"),
            code_harness: set("CODE_HARNESS_ENDPOINT"),
            trust_proxy: get("TRUST_PROXY").as_deref() == Some("true"),
            system_one_url: get("COWORK_SYSTEM_ONE_URL").unwrap_or_default(),
            decision: Deployment::from_lookup(get),
        }
    }
}

fn index_of(feature: Feature) -> Result<usize, StoreError> {
    Feature::ALL
        .into_iter()
        .position(|f| f == feature)
        .ok_or_else(unavailable)
}

/// features.cjs `selected(name).value` at construction: env, else the typed admin row (or its
/// legacy row), else the catalog default.
fn boot_value(
    settings: &Settings,
    reader: &Reader<'_>,
    feature: Feature,
) -> Result<bool, StoreError> {
    if let Some(value) = settings.env.get(index_of(feature)?).copied().flatten() {
        return Ok(value);
    }
    Ok(startup::selected(reader, feature)?.unwrap_or(server_features::spec(feature).default))
}

/// The browser fact a front alone reports (see the module notes).
pub fn browser_fact(settings: &Settings) -> BrowserFact {
    match (settings.rust_browser, settings.browser_engine) {
        (true, true) => BrowserFact::Available,
        (true, false) => BrowserFact::MissingChromium,
        (false, _) => BrowserFact::MissingPlaywright,
    }
}

/// features.cjs `createReadOnlyFeatures(...).bootFacts`, read once at boot.
pub fn boot_facts(settings: &Settings, reader: &Reader<'_>) -> Result<BootFacts, StoreError> {
    Ok(BootFacts {
        env: settings.env,
        restart: [
            boot_value(settings, reader, Feature::DiaryMcpWrite)?,
            boot_value(settings, reader, Feature::Kiwix)?,
        ],
        browser: browser_fact(settings),
        code: settings.code_harness,
        trust_proxy: settings.trust_proxy,
    })
}

/// core system-one-router.cjs `configuration(env).reason !== null`.
pub fn system_one_unconfigured(url: &str) -> bool {
    decision_settings_routes::parse_service_url_on(url, SYSTEM_ONE_PATHS, false).is_none()
}

/// feature-runtime.cjs `createContextCollector(...).collect()`, inside the caller's snapshot.
pub fn snapshot(settings: &Settings, reader: &Reader<'_>) -> Result<Snapshot, StoreError> {
    let decision = source_fingerprint(reader, ContextSource::Decision)?;
    let machines = source_fingerprint(reader, ContextSource::InferenceMachines)?;
    // decision-settings.cjs `unavailable(kind)`: unconfigured first; the service's kinds are
    // `['choice']` (SERVICE_KINDS), so 'choice' is never the unsupported reason.
    let unconfigured = !decision_settings_routes::decision_configured(reader, &settings.decision)?;
    Ok(Snapshot {
        decision,
        machines,
        choice: unconfigured.then_some(ChoiceReason::Unconfigured),
        // `reasonId(decisionSettings.unavailable() && systemOneConfiguration(env).reason)`.
        system_one_unconfigured: unconfigured && system_one_unconfigured(&settings.system_one_url),
    })
}

/// `crypto.randomUUID()`.
fn uuid_v4() -> String {
    use rand_core::RngCore;
    let mut b = [0u8; 16];
    rand_core::OsRng.fill_bytes(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Active {
    session: String,
    sequence: u64,
    expires: Instant,
}

#[derive(Default)]
struct Lease {
    active: Option<Active>,
    sessions: usize,
}

/// What one maintenance step did (for the log and the tests).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Registered,
    Renewed,
    /// The renew failed and a new session could not be registered yet; the old one is kept.
    Kept,
}

/// The in-process producer: one boot id and its facts, the current session.
pub struct Producer {
    controller: Arc<Controller>,
    writes: Arc<WriterLayer>,
    settings: Settings,
    boot: String,
    facts: BootFacts,
    lease: Mutex<Lease>,
}

impl Producer {
    /// Reads the boot facts once (features.cjs captures them at construction).
    pub fn new(
        controller: Arc<Controller>,
        writes: Arc<WriterLayer>,
        settings: Settings,
    ) -> Result<Self, StoreError> {
        let writer = writes.writer()?;
        let facts = writer.read(|reader| boot_facts(&settings, reader))?;
        Ok(Producer {
            controller,
            writes,
            settings,
            boot: uuid_v4(),
            facts,
            lease: Mutex::new(Lease::default()),
        })
    }

    pub fn facts(&self) -> &BootFacts {
        &self.facts
    }

    fn lease(&self) -> Result<std::sync::MutexGuard<'_, Lease>, StoreError> {
        self.lease.lock().map_err(|_| StoreError::Poisoned)
    }

    fn control(cancel: &Cancellation) -> Result<Control, StoreError> {
        Ok(Control {
            request: uuid_v4().parse().map_err(|_| unavailable())?,
            deadline: Instant::now() + CALL_DEADLINE,
            cancelled: cancel.signal(),
        })
    }

    fn register(&self, writer: &Writer, lease: &mut Lease) -> Result<(), StoreError> {
        if lease.sessions >= MAX_SESSIONS {
            return Err(unavailable());
        }
        let session = uuid_v4();
        lease.sessions += 1;
        let snapshot = writer.read(|reader| snapshot(&self.settings, reader))?;
        let cancel = Cancellation::default();
        let control = Self::control(&cancel)?;
        let started = Instant::now();
        let facts = self.facts.clone();
        let reply = self.controller.register(
            writer,
            &control,
            Registration {
                boot: self.boot.parse().map_err(|_| unavailable())?,
                session: session.parse().map_err(|_| unavailable())?,
                facts: facts.clone(),
                snapshot,
            },
            |tx| startup::initialize(tx, &facts, crate::identity::now_ms()),
        )?;
        if !matches!(reply, Reply::Ready(_)) {
            return Err(unavailable());
        }
        // feature-runtime.cjs `ready()` ends with `read(() => true)`: the session must read.
        writer.read(|reader| self.controller.view(reader).map(|_| ()))?;
        lease.active = Some(Active {
            session,
            sequence: 0,
            expires: started + LEASE,
        });
        Ok(())
    }

    fn renew(&self, writer: &Writer, active: &mut Active) -> Result<(), StoreError> {
        let snapshot = writer.read(|reader| snapshot(&self.settings, reader))?;
        let sequence = active.sequence.checked_add(1).ok_or_else(unavailable)?;
        let cancel = Cancellation::default();
        let control = Self::control(&cancel)?;
        let started = Instant::now();
        let reply = self.controller.renew(
            writer,
            &control,
            self.boot.parse().map_err(|_| unavailable())?,
            active.session.parse().map_err(|_| unavailable())?,
            sequence,
            snapshot,
        )?;
        if !matches!(reply, Reply::Ready(_)) {
            return Err(unavailable());
        }
        active.sequence = sequence;
        active.expires = started + LEASE;
        Ok(())
    }

    /// One step: register when there is no live session, renew otherwise (blocking: SQLite).
    pub fn tick(&self) -> Result<Step, StoreError> {
        let writer = self.writes.writer()?;
        let mut lease = self.lease()?;
        if lease
            .active
            .as_ref()
            .is_some_and(|a| Instant::now() >= a.expires)
        {
            lease.active = None;
        }
        let Some(mut active) = lease.active.clone() else {
            self.register(&writer, &mut lease)?;
            return Ok(Step::Registered);
        };
        match self.renew(&writer, &mut active) {
            Ok(()) => {
                lease.active = Some(active);
                Ok(Step::Renewed)
            }
            Err(renew) => match self.register(&writer, &mut lease) {
                Ok(()) => Ok(Step::Registered),
                // The controller still has the old session current: renew it next tick.
                Err(_) if Instant::now() < active.expires => Ok(Step::Kept),
                Err(_) => {
                    lease.active = None;
                    Err(renew)
                }
            },
        }
    }

    /// feature-runtime.cjs `release()`: the session is given back (shutdown).
    pub fn release(&self) -> Result<(), StoreError> {
        let writer = self.writes.writer()?;
        let mut lease = self.lease()?;
        let Some(active) = lease.active.take() else {
            return Ok(());
        };
        let cancel = Cancellation::default();
        let control = Self::control(&cancel)?;
        match self.controller.release(
            &writer,
            &control,
            self.boot.parse().map_err(|_| unavailable())?,
            active.session.parse().map_err(|_| unavailable())?,
        )? {
            Reply::Released => Ok(()),
            _ => Err(unavailable()),
        }
    }
}

/// Boot: with the switch on, the first registration must succeed before the routes serve, as
/// Node's `readyFeatures()` precedes its listeners. `Ok(None)` with the switch off.
pub async fn start(
    app: &Arc<crate::App>,
    get: &impl Fn(&str) -> Option<String>,
) -> Result<Option<Arc<Producer>>, String> {
    if Switch::parse(get(SWITCH).as_deref())? == Switch::Off {
        return Ok(None);
    }
    let Some(layer) = app.feature_context.as_ref() else {
        return Err(format!("{SWITCH}=1 needs NOEVIA_START_ID (the feature runtime)"));
    };
    let settings = Settings::from_lookup(get, app.config.feature_context_env);
    let controller = layer.controller();
    let writes = Arc::clone(&app.writes);
    let made = tokio::task::spawn_blocking(move || {
        let producer = Producer::new(controller, writes, settings)?;
        producer.tick().map(|_| producer)
    })
    .await
    .map_err(|_| "feature producer did not run".to_string())?;
    match made {
        Ok(producer) => Ok(Some(Arc::new(producer))),
        Err(e) => Err(format!("feature producer: first registration failed: {e}")),
    }
}

/// The maintenance loop: a step every [`TICK`] until `stop`, then the release.
pub fn spawn(
    producer: Arc<Producer>,
    mut stop: tokio::sync::watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval_at(tokio::time::Instant::now() + TICK, TICK);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = interval.tick() => {
                    let p = Arc::clone(&producer);
                    // A failed step confers nothing; the next tick may recover.
                    let _ = tokio::task::spawn_blocking(move || p.tick()).await;
                }
                changed = stop.changed() => {
                    if changed.is_err() || *stop.borrow() {
                        break;
                    }
                }
            }
        }
        let p = Arc::clone(&producer);
        let _ = tokio::task::spawn_blocking(move || p.release()).await;
    })
}
