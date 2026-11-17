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
//! pair stops (fails closed, never two producers). The web supervisor refuses the switch for every
//! start that runs Node, and for the front alone (`NOEVIA_SUPERVISOR_FRONT_ONLY=1`) turns it on
//! itself when the front lists [`CAPABILITY`] (nothing else would produce the facts there).
//!
//! **Fixed on purpose against Node** (sbstndalton/noevia#2892):
//! after a failed renew Node drops the session and registers a new one on each next tick, which the
//! controller refuses while the old session is still current, so features stay unavailable until
//! that lease runs out (up to 15 s) and every refused attempt spends one of the controller's 1024
//! sessions (never freed while the front runs). Here a failed renew keeps the session and renews it
//! again next tick while this side's lease (shorter than the controller's) still runs; only an
//! expired lease registers anew.
use crate::decision_settings_routes::{self, js_trim, Deployment};
use crate::upkeep::WriterLayer;
use server_account::feature_context::{
    source_fingerprint, startup, BootFacts, BrowserFact, Cancellation, ChoiceReason, ContextSource,
    Control, Controller, Registration, Reply, Snapshot,
};
use server_features::Feature;
use server_store::{Reader, StoreError, Writer};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The switch. Unset, empty or `0`: off (Node produces, as today); `1`: on; anything else refuses
/// the start (config.rs parses it with the other switches), so a typo never silently leaves a front
/// alone without features.
pub const SWITCH: &str = "NOEVIA_RUST_FEATURE_PRODUCER";
/// The `--features` line of a front that can produce its own facts. The web supervisor turns the
/// switch on only for a front it starts alone, and only when the front lists this line.
pub const CAPABILITY: &str = "rust-feature-producer";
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

/// `crypto.randomUUID()` (no indexing: the workspace denies it; a failed OS source is an error).
fn uuid_v4() -> Result<String, StoreError> {
    use rand_core::RngCore;
    let mut bytes = [0u8; 16];
    rand_core::OsRng
        .try_fill_bytes(&mut bytes)
        .map_err(|_| unavailable())?;
    let [a0, a1, a2, a3, b0, b1, c0, c1, d0, d1, e0, e1, e2, e3, e4, e5] = bytes;
    let c0 = (c0 & 0x0f) | 0x40;
    let d0 = (d0 & 0x3f) | 0x80;
    Ok(format!(
        "{a0:02x}{a1:02x}{a2:02x}{a3:02x}-{b0:02x}{b1:02x}-{c0:02x}{c1:02x}-{d0:02x}{d1:02x}-\
         {e0:02x}{e1:02x}{e2:02x}{e3:02x}{e4:02x}{e5:02x}"
    ))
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
    /// The renew failed while the lease still runs; the session is kept and renewed next tick.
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
            boot: uuid_v4()?,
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
            request: uuid_v4()?.parse().map_err(|_| unavailable())?,
            deadline: Instant::now() + CALL_DEADLINE,
            cancelled: cancel.signal(),
        })
    }

    fn register(&self, writer: &Writer, lease: &mut Lease) -> Result<(), StoreError> {
        if lease.sessions >= MAX_SESSIONS {
            return Err(unavailable());
        }
        let session = uuid_v4()?;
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
        // Counted only once the controller has taken the session (its refusals insert nothing),
        // so refused attempts never use up the cap.
        lease.sessions += 1;
        if !matches!(reply, Reply::Ready(_)) {
            return Err(unavailable());
        }
        // As feature-runtime.cjs `ready()`: the lease is ours as soon as it is acknowledged, then
        // `read(() => true)`. A read that fails (a source changed in between) leaves the session
        // to renew next tick, not a current session this side forgot.
        lease.active = Some(Active {
            session,
            sequence: 0,
            expires: started + LEASE,
        });
        writer.read(|reader| self.controller.view(reader).map(|_| ()))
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
            // The controller's lease outlives ours (it counts from after the call), so while ours
            // runs the session is still current there: renew it again next tick rather than spend a
            // registration the controller would refuse (and count against its 1024).
            Err(_) if Instant::now() < active.expires => Ok(Step::Kept),
            Err(renew) => {
                lease.active = None;
                Err(renew)
            }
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

/// Boot: with the switch on (config.rs `feature_producer`), the first registration must succeed
/// before the routes serve, as Node's `readyFeatures()` precedes its listeners. `Ok(None)` with
/// the switch off. `get` reads the facts' own environment names.
pub async fn start(
    app: &Arc<crate::App>,
    get: &impl Fn(&str) -> Option<String>,
) -> Result<Option<Arc<Producer>>, String> {
    if app.config.feature_producer == Switch::Off {
        return Ok(None);
    }
    let Some(layer) = app.feature_context.as_ref() else {
        return Err(format!(
            "{SWITCH}=1 needs NOEVIA_START_ID (the feature runtime)"
        ));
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

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::App;
    use server_store::{db_path, rusqlite::Connection};
    type Error = Box<dyn std::error::Error>;

    const START: &str = "11111111111111111111111111111111";

    fn lookup<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |key| {
            pairs
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| (*v).to_string())
        }
    }

    fn settings(pairs: &[(&str, &str)]) -> Settings {
        Settings::from_lookup(&lookup(pairs), [None; 23])
    }

    /// A front over a synthetic cowork.db (Node's schema), as account_routes.rs's tests build it.
    fn fixture(extra: &[(&str, &str)]) -> Result<(tempfile::TempDir, Connection, Arc<App>), Error> {
        let dir = tempfile::tempdir()?;
        let db = Connection::open(db_path(dir.path()))?;
        db.execute_batch(include_str!(
            "../../../crates/server-store/tests/fixtures/node-schema.sql"
        ))?;
        let data = dir.path().to_string_lossy().into_owned();
        let config = crate::config::Config::from_lookup(|key| match key {
            "NOEVIA_LEGACY_UPSTREAM" => Some("http://127.0.0.1:9".into()),
            "UI_DATA_DIR" => Some(data.clone()),
            "NOEVIA_START_ID" => Some(START.into()),
            "PUBLIC_ORIGIN" => Some("https://noevia.example.test".into()),
            _ => extra
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| (*v).to_string()),
        })?;
        Ok((dir, db, App::new(config)))
    }

    fn producer(app: &Arc<App>, pairs: &[(&str, &str)]) -> Result<Producer, Error> {
        let controller = app
            .feature_context
            .as_ref()
            .ok_or("missing runtime")?
            .controller();
        let settings = Settings::from_lookup(&lookup(pairs), app.config.feature_context_env);
        Ok(Producer::new(
            controller,
            Arc::clone(&app.writes),
            settings,
        )?)
    }

    fn read<T>(
        app: &Arc<App>,
        f: impl FnOnce(&Reader<'_>) -> Result<T, StoreError>,
    ) -> Result<T, Error> {
        Ok(app.writes.writer()?.read(f)?)
    }

    #[test]
    fn ids_are_random_v4() -> Result<(), Error> {
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..64 {
            let id = uuid_v4()?;
            assert_eq!(id.len(), 36, "{id}");
            assert_eq!(id.chars().nth(14), Some('4'), "{id}");
            assert!(
                matches!(id.chars().nth(19), Some('8' | '9' | 'a' | 'b')),
                "{id}"
            );
            assert!(id
                .chars()
                .all(|c| c == '-' || c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
            assert!(seen.insert(id));
        }
        // And the controller's id type takes it.
        let cancel = Cancellation::default();
        let control = Producer::control(&cancel)?;
        assert!(!control.request.is_nil());
        Ok(())
    }

    #[test]
    fn switch_is_strict() {
        for off in [None, Some(""), Some("0")] {
            assert_eq!(Switch::parse(off), Ok(Switch::Off), "{off:?}");
        }
        assert_eq!(Switch::parse(Some("1")), Ok(Switch::On));
        for bad in [" 1", "1 ", "true", "yes", "on", "2", "01"] {
            assert!(Switch::parse(Some(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn settings_read_the_environment_as_core() {
        let none = settings(&[]);
        assert!(!none.rust_browser && !none.browser_engine && !none.code_harness);
        assert!(!none.trust_proxy);
        assert_eq!(none.system_one_url, "");
        assert_eq!(none.decision, Deployment::default());
        // `String(x || '').trim()` with JS whitespace (a no-break space and a BOM are blank).
        for blank in ["", " ", "\t\n", "\u{a0}", "\u{feff}", "\u{3000} "] {
            let s = settings(&[
                ("CODE_HARNESS_ENDPOINT", blank),
                ("NOEVIA_BROWSER_ENGINE", blank),
            ]);
            assert!(!s.code_harness && !s.browser_engine, "{blank:?}");
        }
        let s = settings(&[
            ("CODE_HARNESS_ENDPOINT", " http://sandbox:9 "),
            ("NOEVIA_BROWSER_ENGINE", "x"),
            ("NOEVIA_RUST_BROWSER", "1"),
            ("TRUST_PROXY", "true"),
            ("COWORK_SYSTEM_ONE_URL", "http://10.0.0.1"),
            ("COWORK_DECISION_URL", "http://10.0.0.2"),
        ]);
        assert!(s.code_harness && s.browser_engine && s.rust_browser && s.trust_proxy);
        assert_eq!(s.system_one_url, "http://10.0.0.1");
        assert_eq!(s.decision.url, "http://10.0.0.2");
        // Exact comparisons in core: `=== '1'` and `=== 'true'`.
        for (name, value) in [
            ("NOEVIA_RUST_BROWSER", "true"),
            ("NOEVIA_RUST_BROWSER", " 1"),
            ("TRUST_PROXY", "TRUE"),
            ("TRUST_PROXY", "1"),
            ("TRUST_PROXY", " true"),
        ] {
            let s = settings(&[(name, value)]);
            assert!(!s.rust_browser && !s.trust_proxy, "{name}={value}");
        }
    }

    #[test]
    fn browser_fact_follows_the_owner() {
        let fact = |pairs: &[(&str, &str)]| browser_fact(&settings(pairs));
        assert!(fact(&[]) == BrowserFact::MissingPlaywright);
        assert!(fact(&[("NOEVIA_BROWSER_ENGINE", "x")]) == BrowserFact::MissingPlaywright);
        assert!(fact(&[("NOEVIA_RUST_BROWSER", "1")]) == BrowserFact::MissingChromium);
        assert!(
            fact(&[("NOEVIA_RUST_BROWSER", "1"), ("NOEVIA_BROWSER_ENGINE", "x")])
                == BrowserFact::Available
        );
    }

    #[test]
    fn system_one_url_rule() {
        for configured in [
            "http://10.0.0.1",
            "http://10.0.0.1/",
            "http://10.0.0.1/v1",
            "http://10.0.0.1:8040/v1/",
            " http://pi5.lan:8040 ",
        ] {
            assert!(!system_one_unconfigured(configured), "{configured}");
        }
        for unconfigured in [
            "",
            "http://10.0.0.1/v2",
            "http://10.0.0.1/v1/chat",
            "http://8.8.8.8",
            "http://u:p@10.0.0.1",
            "http://10.0.0.1/?x",
            // system-one-router.cjs passes no linkLocal: the default refuses link-local.
            "http://169.254.1.2",
            "http://[fe80::1]",
        ] {
            assert!(system_one_unconfigured(unconfigured), "{unconfigured}");
        }
        // The decision rule is unchanged: paths ['/'] only.
        assert!(decision_settings_routes::parse_service_url("http://10.0.0.1/v1", true).is_none());
        assert!(decision_settings_routes::parse_service_url("http://169.254.1.2", true).is_some());
    }

    #[test]
    fn boot_facts_take_env_then_admin_row_then_default() -> Result<(), Error> {
        let (_dir, db, app) = fixture(&[])?;
        let facts = read(&app, |r| boot_facts(&settings(&[]), r))?;
        assert!(facts.env == [None; 23]);
        assert!(facts.restart == [false, false], "catalog defaults");
        assert!(facts.browser == BrowserFact::MissingPlaywright);
        assert!(!facts.code && !facts.trust_proxy);

        db.execute(
            "INSERT INTO settings(key,value) VALUES('feature:kiwix','true'),('feature:diaryMcpWrite','false')",
            [],
        )?;
        let facts = read(&app, |r| boot_facts(&settings(&[]), r))?;
        assert!(facts.restart == [false, true], "admin rows");

        // An untyped row is not a choice (features.cjs reads 'true'/'false' text only).
        db.execute(
            "UPDATE settings SET value='yes' WHERE key='feature:kiwix'",
            [],
        )?;
        let facts = read(&app, |r| boot_facts(&settings(&[]), r))?;
        assert!(
            facts.restart == [false, false],
            "untyped row falls to the default"
        );

        // An env choice wins over the row (and is the facts' env slot).
        let mut env = [None; 23];
        *env.get_mut(index_of(Feature::DiaryMcpWrite)?)
            .ok_or("index")? = Some(true);
        *env.get_mut(index_of(Feature::Kiwix)?).ok_or("index")? = Some(false);
        db.execute(
            "UPDATE settings SET value='true' WHERE key='feature:kiwix'",
            [],
        )?;
        let s = Settings::from_lookup(
            &lookup(&[
                ("CODE_HARNESS_ENDPOINT", "http://sandbox:9"),
                ("TRUST_PROXY", "true"),
            ]),
            env,
        );
        let facts = read(&app, |r| boot_facts(&s, r))?;
        assert!(facts.restart == [true, false], "env wins");
        assert!(facts.env == env);
        assert!(facts.code && facts.trust_proxy);
        Ok(())
    }

    #[test]
    fn snapshot_follows_the_decision_view() -> Result<(), Error> {
        let (_dir, db, app) = fixture(&[])?;
        let unset = settings(&[]);
        let snap = read(&app, |r| snapshot(&unset, r))?;
        assert!(snap.choice == Some(ChoiceReason::Unconfigured));
        assert!(snap.system_one_unconfigured);
        let (decision, machines) = read(&app, |r| {
            Ok((
                source_fingerprint(r, ContextSource::Decision)?,
                source_fingerprint(r, ContextSource::InferenceMachines)?,
            ))
        })?;
        assert_eq!(snap.decision, decision);
        assert_eq!(snap.machines, machines);

        // Unconfigured decision but a system-one endpoint: only the choice reason.
        let one = settings(&[("COWORK_SYSTEM_ONE_URL", "http://10.0.0.1/v1")]);
        let snap = read(&app, |r| snapshot(&one, r))?;
        assert!(snap.choice == Some(ChoiceReason::Unconfigured));
        assert!(!snap.system_one_unconfigured);

        // The deployment's URL configures it: `unavailable() && ...` is null.
        let env_url = settings(&[("COWORK_DECISION_URL", "http://192.168.1.20:8040")]);
        let snap = read(&app, |r| snapshot(&env_url, r))?;
        assert!(snap.choice.is_none() && !snap.system_one_unconfigured);
        // A path is not a decision service URL.
        let bad = settings(&[("COWORK_DECISION_URL", "http://192.168.1.20:8040/v1")]);
        assert!(read(&app, |r| snapshot(&bad, r))?.choice.is_some());

        // A saved admin row wins over the deployment (an empty saved URL is unconfigured).
        db.execute(
            "INSERT INTO settings(key,value) VALUES('decision:configuration','{\"url\":\"\",\"timeoutMs\":1500}')",
            [],
        )?;
        let snap = read(&app, |r| snapshot(&env_url, r))?;
        assert!(snap.choice == Some(ChoiceReason::Unconfigured));
        assert_ne!(snap.decision, decision, "the fingerprint follows the row");
        db.execute(
            "UPDATE settings SET value='{\"url\":\"http://10.0.0.9:8040\",\"timeoutMs\":900}' WHERE key='decision:configuration'",
            [],
        )?;
        assert!(read(&app, |r| snapshot(&unset, r))?.choice.is_none());
        // A non-string URL is `String(url)`: a number is not a URL.
        db.execute(
            "UPDATE settings SET value='{\"url\":8040,\"timeoutMs\":900}' WHERE key='decision:configuration'",
            [],
        )?;
        assert!(read(&app, |r| snapshot(&unset, r))?.choice.is_some());

        // An Inference machine's address wins over the saved row.
        db.execute(
            "INSERT INTO settings(key,value) VALUES('inference:machines','{\"version\":1,\"machines\":[{\"id\":\"m1\",\"name\":\"Box\",\"address\":\"http://10.0.0.7\"}],\"assignments\":{\"decision\":{\"machine\":\"m1\",\"port\":8040}}}')",
            [],
        )?;
        let snap = read(&app, |r| snapshot(&unset, r))?;
        assert!(snap.choice.is_none() && !snap.system_one_unconfigured);
        assert_ne!(snap.machines, machines);
        Ok(())
    }

    #[tokio::test]
    async fn producer_registers_renews_and_releases() -> Result<(), Error> {
        let (_dir, db, app) = fixture(&[])?;
        let controller = app
            .feature_context
            .as_ref()
            .ok_or("missing runtime")?
            .controller();
        // No producer: every feature read is unavailable (a front alone today).
        assert!(read(&app, |r| controller.view(r).map(|_| ())).is_err());

        let p = producer(&app, &[("TRUST_PROXY", "true")])?;
        assert_eq!(p.tick()?, Step::Registered);
        let view = read(&app, |r| controller.view(r))?;
        assert!(view.facts == *p.facts());
        assert!(view.facts.trust_proxy);
        assert!(view.snapshot.choice == Some(ChoiceReason::Unconfigured));
        assert_eq!(p.tick()?, Step::Renewed);
        assert_eq!(p.tick()?, Step::Renewed);

        // Another producer (Node's registration) is refused while this session is current.
        let other = producer(&app, &[])?;
        assert!(other.tick().is_err());
        assert_eq!(
            other.lease()?.sessions,
            0,
            "a refused registration is not counted"
        );
        assert!(read(&app, |r| controller.view(r))?.facts == *p.facts());

        // A source change is seen by the next renew's snapshot.
        db.execute(
            "INSERT INTO settings(key,value) VALUES('decision:configuration','{\"url\":\"http://10.0.0.9:8040\",\"timeoutMs\":900}')",
            [],
        )?;
        assert!(
            read(&app, |r| controller.view(r).map(|_| ())).is_err(),
            "stale snapshot"
        );
        assert_eq!(p.tick()?, Step::Renewed);
        assert!(read(&app, |r| controller.view(r))?
            .snapshot
            .choice
            .is_none());

        // The controller drops the session (as a lost renew would leave it) while this side's lease
        // runs: the session is kept, no registration is spent; once the lease is out, a new one.
        let session = p.lease()?.active.clone().ok_or("active")?.session;
        let cancel = Cancellation::default();
        let control = Producer::control(&cancel)?;
        let writer = app.writes.writer()?;
        controller.release(&writer, &control, p.boot.parse()?, session.parse()?)?;
        let spent = p.lease()?.sessions;
        assert_eq!(p.tick()?, Step::Kept);
        assert_eq!(p.lease()?.sessions, spent, "no registration spent");
        p.lease()?.active.as_mut().ok_or("active")?.expires = Instant::now();
        assert_eq!(p.tick()?, Step::Registered);
        assert_eq!(p.lease()?.sessions, spent + 1);
        assert!(read(&app, |r| controller.view(r).map(|_| ())).is_ok());

        // Facts are read once: an admin change after boot does not change this boot's facts, so a
        // later registration of the same boot is still accepted.
        db.execute(
            "INSERT INTO settings(key,value) VALUES('feature:kiwix','true')",
            [],
        )?;
        p.release()?;
        assert!(
            read(&app, |r| controller.view(r).map(|_| ())).is_err(),
            "released"
        );
        p.release()?; // nothing left to give back
        assert_eq!(p.tick()?, Step::Registered);
        assert!(read(&app, |r| controller.view(r))?.facts.restart == [false, false]);
        p.release()?;
        Ok(())
    }

    #[tokio::test]
    async fn start_is_off_unless_switched_on() -> Result<(), Error> {
        for off in [&[][..], &[(SWITCH, "0")][..], &[(SWITCH, "")][..]] {
            let (_dir, _db, app) = fixture(off)?;
            assert_eq!(app.config.feature_producer, Switch::Off);
            // Only the parsed switch counts: a stray value in the facts' lookup changes nothing.
            assert!(start(&app, &lookup(&[(SWITCH, "1")])).await?.is_none());
        }
        // config.rs refuses anything else before the front opens anything.
        for bad in ["yes", "true", " 1", "2"] {
            assert!(fixture(&[(SWITCH, bad)]).is_err(), "{bad:?}");
        }
        // Beside Node the front refuses to produce (Node registers its own session).
        assert!(fixture(&[(SWITCH, "1")]).is_err());
        let (_dir, _db, app) = fixture(&[(SWITCH, "1"), (crate::config::FRONT_ONLY, "1")])?;
        assert_eq!(app.config.feature_producer, Switch::On);
        let producer = start(&app, &lookup(&[])).await?.ok_or("on")?;
        let controller = app
            .feature_context
            .as_ref()
            .ok_or("missing runtime")?
            .controller();
        assert!(read(&app, |r| controller.view(r).map(|_| ())).is_ok());

        // The loop gives the session back when told to stop.
        let (tx, rx) = tokio::sync::watch::channel(false);
        let handle = spawn(producer, rx);
        tx.send(true)?;
        tokio::time::timeout(Duration::from_secs(10), handle).await??;
        assert!(read(&app, |r| controller.view(r).map(|_| ())).is_err());
        Ok(())
    }

    #[tokio::test]
    async fn start_needs_the_feature_runtime() -> Result<(), Error> {
        let dir = tempfile::tempdir()?;
        let data = dir.path().to_string_lossy().into_owned();
        for (switch, on) in [(None, false), (Some("1"), true)] {
            let config = crate::config::Config::from_lookup(|key| match key {
                "NOEVIA_LEGACY_UPSTREAM" => Some("http://127.0.0.1:9".into()),
                "UI_DATA_DIR" => Some(data.clone()),
                SWITCH => switch.map(str::to_owned),
                crate::config::FRONT_ONLY => switch.map(|_| "1".to_owned()),
                _ => None,
            })?;
            let app = App::new(config);
            assert!(app.feature_context.is_none());
            let started = start(&app, &lookup(&[])).await;
            if on {
                assert!(started.is_err());
            } else {
                assert!(started?.is_none());
            }
        }
        Ok(())
    }

    #[test]
    fn the_front_advertises_the_capability_the_supervisor_pairs_on() {
        assert_eq!(
            crate::FEATURES.iter().filter(|f| **f == CAPABILITY).count(),
            1
        );
    }
}
