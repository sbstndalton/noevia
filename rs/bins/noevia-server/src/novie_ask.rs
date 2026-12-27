//! Novie asks a bigger model (off unless `NOEVIA_NOVIE_ASK=1` and `NOEVIA_NOVIE_DOOR=1`).
//!
//! - **Her side** (private TLS door listener, `/api/novie/v1/ask` and `/api/novie/v1/ask/{id}`):
//!   runs with the door's own `CredentialScope::ServiceToken { token_id }` (NOT `Unbound`), so
//!   her separate Diary token does not blanket-refuse, while the account's Diary mark, the door
//!   token's own mark, and the server's per-chat record (`chat_record::chats_never_read_diary`)
//!   all fail closed before any provider is contacted.
//! - **His side** (public listener, browser session, admin, same account, same-origin/CSRF):
//!   `/api/novie-door/ask`, `/api/novie-door/asks`, `/api/novie-door/asks/{id}`,
//!   `/api/novie-door/asks/{id}/stop`.
//!
//! First version: his sign-ins only (no paid keys, no price table). Fixed hourly/daily caps and
//! check 4 ("his answer is running right now") fell away on Dec 25; in their place: one question
//! at a time, his turns first (cancel hers with `ask_gave_way`), pause at provider limit or after
//! 3 failures in a row, per-model switch (off by default, audited), list and Stop button.

pub mod provider;
pub mod store;
pub mod types;

use crate::egress::{self, CredentialScope, EgressContext};
use crate::hermes_diary_bridge::{chats_never_read_diary, LineageHeader};
use crate::{identity, reply, App};
use axum::body::Body;
use axum::http::{header, HeaderValue, Response, StatusCode};
use provider::{CancelTarget, Outcome, Readiness};
use serde_json::{json, Value};
use server_auth::secrets::SecretKeys;
use server_projects::door_files::{self, Row};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::{oneshot, watch, Notify};
use types::{
    check_turn_and_way, is_ask_id, parse_ask_body, AskEndError, AskProviderId, AskRefusal,
    AskRequest, TurnKind, DEFAULT_PAUSE_S, FAILURES_TO_PAUSE, FETCH_WINDOW_S, POLL_WAIT_SECS,
    QUESTION_TIMEOUT_SECS,
};

/// `1` turns ask-bigger on (requires `NOEVIA_NOVIE_DOOR=1`); unset, empty or `0` is off.
pub const ENABLE_ENV: &str = "NOEVIA_NOVIE_ASK";

/// Door paths (under `/api/novie/v1`).
pub const HER_ASK: &str = "/api/novie/v1/ask";
pub const HER_ASK_PREFIX: &str = "/api/novie/v1/ask/";

/// Admin page paths (under `/api/novie-door`).
pub const PAGE_ASK: &str = "/api/novie-door/ask";
pub const PAGE_ASK_KEY: &str = "/api/novie-door/ask/key";
pub const PAGE_ASKS: &str = "/api/novie-door/asks";
pub const PAGE_ASKS_PREFIX: &str = "/api/novie-door/asks/";

/// Max wait when an owner turn preempts a running question.
const PREEMPT_WAIT: Duration = Duration::from_secs(5);
const PAGE_SIZE: usize = 50;

/// Settings read from environment at startup.
#[derive(Clone)]
pub struct Settings {
    pub live: Arc<Live>,
    previous_key_env: Option<zeroize::Zeroizing<String>>,
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("novie_ask::Settings(..)")
    }
}

impl Settings {
    /// `Ok(None)` when off. Fails startup on invalid value or if enabled without `NOEVIA_NOVIE_DOOR=1`.
    pub fn read(
        get: impl Fn(&str) -> Option<String>,
        door_enabled: bool,
    ) -> Result<Option<Settings>, String> {
        let val = get(ENABLE_ENV).unwrap_or_default();
        match val.trim() {
            "" | "0" => return Ok(None),
            "1" => {}
            _ => return Err(format!("{ENABLE_ENV}: expected 0, 1 or empty")),
        }
        if !door_enabled {
            return Err(format!("{ENABLE_ENV}=1 requires NOEVIA_NOVIE_DOOR=1"));
        }
        let previous_key_env = get("SECRETS_KEY_PREVIOUS")
            .filter(|v| !v.is_empty())
            .map(zeroize::Zeroizing::new);
        Ok(Some(Settings {
            live: Arc::new(Live::new()),
            previous_key_env,
        }))
    }
}

/// Callback type for made-up providers in tests.
pub type FakeFn = Arc<dyn Fn(AskProviderId, Option<String>, String) -> FakePlan + Send + Sync>;

/// Scripted behavior returned by a fake provider in tests.
pub struct FakePlan {
    pub readiness: Readiness,
    pub delay: Duration,
    pub outcome: Outcome,
    pub on_cancel: Option<Arc<Notify>>,
}

struct RunningAsk {
    id: String,
    provider: AskProviderId,
    at: i64,
    turn: TurnKind,
    cancel: Arc<Notify>,
    target: Arc<Mutex<Option<CancelTarget>>>,
    ended_reason: Arc<Mutex<Option<AskEndError>>>,
    finished_tx: watch::Sender<bool>,
    finished_rx: watch::Receiver<bool>,
}

pub struct Live {
    keys: OnceLock<Arc<SecretKeys>>,
    file_lock: Mutex<()>,
    running: Mutex<Option<RunningAsk>>,
    /// Once `novie-ask-count.json` has been created or observed, a missing file fails closed.
    counts_expected: AtomicBool,
    /// Number of owner CLI turns currently running (preempts her questions).
    owner_turns: AtomicUsize,
    /// Number of live `novie_tab` answers currently running for him.
    his_novie_turns: AtomicUsize,
    recovered: AtomicBool,
    fake: Mutex<Option<FakeFn>>,
    /// Recorded questions passed to the fake provider (for byte-for-byte assertions in tests).
    fake_seen: Mutex<Vec<(AskProviderId, String)>>,
    fake_readiness: Mutex<Option<Readiness>>,
}

impl Live {
    fn new() -> Self {
        let (finished_tx, finished_rx) = watch::channel(true);
        let _ = (finished_tx, finished_rx);
        Self {
            keys: OnceLock::new(),
            file_lock: Mutex::new(()),
            running: Mutex::new(None),
            counts_expected: AtomicBool::new(false),
            owner_turns: AtomicUsize::new(0),
            his_novie_turns: AtomicUsize::new(0),
            recovered: AtomicBool::new(false),
            fake: Mutex::new(None),
            fake_seen: Mutex::new(Vec::new()),
            fake_readiness: Mutex::new(None),
        }
    }

    fn keys(&self, app: &App) -> Option<Arc<SecretKeys>> {
        if let Some(k) = self.keys.get() {
            return Some(Arc::clone(k));
        }
        let data_dir = app.config.data_dir.as_deref()?;
        let prev = app
            .config
            .novie_ask
            .as_ref()
            .and_then(|s| s.previous_key_env.as_deref().map(String::as_str));
        let loaded = server_auth::secrets::load_existing(data_dir, prev).ok()?;
        Some(Arc::clone(self.keys.get_or_init(|| Arc::new(loaded))))
    }

    fn lock_files(&self) -> std::sync::MutexGuard<'_, ()> {
        self.file_lock.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_running(&self) -> std::sync::MutexGuard<'_, Option<RunningAsk>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn allow_missing_counts(&self, user_dir: &Path) -> bool {
        if user_dir.join("novie-ask-count.json").exists() {
            self.counts_expected.store(true, Ordering::SeqCst);
            return false;
        }
        !self.counts_expected.load(Ordering::SeqCst)
    }

    fn recover_once(&self, app: &App, user_dir: &Path, account: &str) {
        if self.recovered.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Some(keys) = self.keys(app) {
            store::recover_running(user_dir, account, &keys);
        }
    }

    /// Cancels the currently running question if `turn_filter` is `None` or matches its `turn`.
    /// Returns `(cancel_target, finished_rx)` when a running question was signalled.
    fn signal_cancel(
        &self,
        reason: AskEndError,
        turn_filter: Option<TurnKind>,
        id_filter: Option<&str>,
    ) -> Option<(Option<CancelTarget>, watch::Receiver<bool>)> {
        let guard = self.lock_running();
        let run = guard.as_ref()?;
        if let Some(want_turn) = turn_filter {
            if run.turn != want_turn {
                return None;
            }
        }
        if let Some(want_id) = id_filter {
            if run.id != want_id {
                return None;
            }
        }
        if let Ok(mut ended) = run.ended_reason.lock() {
            if ended.is_none() {
                *ended = Some(reason);
            }
        }
        let target = run.target.lock().ok().and_then(|t| t.clone());
        let rx = run.finished_rx.clone();
        run.cancel.notify_waiters();
        Some((target, rx))
    }
}

/// Guards an active owner CLI turn so `ask_busy` fires while his turn runs.
pub struct OwnerTurnGuard {
    live: Option<Arc<Live>>,
}

impl Drop for OwnerTurnGuard {
    fn drop(&mut self) {
        if let Some(live) = self.live.take() {
            live.owner_turns.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// Preempts any running Novie question before an owner CLI turn starts (`his` turns always first).
/// Cancels the question by its exact `turn_id` and waits briefly for it to finish.
pub async fn preempt_for_owner_turn(app: &App, _user_id: &str) -> OwnerTurnGuard {
    let Some(settings) = app.config.novie_ask.as_ref() else {
        return OwnerTurnGuard { live: None };
    };
    let live = Arc::clone(&settings.live);
    live.owner_turns.fetch_add(1, Ordering::SeqCst);
    let signal = live.signal_cancel(AskEndError::GaveWay, None, None);
    if let Some((Some(CancelTarget::Runner { cli, turn_id }), mut rx)) = signal {
        if let (Some(paths), Some(account)) = (
            app.config.cli_runner.as_ref(),
            app.config.novie_door.as_ref().map(|d| d.account()),
        ) {
            provider::cancel_runner_turn(paths, account, cli, turn_id).await;
        }
        let _ = tokio::time::timeout(PREEMPT_WAIT, async {
            while !*rx.borrow() {
                if rx.changed().await.is_err() {
                    break;
                }
            }
        })
        .await;
    } else if let Some((_, mut rx)) = signal {
        let _ = tokio::time::timeout(PREEMPT_WAIT, async {
            while !*rx.borrow() {
                if rx.changed().await.is_err() {
                    break;
                }
            }
        })
        .await;
    }
    OwnerTurnGuard { live: Some(live) }
}

/// Guards a live non-steer message from him on her page (`novie_tab.rs`).
/// When dropped (his turn ends or is stopped), cancels any running `turn: "his"` question (`ask_stopped`).
/// Does NOT cancel `turn: "own"` questions (Dec 25 rule).
pub struct HisNovieTurnGuard {
    app: Option<Arc<App>>,
}

impl Drop for HisNovieTurnGuard {
    fn drop(&mut self) {
        let Some(app) = self.app.take() else {
            return;
        };
        let Some(settings) = app.config.novie_ask.as_ref() else {
            return;
        };
        let live = Arc::clone(&settings.live);
        let prev = live.his_novie_turns.fetch_sub(1, Ordering::SeqCst);
        if prev == 1 {
            if let Some((Some(CancelTarget::Runner { cli, turn_id }), _)) =
                live.signal_cancel(AskEndError::Stopped, Some(TurnKind::His), None)
            {
                if let (Some(paths), Some(account)) = (
                    app.config.cli_runner.clone(),
                    app.config.novie_door.as_ref().map(|d| d.account().to_owned()),
                ) {
                    tokio::spawn(async move {
                        provider::cancel_runner_turn(&paths, &account, cli, turn_id).await;
                    });
                }
            }
        }
    }
}

pub fn begin_his_novie_turn(app: &Arc<App>) -> HisNovieTurnGuard {
    if let Some(settings) = app.config.novie_ask.as_ref() {
        settings.live.his_novie_turns.fetch_add(1, Ordering::SeqCst);
        return HisNovieTurnGuard {
            app: Some(Arc::clone(app)),
        };
    }
    HisNovieTurnGuard { app: None }
}

fn now_s() -> i64 {
    identity::now_ms() / 1000
}

fn user_dir(app: &App, account: &str) -> Option<PathBuf> {
    let data = app.config.data_dir.as_deref()?;
    server_projects::store::user_dir(data, account).ok()
}

fn log_ask(dir: &Path, result: &str, provider: Option<AskProviderId>, size: Option<usize>, diary: bool) {
    let row = Row {
        at: now_s(),
        kind: "ask".to_owned(),
        project: None,
        diary,
        result: result.to_owned(),
        provider: provider.map(|p| p.as_str().to_owned()),
        size,
    };
    let _ = door_files::note(dir, &row);
}

fn note_refusal_on_disk(live: &Live, dir: &Path, refusal: AskRefusal, now: i64) {
    let _g = live.lock_files();
    if let Ok(mut s) = store::load_settings(dir) {
        s.note_refusal(refusal.code(), now);
        let _ = store::save_settings(dir, &s);
    }
}

fn audit_switch(app: &App, account: &str, action: &str, detail: &Value) {
    if let Ok(writer) = app.writes.writer() {
        let _ = store::audit_event(&writer, account, action, detail);
    }
}

async fn readiness_for(app: &App, account: &str, provider: AskProviderId) -> Readiness {
    if let Some(settings) = app.config.novie_ask.as_ref() {
        if let Ok(r) = settings.live.fake_readiness.lock() {
            if let Some(forced) = *r {
                return forced;
            }
        }
        if settings.live.fake.lock().ok().is_some_and(|f| f.is_some()) {
            return Readiness::Ready;
        }
    }
    let Some(paths) = app.config.cli_runner.as_ref() else {
        return Readiness::Unavailable;
    };
    provider::runner_readiness(paths, account, provider).await
}

fn finish_ask_outcome(
    app: &App,
    live: &Live,
    dir: &Path,
    account: &str,
    keys: &SecretKeys,
    ask_id: &str,
    provider: AskProviderId,
    started_at: i64,
    started_instant: Instant,
    outcome: Outcome,
    cancelled_reason: Option<AskEndError>,
) {
    let now = now_s();
    let elapsed = started_instant.elapsed().as_secs_f64();
    let mut final_state = "failed".to_owned();
    let mut final_error: Option<String> = None;
    let mut final_say: Option<String> = None;
    let mut final_until: Option<i64> = None;
    let mut answer_text = String::new();
    let mut answer_cut = false;

    let effective = match (cancelled_reason, outcome) {
        (Some(reason), _) => Err(reason),
        (None, Outcome::Done { text, cut, warning_reset }) => {
            answer_text = text;
            answer_cut = cut;
            final_state = "done".to_owned();
            // Reset consecutive failures on success; pause if provider sent allowed_warning.
            let _g = live.lock_files();
            if let Ok(mut s) = store::load_settings(dir) {
                let p = s.provider_mut(provider);
                p.consecutive_failures = 0;
                if let Some(reset) = warning_reset {
                    let until = reset.max(now + 60);
                    p.paused_until = Some(until);
                    p.pause_why = "limit".to_owned();
                    let _ = store::save_settings(dir, &s);
                    audit_switch(
                        app,
                        account,
                        "novie_ask.pause",
                        &json!({"provider": provider.as_str(), "why": "limit", "until": until}),
                    );
                } else {
                    let _ = store::save_settings(dir, &s);
                }
            }
            Ok(())
        }
        (None, Outcome::Refused) => {
            let _g = live.lock_files();
            if let Ok(mut s) = store::load_settings(dir) {
                let p = s.provider_mut(provider);
                p.on = false;
                p.why = "refused".to_owned();
                p.switched_off_at = Some(now);
                p.paused_until = None;
                p.pause_why.clear();
                let _ = store::save_settings(dir, &s);
            }
            audit_switch(
                app,
                account,
                "novie_ask.auto_off",
                &json!({"provider": provider.as_str(), "on": false, "why": "refused"}),
            );
            Err(AskEndError::SwitchedOff)
        }
        (None, Outcome::SignedOut) => {
            let _g = live.lock_files();
            if let Ok(mut s) = store::load_settings(dir) {
                let p = s.provider_mut(provider);
                p.on = false;
                p.why = "signed_out".to_owned();
                p.switched_off_at = Some(now);
                p.paused_until = None;
                p.pause_why.clear();
                let _ = store::save_settings(dir, &s);
            }
            audit_switch(
                app,
                account,
                "novie_ask.auto_off",
                &json!({"provider": provider.as_str(), "on": false, "why": "signed_out"}),
            );
            Err(AskEndError::SwitchedOff)
        }
        (None, Outcome::Paused { until }) => {
            let until = until.filter(|&t| t > now).unwrap_or(now + DEFAULT_PAUSE_S);
            let _g = live.lock_files();
            if let Ok(mut s) = store::load_settings(dir) {
                let p = s.provider_mut(provider);
                p.paused_until = Some(until);
                p.pause_why = "limit".to_owned();
                let _ = store::save_settings(dir, &s);
            }
            audit_switch(
                app,
                account,
                "novie_ask.pause",
                &json!({"provider": provider.as_str(), "why": "limit", "until": until}),
            );
            Err(AskEndError::Paused(until))
        }
        (None, Outcome::Failed) => {
            let mut paused_at = None;
            {
                let _g = live.lock_files();
                if let Ok(mut s) = store::load_settings(dir) {
                    let p = s.provider_mut(provider);
                    p.consecutive_failures = p.consecutive_failures.saturating_add(1);
                    if p.consecutive_failures >= FAILURES_TO_PAUSE {
                        let until = now + DEFAULT_PAUSE_S;
                        p.paused_until = Some(until);
                        p.pause_why = "failures".to_owned();
                        p.consecutive_failures = 0;
                        paused_at = Some(until);
                    }
                    let _ = store::save_settings(dir, &s);
                }
            }
            if let Some(until) = paused_at {
                audit_switch(
                    app,
                    account,
                    "novie_ask.pause",
                    &json!({"provider": provider.as_str(), "why": "failures", "until": until}),
                );
                Err(AskEndError::Paused(until))
            } else {
                Err(AskEndError::Failed)
            }
        }
    };

    if let Err(err) = effective {
        final_state = err.list_state().to_owned();
        final_error = Some(err.code().to_owned());
        final_say = Some(err.say().to_owned());
        final_until = err.until();
    }

    if let Ok(Some(mut stored)) = store::load_ask(dir, account, keys, ask_id) {
        stored.state = final_state;
        stored.answer = answer_text;
        stored.cut = answer_cut;
        stored.error = final_error;
        stored.say = final_say;
        stored.until = final_until;
        stored.seconds = Some(elapsed);
        let _ = store::save_ask(dir, account, keys, &stored);
    }
    store::prune_asks(dir, account, keys, now, ask_id);
    let _ = started_at;
}

// ── her side (called from novie_door.rs under ServiceToken scope) ──

/// `GET /api/novie/v1/ask`: lists models currently switched on and ready (empty list = not switched on).
pub async fn her_get_list(app: &Arc<App>, account: &str) -> Result<Value, AskRefusal> {
    let Some(settings) = app.config.novie_ask.as_ref() else {
        return Err(AskRefusal::Unavailable);
    };
    let dir = user_dir(app, account).ok_or(AskRefusal::Unavailable)?;
    let stored = {
        let _g = settings.live.lock_files();
        store::load_settings(&dir).map_err(|_| AskRefusal::Unavailable)?
    };
    let now = now_s();
    let mut models = Vec::new();
    for id in AskProviderId::ALL {
        let p = stored.provider(id);
        let paused = p.paused_until.is_some_and(|u| u > now);
        if p.on && !paused {
            models.push(json!({"id": id.as_str(), "name": id.display_name()}));
        }
    }
    Ok(json!({"models": models, "left": {}}))
}

/// Checks 2..=10 on `POST /api/novie/v1/ask`, in exact plan order (Dec 25 updates applied).
/// Runs inside `CredentialScope::ServiceToken { token_id }` so the door's own token and the
/// account's Diary mark refuse while her separate Diary token does not.
pub async fn her_post_ask(
    app: &Arc<App>,
    account: &str,
    token_id: &str,
    body: &[u8],
) -> (StatusCode, Value) {
    let Some(ask_settings) = app.config.novie_ask.clone() else {
        return (AskRefusal::Unavailable.status(), AskRefusal::Unavailable.json_body());
    };
    let live = Arc::clone(&ask_settings.live);
    let Some(dir) = user_dir(app, account) else {
        return (AskRefusal::Unavailable.status(), AskRefusal::Unavailable.json_body());
    };
    live.recover_once(app, &dir, account);

    let now = now_s();
    let fail = |r: AskRefusal, provider: Option<AskProviderId>, size: Option<usize>| {
        let diary = matches!(r, AskRefusal::Diary | AskRefusal::DiaryAccount);
        log_ask(&dir, r.code(), provider, size, diary);
        note_refusal_on_disk(&live, &dir, r, now);
        (r.status(), r.json_body())
    };

    // Check 2: Body (exact 5 fields, no dup keys, UTF-8 byte cap, no NUL, not whitespace-only).
    let req: AskRequest = match parse_ask_body(body) {
        Ok(r) => r,
        Err(r) => return fail(r, None, Some(body.len())),
    };
    let q_size = Some(req.question.len());
    let provider_id = req.model;

    // Check 3: His switch for this model (and pause state).
    let p_cfg = {
        let _g = live.lock_files();
        match store::load_settings(&dir) {
            Ok(s) => s.provider(provider_id),
            Err(()) => return fail(AskRefusal::Unavailable, Some(provider_id), q_size),
        }
    };
    if !p_cfg.on {
        return fail(AskRefusal::Off, Some(provider_id), q_size);
    }
    if let Some(until) = p_cfg.paused_until.filter(|&u| u > now) {
        return fail(AskRefusal::Paused(until), Some(provider_id), q_size);
    }

    // Check 4 (Dec 25): Allowed (turn, way) pairs (`his`+`noevia` or `own`+`beat`).
    if let Err(r) = check_turn_and_way(req.turn, req.way) {
        return fail(r, Some(provider_id), q_size);
    }

    // Check 5: Every chat in the server's own record is clean (fail-closed -> `ask_diary`).
    if req.chats_unclear {
        return fail(AskRefusal::Diary, Some(provider_id), q_size);
    }
    let clean = {
        let (app, account, chats) = (Arc::clone(app), account.to_owned(), req.chats.clone());
        tokio::task::spawn_blocking(move || chats_never_read_diary(&app, &account, &chats))
            .await
            .unwrap_or(false)
    };
    if !clean {
        return fail(AskRefusal::Diary, Some(provider_id), q_size);
    }

    // Check 6: Account Diary mark and this door token's own mark (ServiceToken scope).
    let scope = CredentialScope::ServiceToken {
        token_id: token_id.to_owned(),
    };
    let tainted = app
        .egress_source
        .is_context_tainted_async(Some(account.to_owned()), scope.clone(), LineageHeader::Absent)
        .await;
    if tainted {
        return fail(AskRefusal::DiaryAccount, Some(provider_id), q_size);
    }

    // Check 7: Provider ready (signed in and pinned binary).
    if readiness_for(app, account, provider_id).await != Readiness::Ready {
        return fail(AskRefusal::NotReady, Some(provider_id), q_size);
    }

    // Check 8: One question at a time; no owner turn running.
    if live.owner_turns.load(Ordering::SeqCst) > 0 {
        return fail(AskRefusal::Busy, Some(provider_id), q_size);
    }
    let ask_id = match store::new_ask_id() {
        Ok(id) => id,
        Err(()) => return fail(AskRefusal::Unavailable, Some(provider_id), q_size),
    };
    let Some(keys) = live.keys(app) else {
        return fail(AskRefusal::Unavailable, Some(provider_id), q_size);
    };

    let cancel = Arc::new(Notify::new());
    let target = Arc::new(Mutex::new(None));
    let ended_reason = Arc::new(Mutex::new(None));
    let (finished_tx, finished_rx) = watch::channel(false);
    {
        let mut guard = live.lock_running();
        if guard.is_some() {
            return fail(AskRefusal::Busy, Some(provider_id), q_size);
        }
        *guard = Some(RunningAsk {
            id: ask_id.clone(),
            provider: provider_id,
            at: now,
            turn: req.turn,
            cancel: Arc::clone(&cancel),
            target: Arc::clone(&target),
            ended_reason: Arc::clone(&ended_reason),
            finished_tx: finished_tx.clone(),
            finished_rx: finished_rx.clone(),
        });
    }
    let release_slot = |live: &Live| {
        let mut guard = live.lock_running();
        if guard.as_ref().is_some_and(|r| r.id == ask_id) {
            let _ = finished_tx.send(true);
            *guard = None;
        }
    };

    // Check 9: Start time counted on disk BEFORE start (no fixed 6/h or 20/d cap since Dec 25).
    let counted = {
        let _g = live.lock_files();
        let allow_missing = live.allow_missing_counts(&dir);
        let res = store::record_start(&dir, now, allow_missing);
        if res.is_ok() {
            live.counts_expected.store(true, Ordering::SeqCst);
        }
        res
    };
    if counted.is_err() {
        release_slot(&live);
        return fail(AskRefusal::Unavailable, Some(provider_id), q_size);
    }

    // Check 10: Write sealed list entry, re-read checks 3, 5, and 6 at the last moment, then start.
    let model_label = p_cfg
        .model
        .clone()
        .unwrap_or_else(|| provider_id.display_name().to_owned());
    let initial = StoredAskAlias {
        id: ask_id.clone(),
        at: now,
        provider: provider_id.as_str().to_owned(),
        model: model_label,
        way: "signin".to_owned(),
        state: "running".to_owned(),
        question: req.question.clone(),
        answer: String::new(),
        cut: false,
        error: None,
        say: None,
        until: None,
        seconds: None,
        cents: None,
    };
    if store::save_ask(&dir, account, &keys, &initial).is_err() {
        release_slot(&live);
        return fail(AskRefusal::Unavailable, Some(provider_id), q_size);
    }

    // Last-moment re-check of 3 (switch + pause).
    let still_on = {
        let _g = live.lock_files();
        store::load_settings(&dir).ok().and_then(|s| {
            let p = s.provider(provider_id);
            if !p.on {
                Some(Err(AskRefusal::Off))
            } else if let Some(u) = p.paused_until.filter(|&u| u > now_s()) {
                Some(Err(AskRefusal::Paused(u)))
            } else {
                Some(Ok(()))
            }
        })
    };
    match still_on {
        Some(Ok(())) => {}
        Some(Err(r)) => {
            let _ = store::delete_ask(&dir, &ask_id);
            release_slot(&live);
            return fail(r, Some(provider_id), q_size);
        }
        None => {
            let _ = store::delete_ask(&dir, &ask_id);
            release_slot(&live);
            return fail(AskRefusal::Unavailable, Some(provider_id), q_size);
        }
    }

    // Last-moment re-check of 5 (chat record).
    let still_clean = {
        let (app, account, chats) = (Arc::clone(app), account.to_owned(), req.chats.clone());
        tokio::task::spawn_blocking(move || chats_never_read_diary(&app, &account, &chats))
            .await
            .unwrap_or(false)
    };
    if !still_clean {
        let _ = store::delete_ask(&dir, &ask_id);
        release_slot(&live);
        return fail(AskRefusal::Diary, Some(provider_id), q_size);
    }

    // Last-moment re-check of 6 (account + door token taint).
    let still_tainted = app
        .egress_source
        .is_context_tainted_async(Some(account.to_owned()), scope.clone(), LineageHeader::Absent)
        .await;
    if still_tainted {
        let _ = store::delete_ask(&dir, &ask_id);
        release_slot(&live);
        return fail(AskRefusal::DiaryAccount, Some(provider_id), q_size);
    }

    log_ask(&dir, "started", Some(provider_id), q_size, false);

    // Spawn the ask execution in the door token's EgressContext.
    let (app_bg, live_bg, dir_bg, account_bg, keys_bg) = (
        Arc::clone(app),
        Arc::clone(&live),
        dir.clone(),
        account.to_owned(),
        Arc::clone(&keys),
    );
    let ask_id_bg = ask_id.clone();
    let question_bg = req.question;
    let model_bg = p_cfg.model;
    let ctx = EgressContext::for_source_with_scope(
        Arc::clone(&app.egress_source),
        Some(account.to_owned()),
        scope,
        LineageHeader::Absent,
    );
    let started_instant = Instant::now();
    tokio::spawn(egress::scope_context(ctx, async move {
        let fake_fn = live_bg.fake.lock().ok().and_then(|g| g.clone());
        let (outcome, cancel_reason) = if let Some(fake) = fake_fn {
            if let Ok(mut seen) = live_bg.fake_seen.lock() {
                seen.push((provider_id, question_bg.clone()));
            }
            let plan = fake(provider_id, model_bg, question_bg);
            if let Ok(mut t) = target.lock() {
                *t = Some(CancelTarget::Fake);
            }
            let timeout = tokio::time::sleep(Duration::from_secs(QUESTION_TIMEOUT_SECS));
            tokio::select! {
                () = tokio::time::sleep(plan.delay) => (plan.outcome, None),
                () = cancel.notified() => {
                    if let Some(notify) = plan.on_cancel {
                        notify.notify_waiters();
                    }
                    let reason = ended_reason.lock().ok().and_then(|r| *r).unwrap_or(AskEndError::Stopped);
                    (Outcome::Failed, Some(reason))
                }
                () = timeout => {
                    if let Some(notify) = plan.on_cancel {
                        notify.notify_waiters();
                    }
                    (Outcome::Failed, Some(AskEndError::TooLong))
                }
            }
        } else if let Some(paths) = app_bg.config.cli_runner.clone() {
            let (started_tx, started_rx) = oneshot::channel();
            let target_bg = Arc::clone(&target);
            let run_fut = provider::run_runner_turn(
                &paths,
                &account_bg,
                provider_id,
                model_bg,
                question_bg,
                started_tx,
            );
            tokio::pin!(run_fut);
            let mut got_target: Option<CancelTarget> = None;
            let timeout = tokio::time::sleep(Duration::from_secs(QUESTION_TIMEOUT_SECS));
            tokio::pin!(timeout);
            tokio::pin!(started_rx);
            let (out, reason) = loop {
                tokio::select! {
                    started = &mut started_rx, if got_target.is_none() => {
                        if let Ok(Ok(t)) = started {
                            got_target = Some(t.clone());
                            if let Ok(mut slot) = target_bg.lock() {
                                *slot = Some(t);
                            }
                        }
                    }
                    out = &mut run_fut => {
                        let r = ended_reason.lock().ok().and_then(|r| *r);
                        break (out, r);
                    }
                    () = cancel.notified() => {
                        let r = ended_reason.lock().ok().and_then(|r| *r).unwrap_or(AskEndError::Stopped);
                        if let Some(CancelTarget::Runner { cli, turn_id }) = got_target.clone() {
                            provider::cancel_runner_turn(&paths, &account_bg, cli, turn_id).await;
                        }
                        break (Outcome::Failed, Some(r));
                    }
                    () = &mut timeout => {
                        if let Some(CancelTarget::Runner { cli, turn_id }) = got_target.clone() {
                            provider::cancel_runner_turn(&paths, &account_bg, cli, turn_id).await;
                        }
                        break (Outcome::Failed, Some(AskEndError::TooLong));
                    }
                }
            };
            (out, reason)
        } else {
            (Outcome::Failed, None)
        };

        finish_ask_outcome(
            &app_bg,
            &live_bg,
            &dir_bg,
            &account_bg,
            &keys_bg,
            &ask_id_bg,
            provider_id,
            now,
            started_instant,
            outcome,
            cancel_reason,
        );
        let mut guard = live_bg.lock_running();
        if guard.as_ref().is_some_and(|r| r.id == ask_id_bg) {
            let _ = finished_tx.send(true);
            *guard = None;
        }
    }));

    (
        StatusCode::ACCEPTED,
        json!({"id": ask_id, "state": "running"}),
    )
}

use store::StoredAsk as StoredAskAlias;

/// `GET /api/novie/v1/ask/{id}`: long-polls up to 20s; fetchable for 1 hour.
pub async fn her_get_one(app: &Arc<App>, account: &str, id: &str) -> (StatusCode, Value) {
    if !is_ask_id(id) {
        return (StatusCode::NOT_FOUND, json!({"error": "missing"}));
    }
    let Some(settings) = app.config.novie_ask.as_ref() else {
        return (StatusCode::NOT_FOUND, json!({"error": "missing"}));
    };
    let live = Arc::clone(&settings.live);
    let Some(dir) = user_dir(app, account) else {
        return (
            AskRefusal::Unavailable.status(),
            AskRefusal::Unavailable.json_body(),
        );
    };
    let Some(keys) = live.keys(app) else {
        return (
            AskRefusal::Unavailable.status(),
            AskRefusal::Unavailable.json_body(),
        );
    };

    // Wait up to POLL_WAIT_SECS if this id is currently running.
    let wait_rx = {
        let guard = live.lock_running();
        guard
            .as_ref()
            .filter(|r| r.id == id)
            .map(|r| r.finished_rx.clone())
    };
    if let Some(mut rx) = wait_rx {
        let _ = tokio::time::timeout(Duration::from_secs(POLL_WAIT_SECS), async {
            while !*rx.borrow() {
                if rx.changed().await.is_err() {
                    break;
                }
            }
        })
        .await;
    }

    let Ok(Some(ask)) = store::load_ask(&dir, account, &keys, id) else {
        return (StatusCode::NOT_FOUND, json!({"error": "missing"}));
    };
    if now_s().saturating_sub(ask.at) > FETCH_WINDOW_S {
        return (StatusCode::NOT_FOUND, json!({"error": "missing"}));
    }
    match ask.state.as_str() {
        "running" => (StatusCode::OK, json!({"id": ask.id, "state": "running"})),
        "done" => (
            StatusCode::OK,
            json!({
                "id": ask.id,
                "state": "done",
                "by": "foreign",
                "model": ask.model,
                "text": ask.answer,
                "cut": ask.cut,
            }),
        ),
        _ => {
            let mut body = json!({
                "id": ask.id,
                "state": "failed",
                "error": ask.error.unwrap_or_else(|| "ask_failed".to_owned()),
                "say": ask.say.unwrap_or_else(|| AskEndError::Failed.say().to_owned()),
            });
            if let (Some(u), Some(o)) = (ask.until, body.as_object_mut()) {
                o.insert("until".into(), json!(u));
            }
            (StatusCode::OK, body)
        }
    }
}

// ── his side (admin browser routes, wired through novie_door.rs) ──

/// Whether `path` belongs to the ask-bigger admin routes.
pub fn is_page_path(app: &App, path: &str) -> bool {
    if app.config.novie_ask.is_none() {
        return false;
    }
    matches!(path, PAGE_ASK | PAGE_ASK_KEY | PAGE_ASKS) || path.starts_with(PAGE_ASKS_PREFIX)
}

/// Serves his admin routes. Caller verified `novie_door::is_him` (browser session, admin, CSRF/origin).
pub async fn serve_page(app: &Arc<App>, req: axum::http::Request<Body>) -> Response<Body> {
    let (Some(settings), Some(door)) = (app.config.novie_ask.clone(), app.config.novie_door.as_ref())
    else {
        return reply::error(StatusCode::NOT_FOUND, "Not found", true);
    };
    let account = door.account().to_owned();
    let live = Arc::clone(&settings.live);
    let Some(dir) = user_dir(app, &account) else {
        return reply::error(StatusCode::SERVICE_UNAVAILABLE, "unavailable", true);
    };
    live.recover_once(app, &dir, &account);

    let (parts, body) = req.into_parts();
    let method = parts.method.as_str();
    let path = parts.uri.path();
    let query = parts.uri.query().unwrap_or("");

    match (method, path) {
        ("GET", PAGE_ASK) => match admin_state(app, &live, &dir, &account).await {
            Some(v) => reply::json(StatusCode::OK, &v, true),
            None => reply::error(StatusCode::SERVICE_UNAVAILABLE, "unavailable", true),
        },
        ("POST", PAGE_ASK) => {
            let Ok(bytes) = axum::body::to_bytes(body, 4096).await else {
                return reply::error(StatusCode::BAD_REQUEST, "bad request", true);
            };
            let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
                return reply::error(StatusCode::BAD_REQUEST, "bad json", true);
            };
            match apply_admin_change(app, &live, &dir, &account, &v).await {
                Ok(()) => match admin_state(app, &live, &dir, &account).await {
                    Some(st) => reply::json(StatusCode::OK, &st, true),
                    None => reply::error(StatusCode::SERVICE_UNAVAILABLE, "unavailable", true),
                },
                Err((status, code)) => reply::json(status, &json!({"error": code}), true),
            }
        }
        // First version: sign-ins only (no paid keys).
        ("PUT", PAGE_ASK_KEY) | ("DELETE", PAGE_ASK_KEY) => {
            reply::error(StatusCode::NOT_FOUND, "Not found", true)
        }
        ("GET", PAGE_ASKS) => {
            let Some(keys) = live.keys(app) else {
                return reply::error(StatusCode::SERVICE_UNAVAILABLE, "unavailable", true);
            };
            let before = query
                .split('&')
                .find_map(|kv| kv.strip_prefix("before="))
                .filter(|b| is_ask_id(b));
            let Ok(all) = store::list_asks(&dir, &account, &keys) else {
                return reply::error(StatusCode::SERVICE_UNAVAILABLE, "unavailable", true);
            };
            let start = match before {
                Some(id) => match all.iter().position(|a| a.id == id) {
                    Some(idx) => idx + 1,
                    None => all.len(),
                },
                None => 0,
            };
            let slice = all
                .get(start..all.len().min(start + PAGE_SIZE))
                .unwrap_or(&[]);
            let next = if start + PAGE_SIZE < all.len() {
                slice.last().map(|a| a.id.clone())
            } else {
                None
            };
            let asks: Vec<Value> = slice.iter().map(|a| a.to_admin_json(true)).collect();
            reply::json(StatusCode::OK, &json!({"asks": asks, "next": next}), true)
        }
        ("DELETE", PAGE_ASKS) => {
            // Stop running question first (leaving counters intact), then delete all sealed files.
            stop_running(app, &live, None).await;
            if store::delete_all_asks(&dir).is_err() {
                return reply::error(StatusCode::SERVICE_UNAVAILABLE, "unavailable", true);
            }
            let mut res = Response::new(Body::empty());
            *res.status_mut() = StatusCode::NO_CONTENT;
            reply::security_headers(res.headers_mut(), true);
            res
        }
        _ if path.starts_with(PAGE_ASKS_PREFIX) => {
            let Some(rest) = path.strip_prefix(PAGE_ASKS_PREFIX) else {
                return reply::error(StatusCode::NOT_FOUND, "Not found", true);
            };
            if let Some(id) = rest.strip_suffix("/stop") {
                if method != "POST" || !is_ask_id(id) {
                    return reply::error(StatusCode::NOT_FOUND, "Not found", true);
                }
                stop_running(app, &live, Some(id)).await;
                return reply::json(StatusCode::ACCEPTED, &json!({"stopped": true}), true);
            }
            if !is_ask_id(rest) {
                return reply::error(StatusCode::NOT_FOUND, "Not found", true);
            }
            match method {
                "GET" => {
                    let Some(keys) = live.keys(app) else {
                        return reply::error(StatusCode::SERVICE_UNAVAILABLE, "unavailable", true);
                    };
                    match store::load_ask(&dir, &account, &keys, rest) {
                        Ok(Some(ask)) => {
                            reply::json(StatusCode::OK, &ask.to_admin_json(false), true)
                        }
                        Ok(None) => reply::error(StatusCode::NOT_FOUND, "Not found", true),
                        Err(()) => {
                            reply::error(StatusCode::SERVICE_UNAVAILABLE, "unavailable", true)
                        }
                    }
                }
                "DELETE" => {
                    stop_running(app, &live, Some(rest)).await;
                    match store::delete_ask(&dir, rest) {
                        Ok(true) => {
                            let mut res = Response::new(Body::empty());
                            *res.status_mut() = StatusCode::NO_CONTENT;
                            reply::security_headers(res.headers_mut(), true);
                            res
                        }
                        Ok(false) => reply::error(StatusCode::NOT_FOUND, "Not found", true),
                        Err(()) => {
                            reply::error(StatusCode::SERVICE_UNAVAILABLE, "unavailable", true)
                        }
                    }
                }
                _ => reply::error(StatusCode::METHOD_NOT_ALLOWED, "method not allowed", true),
            }
        }
        _ => reply::error(StatusCode::METHOD_NOT_ALLOWED, "method not allowed", true),
    }
}

async fn stop_running(app: &App, live: &Live, id_filter: Option<&str>) {
    let signal = live.signal_cancel(AskEndError::Stopped, None, id_filter);
    if let Some((Some(CancelTarget::Runner { cli, turn_id }), mut rx)) = signal {
        if let (Some(paths), Some(account)) = (
            app.config.cli_runner.as_ref(),
            app.config.novie_door.as_ref().map(|d| d.account()),
        ) {
            provider::cancel_runner_turn(paths, account, cli, turn_id).await;
        }
        let _ = tokio::time::timeout(PREEMPT_WAIT, async {
            while !*rx.borrow() {
                if rx.changed().await.is_err() {
                    break;
                }
            }
        })
        .await;
    } else if let Some((_, mut rx)) = signal {
        let _ = tokio::time::timeout(PREEMPT_WAIT, async {
            while !*rx.borrow() {
                if rx.changed().await.is_err() {
                    break;
                }
            }
        })
        .await;
    }
}

async fn apply_admin_change(
    app: &App,
    live: &Live,
    dir: &Path,
    account: &str,
    v: &Value,
) -> Result<(), (StatusCode, &'static str)> {
    let obj = v.as_object().ok_or((StatusCode::BAD_REQUEST, "bad_body"))?;
    if obj.contains_key("limits") {
        // Fixed hourly/daily caps were removed on Dec 25; paid-key monthly limits are not in v1.
        return Err((StatusCode::BAD_REQUEST, "limits_removed"));
    }
    let provider_str = obj
        .get("provider")
        .and_then(Value::as_str)
        .ok_or((StatusCode::BAD_REQUEST, "bad_provider"))?;
    let provider =
        AskProviderId::parse(provider_str).ok_or((StatusCode::BAD_REQUEST, "bad_provider"))?;

    if let Some(on) = obj.get("on").and_then(Value::as_bool) {
        if obj.len() != 2 {
            return Err((StatusCode::BAD_REQUEST, "bad_body"));
        }
        if on {
            // Turning on creates the counter file on disk first.
            let _g = live.lock_files();
            store::ensure_counts_file(dir)
                .map_err(|_| (StatusCode::SERVICE_UNAVAILABLE, "unavailable"))?;
            live.counts_expected.store(true, Ordering::SeqCst);
            let mut s = store::load_settings(dir)
                .map_err(|_| (StatusCode::SERVICE_UNAVAILABLE, "unavailable"))?;
            let p = s.provider_mut(provider);
            p.on = true;
            p.why.clear();
            p.switched_off_at = None;
            p.paused_until = None;
            p.pause_why.clear();
            p.consecutive_failures = 0;
            store::save_settings(dir, &s)
                .map_err(|_| (StatusCode::SERVICE_UNAVAILABLE, "unavailable"))?;
        } else {
            // Turning off stops any running question on this provider immediately.
            let should_stop = live
                .lock_running()
                .as_ref()
                .is_some_and(|r| r.provider == provider);
            if should_stop {
                let signal = live.signal_cancel(AskEndError::Off, None, None);
                if let Some((Some(CancelTarget::Runner { cli, turn_id }), _)) = signal {
                    if let Some(paths) = app.config.cli_runner.as_ref() {
                        provider::cancel_runner_turn(paths, account, cli, turn_id).await;
                    }
                }
            }
            let _g = live.lock_files();
            let mut s = store::load_settings(dir)
                .map_err(|_| (StatusCode::SERVICE_UNAVAILABLE, "unavailable"))?;
            let p = s.provider_mut(provider);
            p.on = false;
            store::save_settings(dir, &s)
                .map_err(|_| (StatusCode::SERVICE_UNAVAILABLE, "unavailable"))?;
        }
        audit_switch(
            app,
            account,
            "novie_ask.switch",
            &json!({"provider": provider.as_str(), "on": on}),
        );
        return Ok(());
    }

    if let Some(way) = obj.get("way").and_then(Value::as_str) {
        if way != "signin" {
            return Err((StatusCode::BAD_REQUEST, "way_not_supported"));
        }
        let model = match obj.get("model") {
            None | Some(Value::Null) => None,
            Some(Value::String(m)) if !m.is_empty() && m.len() <= 80 => Some(m.clone()),
            _ => return Err((StatusCode::BAD_REQUEST, "bad_model")),
        };
        let _g = live.lock_files();
        let mut s = store::load_settings(dir)
            .map_err(|_| (StatusCode::SERVICE_UNAVAILABLE, "unavailable"))?;
        let p = s.provider_mut(provider);
        p.way = "signin".to_owned();
        p.model = model.clone();
        store::save_settings(dir, &s)
            .map_err(|_| (StatusCode::SERVICE_UNAVAILABLE, "unavailable"))?;
        audit_switch(
            app,
            account,
            "novie_ask.model",
            &json!({"provider": provider.as_str(), "way": "signin", "model": model}),
        );
        return Ok(());
    }

    Err((StatusCode::BAD_REQUEST, "bad_body"))
}

async fn admin_state(app: &App, live: &Live, dir: &Path, account: &str) -> Option<Value> {
    let now = now_s();
    let (settings, counts) = {
        let _g = live.lock_files();
        let s = store::load_settings(dir).ok()?;
        let c = store::load_counts(dir, live.allow_missing_counts(dir)).ok()?;
        (s, c)
    };
    let mut providers = Vec::with_capacity(AskProviderId::ALL.len());
    for id in AskProviderId::ALL {
        let p = settings.provider(id);
        let ready = readiness_for(app, account, id).await;
        let (state, why, at, until) = if !p.on && !p.why.is_empty() {
            ("switched_off", p.why.as_str(), p.switched_off_at, None)
        } else if let Some(u) = p.paused_until.filter(|&u| u > now) {
            ("paused", p.pause_why.as_str(), None, Some(u))
        } else {
            match ready {
                Readiness::Ready => ("ready", "", None, None),
                Readiness::NotSignedIn => ("not_signed_in", "", None, None),
                Readiness::WrongVersion => ("wrong_version", "", None, None),
                Readiness::Unavailable => ("unavailable", "", None, None),
            }
        };
        providers.push(json!({
            "id": id.as_str(),
            "name": id.display_name(),
            "on": p.on,
            "way": "signin",
            "ways": ["signin"],
            "model": p.model,
            "models": [],
            "state": state,
            "why": why,
            "at": at,
            "until": until,
            "hasKey": false,
        }));
    }
    let running = live.lock_running().as_ref().map(|r| {
        json!({
            "id": r.id,
            "provider": r.provider.as_str(),
            "at": r.at,
        })
    });
    Some(json!({
        "providers": providers,
        "limits": {"hour": 0, "day": 0, "monthCents": null},
        "used": counts.used_json(now),
        "running": running,
        "refusedToday": settings.refused_today_json(now),
    }))
}

/// Test hooks for end-to-end tests with made-up providers (never called in production).
#[doc(hidden)]
pub mod testing {
    use super::*;

    pub fn set_fake(app: &App, handler: FakeFn) {
        if let Some(s) = app.config.novie_ask.as_ref() {
            if let Ok(mut g) = s.live.fake.lock() {
                *g = Some(handler);
            }
        }
    }

    pub fn set_readiness(app: &App, readiness: Option<Readiness>) {
        if let Some(s) = app.config.novie_ask.as_ref() {
            if let Ok(mut g) = s.live.fake_readiness.lock() {
                *g = readiness;
            }
        }
    }

    pub fn fake_seen(app: &App) -> Vec<(AskProviderId, String)> {
        app.config
            .novie_ask
            .as_ref()
            .and_then(|s| s.live.fake_seen.lock().ok())
            .map(|v| v.clone())
            .unwrap_or_default()
    }

    pub fn clear_fake_seen(app: &App) {
        if let Some(s) = app.config.novie_ask.as_ref() {
            if let Ok(mut v) = s.live.fake_seen.lock() {
                v.clear();
            }
        }
    }
}

/// Inserts the cache-control header for ask responses sent directly over the door listener.
pub fn json_response(status: StatusCode, body: &Value) -> Response<http_body_util::Full<bytes::Bytes>> {
    let mut res = Response::new(http_body_util::Full::new(bytes::Bytes::from(body.to_string())));
    *res.status_mut() = status;
    let headers = res.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}
