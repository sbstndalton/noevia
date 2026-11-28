//! Track R14 step 7: core's toolbox chat facts (toolbox-chat-facts.cjs `buildFacts`, published as
//! `toolbox-chat-facts.json`) built by this process, for the toolbox catalogue [`crate::mcp_discovery::read`]
//! composes (the permitted view, the connectors page, the admin directory listing, the project catalogue).
//!
//! Behind `NOEVIA_RUST_CHAT_FACTS=1` (read once; unset or any other value: core's file, as today). On,
//! the catalogue no longer needs core to publish: the built-in boxes are core's own definitions
//! (contracts/builtin-toolboxes.json, written by tools/gen-chat-facts-fixtures.cjs from core's
//! toolboxes.cjs, kiwix.cjs and gdrive-tools.cjs), offered as core index.cjs offers them:
//! - `core` always; `offline-wikipedia` when the `kiwix` feature is on and `KIWIX_URL` is a plain
//!   http(s) origin; `gdrive` always (a connector box, kept whatever `ENABLED_TOOLBOXES` says); each other
//!   box only when `ENABLED_TOOLBOXES` offers it (mcp-servers `toolboxOffered`, the discovery handle's);
//! - `defaults` `["core"]`, `connectorBoxes` `["gdrive"]`;
//! - `harnessEnabled`: the `codeHarness` feature now (features.cjs `enabled`, code_routes.rs `feature`);
//! - `hasRepositories`: `CODE_REPOS` names a usable repository (code-harness `parse_repos`, as core's code
//!   service parses it once at its start: here once, at the first build).
//!
//! The picker (`GET /api/toolboxes`) prefers core's file whatever the switch says: its token estimates
//! are built from core's prefill measurements, which only the chat process has (prefill.cjs, fed by the
//! chat stream). The facts built here carry an empty measurement set; with the switch on the picker
//! falls back to them only when core's file is not provably current (core not running).
//!
//! The `kiwix` flag is a construction flag (it needs a restart): core reads `selected().value` once at
//! its start. This process takes that very value from core's feature registration (boot facts), so a
//! setting changed since core's start shows nowhere until core restarts; while no registration can be
//! read it keeps the last value read (none yet: not ready), and with no feature context at all (no
//! core registers here) it reads the setting's selected value at each build. Named difference: a `KIWIX_URL` core cannot parse stops core's start;
//! here it only means no Offline Wikipedia box.
//! `KIWIX_URL` and `CODE_REPOS` are this process's environment and filesystem, the same container as
//! core's.
//!
//! Recorded proof: tests/fixtures/chat-facts-node.v1.json (12 configurations through core's own boxes and
//! buildFacts); the test module below replays them through [`build`].
use crate::App;
use js_json::{wtf16, JValue};
use std::sync::{Arc, OnceLock};

/// core contracts copy: the three built-in boxes, in core's offer order.
const BOXES_JSON: &str = include_str!("../../../contracts/builtin-toolboxes.json");
/// toolboxes.cjs `TOOL_PREFILL_TARGET_MS`.
const PREFILL_TARGET_MS: f64 = 14000.0;
const CORE: &str = "core";
const KIWIX: &str = "offline-wikipedia";
/// toolboxes.cjs `CONNECTOR_BOXES`.
const CONNECTORS: [&str; 1] = ["gdrive"];

/// `NOEVIA_RUST_CHAT_FACTS=1`, read once.
pub fn native() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("NOEVIA_RUST_CHAT_FACTS").is_ok_and(|v| v == "1"))
}

/// noevia#3289: the line logged the first time this process builds facts with [`native`] on (counts only:
/// no ids, names or values), so a flip of `NOEVIA_RUST_CHAT_FACTS` can be proven from the log.
fn first_build_line(seen: &std::sync::atomic::AtomicBool, facts: &JValue) -> Option<String> {
    if seen.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return None;
    }
    let boxes = match facts.get("builtin") {
        JValue::Arr(b) => b.len(),
        _ => 0,
    };
    Some(format!(
        "chat_facts: native (NOEVIA_RUST_CHAT_FACTS=1) built, boxes={boxes}"
    ))
}

/// The built-in boxes of the contract file (empty if it cannot be read, which its test rules out).
fn boxes() -> &'static [JValue] {
    static BOXES: OnceLock<Vec<JValue>> = OnceLock::new();
    BOXES.get_or_init(|| match wtf16::parse(BOXES_JSON) {
        Ok(doc) => match doc.get("boxes") {
            JValue::Arr(items) => items.clone(),
            _ => Vec::new(),
        },
        Err(_) => Vec::new(),
    })
}

/// What decides the facts, read from the deployment.
pub struct Inputs<'a> {
    /// The Offline Wikipedia box exists (core: `featureConstruction.kiwix && KIWIX_URL`, and the URL
    /// accepted by createKiwixTools).
    pub kiwix: bool,
    /// `toolboxOffered(id)` over `ENABLED_TOOLBOXES`.
    pub offered: &'a dyn Fn(&str) -> bool,
    pub harness_enabled: bool,
    pub has_repositories: bool,
}

/// Core's built-in boxes offered for `(kiwix, offered)` (`toolboxes.cjs` `builtinToolboxes()`):
/// connector boxes (`gdrive`) are always included; other built-ins (`core`, and `offline-wikipedia`
/// when `kiwix` is active) are included when `offered(id)` is true.
pub(crate) fn builtin_boxes(kiwix: bool, offered: &dyn Fn(&str) -> bool) -> Vec<&'static JValue> {
    boxes()
        .iter()
        .filter(|b| {
            let id = b.get("id").as_str().unwrap_or_default();
            (id != KIWIX || kiwix) && (CONNECTORS.contains(&id) || offered(id))
        })
        .collect()
}

/// Whether the Offline Wikipedia built-in box is currently active (`false` if unavailable/unconfigured,
/// fail-closed for write classification since `offline-wikipedia` contains only reads).
/// Only the MCP tool plan reads it (tool_runner.rs, behind `rust-storage-reads`; sbstndalton/noevia#3328).
#[cfg(feature = "rust-storage-reads")]
pub(crate) fn kiwix_active(app: &App) -> bool {
    kiwix_box(app).unwrap_or(false)
}

/// buildFacts over core's built-in boxes as index.cjs wires them (without core's `version`/`kind`
/// header, which only the file carries).
pub fn build(inputs: &Inputs<'_>) -> JValue {
    let builtin: Vec<JValue> = builtin_boxes(inputs.kiwix, inputs.offered)
        .into_iter()
        .cloned()
        .collect();
    let strs =
        |items: &[&str]| JValue::Arr(items.iter().map(|s| JValue::Str((*s).into())).collect());
    JValue::obj([
        ("builtin", JValue::Arr(builtin)),
        ("defaults", strs(&[CORE])),
        ("connectorBoxes", strs(&CONNECTORS)),
        ("harnessEnabled", JValue::Bool(inputs.harness_enabled)),
        ("hasRepositories", JValue::Bool(inputs.has_repositories)),
        (
            "prefill",
            JValue::obj([
                ("targetMs", JValue::Num(PREFILL_TARGET_MS)),
                ("models", JValue::Obj(Vec::new())),
            ]),
        ),
    ])
}

/// kiwix.cjs createKiwixTools's check: `new URL(KIWIX_URL)` is http(s), without user, password or query.
pub fn kiwix_url_ok(raw: &str) -> bool {
    match url::Url::parse(raw) {
        Ok(u) => {
            matches!(u.scheme(), "http" | "https")
                && u.username().is_empty()
                && u.password().is_none()
                && u.query().is_none_or(str::is_empty)
        }
        Err(_) => false,
    }
}

/// features.cjs `selected(name).value`: the value core reads once at its start for a construction flag
/// (`featureConstruction.kiwix` = `state.get('kiwix').boot`): the env override, else the typed admin
/// setting (or its declared legacy row), else the default. Availability does not enter it. `None`: the
/// setting could not be read (core would not start then).
fn selected_value(app: &App, feature: server_features::Feature) -> Option<bool> {
    let env = server_features::Feature::ALL
        .iter()
        .position(|f| *f == feature)
        .and_then(|i| app.config.feature_context_env.get(i).copied().flatten());
    let stored = match env {
        Some(_) => None,
        None => app
            .writes
            .writer()
            .ok()?
            .read(|r| server_account::feature_context::startup::selected(r, feature))
            .ok()?,
    };
    let text = stored.map(|on| if on { "true" } else { "false" });
    Some(
        server_features::evaluate_with_context(
            feature,
            env,
            text,
            server_features::Availability::Unknown,
            None,
        )
        .value,
    )
}

/// core's own `kiwix` construction value, as core registered it at its start (the feature context's
/// boot facts, `restart[1]`; crates/server-account features.rs reads it the same way), with the
/// controller it was read from. `None` while no registration can be read.
fn registered_kiwix(
    app: &App,
    controller: &Arc<server_account::feature_context::Controller>,
) -> Option<bool> {
    let view = app
        .writes
        .writer()
        .ok()?
        .read(|r| controller.view(r))
        .ok()?;
    view.facts.restart.get(1).copied()
}

/// Whether the Offline Wikipedia box exists here: the `kiwix` construction value and a `KIWIX_URL`
/// createKiwixTools accepts.
/// - With a feature context (core registers with this process): core's registered value; while no
///   registration can be read (before core's first one, a lease that expired or was released, a
///   settings edit before core's next renewal) the last value read from this controller; with none
///   read yet, not ready (`None`), so a setting changed since core's start never shows early.
/// - Without one (no core registers here): the setting's selected value.
fn kiwix_box(app: &App) -> Option<bool> {
    // The last registered value, per controller (one per App).
    static LAST: std::sync::Mutex<Option<(usize, bool)>> = std::sync::Mutex::new(None);
    let url = std::env::var("KIWIX_URL").unwrap_or_default();
    if url.is_empty() || !kiwix_url_ok(&url) {
        return Some(false);
    }
    let Some(layer) = app.feature_context.as_ref() else {
        return selected_value(app, server_features::Feature::Kiwix);
    };
    let controller = layer.controller();
    let key = Arc::as_ptr(&controller) as usize;
    // A front without Node (noevia#2986): no core ever registers its start value, and the front's own
    // registration is late (its grace) or idle (Playwright present). Its own start value, latched at
    // boot, stands in until a registration can be read.
    let registered = with_start_value(
        registered_kiwix(app, &controller),
        app.config.front_only,
        START_KIWIX.get().copied().flatten(),
    );
    let Ok(mut last) = LAST.lock() else {
        return registered;
    };
    let (value, kept) = settle_kiwix(registered, *last, key);
    *last = kept;
    value
}

/// The `kiwix` construction value of this front's own start (selected at boot), `front_only` only.
static START_KIWIX: OnceLock<Option<bool>> = OnceLock::new();

/// Latches the front's own `kiwix` start value, once, at boot (a front that runs without Node;
/// anywhere else nothing happens). `None` when the setting cannot be read (then, as before, not ready).
pub fn latch_start_values(app: &App) {
    if app.config.front_only {
        let _ = START_KIWIX.set(selected_value(app, server_features::Feature::Kiwix));
    }
}

/// A registered value stands; without one, a front without Node uses its own start value.
fn with_start_value(
    registered: Option<bool>,
    front_only: bool,
    start: Option<bool>,
) -> Option<bool> {
    registered.or(if front_only { start } else { None })
}

/// The last registered kiwix value and the controller it was read from.
type LastKiwix = Option<(usize, bool)>;

/// [`kiwix_box`]'s rule over what was read (noevia#2667): core's registered value when it can be read
/// (kept as the controller's last), else the last one read from this controller, else not ready.
fn settle_kiwix(
    registered: Option<bool>,
    last: LastKiwix,
    key: usize,
) -> (Option<bool>, LastKiwix) {
    match registered {
        Some(v) => (Some(v), Some((key, v))),
        None => (last.filter(|(k, _)| *k == key).map(|(_, v)| v), last),
    }
}

/// The facts for this deployment now. `None` while MCP discovery is not configured here (the caller
/// then has no catalogue either), or while the `kiwix` value cannot be read (not ready: the caller
/// answers "being prepared"; a later build reads it again).
pub async fn facts(app: &Arc<App>) -> Option<Arc<JValue>> {
    let handle = crate::mcp_discovery_backend::handle(app)?.clone();
    let app = Arc::clone(app);
    tokio::task::spawn_blocking(move || {
        // CODE_REPOS read once, as core's code service parses it once at its start.
        static REPOS: OnceLock<bool> = OnceLock::new();
        let kiwix = kiwix_box(&app)?;
        let has_repositories = *REPOS
            .get_or_init(|| !code_harness::service::parse_repos(&app.config.code.repos).is_empty());
        let harness_enabled =
            crate::code_routes::feature(&app, server_features::Feature::CodeHarness);
        Some(Arc::new(build(&Inputs {
            kiwix,
            offered: &|id| handle.offered(id),
            harness_enabled,
            has_repositories,
        })))
    })
    .await
    .ok()
    .flatten()
    .inspect(|facts| {
        static SEEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if native() {
            if let Some(line) = first_build_line(&SEEN, facts) {
                eprintln!("{line}");
            }
        }
    })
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

    fn fixture() -> JValue {
        wtf16::parse(include_str!("../tests/fixtures/chat-facts-node.v1.json")).unwrap()
    }

    #[test]
    fn the_first_native_build_is_logged_once_with_counts_only() {
        let seen = std::sync::atomic::AtomicBool::new(false);
        let facts = build(&Inputs {
            kiwix: true,
            offered: &|_| true,
            harness_enabled: false,
            has_repositories: false,
        });
        let n = match facts.get("builtin") {
            JValue::Arr(b) => b.len(),
            _ => panic!("no builtin"),
        };
        assert!(n > 0);
        assert_eq!(
            first_build_line(&seen, &facts).as_deref(),
            Some(
                format!("chat_facts: native (NOEVIA_RUST_CHAT_FACTS=1) built, boxes={n}").as_str()
            )
        );
        assert_eq!(first_build_line(&seen, &facts), None);
        assert_eq!(first_build_line(&seen, &JValue::Obj(Vec::new())), None);
    }

    #[test]
    fn a_front_without_node_falls_back_to_its_own_start_value_only() {
        // A registration always wins; beside Node nothing replaces "not ready".
        assert_eq!(with_start_value(Some(false), true, Some(true)), Some(false));
        assert_eq!(with_start_value(None, false, Some(true)), None);
        assert_eq!(with_start_value(None, true, Some(true)), Some(true));
        assert_eq!(with_start_value(None, true, Some(false)), Some(false));
        // Setting unreadable at boot: still not ready.
        assert_eq!(with_start_value(None, true, None), None);
    }

    fn units(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    /// Every recorded configuration: the facts core's buildFacts published, built here from the same
    /// inputs (the kiwix box's existence decided by the recorded feature and URL as core decides it).
    #[test]
    fn replays_core_facts() {
        let doc = fixture();
        let JValue::Arr(cases) = doc.get("cases") else {
            panic!("no cases")
        };
        assert!(cases.len() >= 12);
        for case in cases {
            let name = case.get("name").as_str().unwrap();
            let enabled = case
                .get("enabled")
                .as_str()
                .and_then(|e| mcp_servers::parse_toolboxes(Some(&units(e))));
            let offered = |id: &str| mcp_servers::toolbox_offered(enabled.as_deref(), &units(id));
            let url = case.get("kiwixUrl").as_str().unwrap_or_default();
            let kiwix =
                case.get("kiwix").as_bool().unwrap() && !url.is_empty() && kiwix_url_ok(url);
            let got = build(&Inputs {
                kiwix,
                offered: &offered,
                harness_enabled: case.get("harness").as_bool().unwrap(),
                has_repositories: case.get("repos").as_bool().unwrap(),
            });
            assert_eq!(
                wtf16::stringify(&got).unwrap(),
                wtf16::stringify(case.get("facts")).unwrap(),
                "{name}"
            );
        }
    }

    /// The contract file is what the recorder wrote: core's three boxes, in order.
    #[test]
    fn contract_boxes_are_cores() {
        let ids: Vec<&str> = boxes()
            .iter()
            .map(|b| b.get("id").as_str().unwrap())
            .collect();
        assert_eq!(ids, ["core", "offline-wikipedia", "gdrive"]);
        let doc = fixture();
        let JValue::Arr(cases) = doc.get("cases") else {
            panic!("no cases")
        };
        let all = cases
            .iter()
            .find(|c| c.get("name").as_str() == Some("kiwix-on"))
            .unwrap();
        assert_eq!(
            wtf16::stringify(&JValue::Arr(boxes().to_vec())).unwrap(),
            wtf16::stringify(all.get("facts").get("builtin")).unwrap()
        );
    }

    /// noevia#2667: a store that cannot be read answers not ready until a value was read, keeps the last
    /// one read from the same controller afterwards, and a later read takes over.
    #[test]
    fn the_kiwix_value_is_not_ready_until_read_then_kept_per_controller() {
        let (none, none_kept) = settle_kiwix(None, None, 1);
        assert_eq!(
            (none, none_kept),
            (None, None),
            "unreadable, nothing read yet: not ready"
        );
        let (v, kept) = settle_kiwix(Some(true), none_kept, 1);
        assert_eq!(
            (v, kept),
            (Some(true), Some((1, true))),
            "a later build reads it"
        );
        assert_eq!(
            settle_kiwix(None, kept, 1),
            (Some(true), kept),
            "unreadable again: the last one"
        );
        assert_eq!(
            settle_kiwix(None, kept, 2),
            (None, kept),
            "another controller: not ready"
        );
        assert_eq!(
            settle_kiwix(Some(false), kept, 1),
            (Some(false), Some((1, false))),
            "a changed registration takes over"
        );
    }

    /// createKiwixTools's URL check.
    #[test]
    fn kiwix_url_check() {
        for ok in [
            "http://qa-kiwix.invalid",
            "https://qa-kiwix.invalid:8443/wiki/",
            "http://10.0.0.5:8080?",
        ] {
            assert!(kiwix_url_ok(ok), "{ok}");
        }
        for bad in [
            "",
            "qa-kiwix.invalid",
            "ftp://qa-kiwix.invalid",
            "http://user@qa-kiwix.invalid",
            "http://user:pw@qa-kiwix.invalid",
            "http://qa-kiwix.invalid/?x=1",
            "file:///srv/kiwix",
        ] {
            assert!(!kiwix_url_ok(bad), "{bad}");
        }
    }
}
