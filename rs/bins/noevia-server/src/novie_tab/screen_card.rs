//! View-only screen card line (`GET /api/novie-tab/screen-card`, WebSocket) for `hub/lanes/novie/SCREEN-CARD.md`.
//!
//! Opens only while her door answers `unlocked: true` and `"screen":{"shown":true}` (for `own` when `?task=<uuid>` is
//! given, and then only when `own_has` names `screen_card`; without `own`, only outside his tasks). Re-checks the door
//! at least every second and cuts the line the moment `shown` is absent, unreadable, or late (fail closed). Rejects
//! keys, pointer, and clipboard from the page via `screen_view::show_card`. Every refusal is an empty `404`; every
//! ending closes with normal code `1000` and an empty reason. Zero log lines, times, or counts are kept or printed.

use super::door::{self, Ask, Event, Pass, ScreenCard};
use super::{is_uuid, only, pass_of, tasks, Him, Settings};
use crate::{egress, novie_screen, workspace_proxy, App};
use axum::body::Body;
use axum::http::{header, HeaderValue, Request, Response, StatusCode};
use screen_view::{Pace, Why};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, Semaphore};
use tokio::time::timeout;

/// Sub-path under `/api/novie-tab`.
pub const PATH: &str = "/screen-card";
/// Capability name the door includes in `own_has` when task-scoped screen cards are supported.
pub const OWN_HAS: &str = "screen_card";

/// How often an open card re-asks the door (twice per second so each check stays well within 1 s).
pub const POLL_EVERY: Duration = Duration::from_millis(500);
/// Hard deadline for a single door check and for the gap since the last confirmed `shown: true`.
pub const LATE_AFTER: Duration = Duration::from_millis(1000);

const MAX_VIEWERS: usize = 3;
const CONNECT_SIGN_IN: Duration = Duration::from_secs(10);
const LONGEST: Duration = Duration::from_secs(60 * 60);
const CUT_CHANNEL: usize = 32;

/// In-memory coordination for open screen card lines: concurrency cap and immediate cut on lock / sign-out.
pub struct Cuts {
    viewers: Arc<Semaphore>,
    revoked: broadcast::Sender<[u8; 32]>,
}

impl Default for Cuts {
    fn default() -> Self {
        Self::new()
    }
}

impl Cuts {
    pub fn new() -> Self {
        let (revoked, _) = broadcast::channel(CUT_CHANNEL);
        Cuts {
            viewers: Arc::new(Semaphore::new(MAX_VIEWERS)),
            revoked,
        }
    }

    /// Immediately ends any open card line belonging to `pass`. Stores nothing; only sends a one-way digest once.
    pub fn cut(&self, pass: &Pass) {
        let _ = self.revoked.send(pass_digest(pass));
    }

    fn subscribe(&self) -> broadcast::Receiver<[u8; 32]> {
        self.revoked.subscribe()
    }
}

fn pass_digest(pass: &Pass) -> [u8; 32] {
    let mut out = [0u8; 32];
    out.copy_from_slice(&Sha256::digest(pass.secret().as_bytes()));
    out
}

/// Strictly empty query (`Ok(None)`) or exactly `task=<uuid>` (`Ok(Some(id))`).
pub(super) fn parse_task(query: &str) -> Result<Option<String>, ()> {
    if query.is_empty() {
        return Ok(None);
    }
    let mut pairs = url::form_urlencoded::parse(query.as_bytes());
    match (pairs.next(), pairs.next()) {
        (Some((k, v)), None) if k == "task" && is_uuid(&v) => Ok(Some(v.into_owned())),
        _ => Err(()),
    }
}

fn not_found() -> Response<Body> {
    let mut res = Response::new(Body::empty());
    *res.status_mut() = StatusCode::NOT_FOUND;
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

/// Whether `own_has` names `screen_card`.
pub(super) fn has_card_cap(own_has: Option<&[String]>) -> bool {
    own_has.is_some_and(|all| all.iter().any(|one| one == OWN_HAS))
}

/// Evaluates a door `State` event for whether the card may be shown right now (fail closed).
pub(super) fn state_allows_card(event: Event, scoped: bool) -> bool {
    match event {
        Event::State {
            unlocked: true,
            screen,
            own_has,
            ..
        } => {
            screen.is_some_and(ScreenCard::is_shown)
                && (!scoped || has_card_cap(own_has.as_deref()))
        }
        _ => false,
    }
}

/// Asks her door right now whether the screen card is shown (with `own` iff `Some`). Bounded by `wait`; fails closed.
pub(super) async fn check_shown(
    settings: &Settings,
    pass: &Pass,
    own: Option<&str>,
    wait: Duration,
) -> bool {
    let fields = match own {
        Some(own) => json!({"pass": pass.secret(), "own": own}),
        None => json!({"pass": pass.secret()}),
    };
    let ask = Ask::new("status", fields);
    let Ok(events) = door::once_within(settings, ask, wait).await else {
        return false;
    };
    let Ok(event) = only(events) else {
        return false;
    };
    state_allows_card(event, own.is_some())
}

/// Wait until our own pass digest is revoked, the channel closes, or it lags (returns `true` if lagged so caller re-checks).
async fn wait_revocation(revoked: &mut broadcast::Receiver<[u8; 32]>, mine: [u8; 32]) -> bool {
    loop {
        match revoked.recv().await {
            Ok(d) if d == mine => return false,
            Ok(_) => continue,
            Err(broadcast::error::RecvError::Lagged(_)) => return true,
            Err(broadcast::error::RecvError::Closed) => return false,
        }
    }
}

/// Wait until the card must end (lock, sign-out, lost session, door stops saying `shown`, late answer, or 1 h max).
pub(super) async fn until_over<F, Fut, C, CFut>(
    mut revoked: broadcast::Receiver<[u8; 32]>,
    mine: [u8; 32],
    poll_every: Duration,
    late_after: Duration,
    mut session_ok: C,
    mut door_ok: F,
) where
    C: FnMut() -> CFut,
    CFut: std::future::Future<Output = bool>,
    F: FnMut(Duration) -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let watching = async {
        let mut last_ok = Instant::now();
        loop {
            let next_poll = last_ok + poll_every;
            let deadline = last_ok + late_after;
            tokio::select! {
                biased;
                () = tokio::time::sleep_until(deadline.into()) => return,
                lagged = wait_revocation(&mut revoked, mine) => {
                    if !lagged {
                        return;
                    }
                }
                () = tokio::time::sleep_until(next_poll.into()) => {}
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return;
            }
            let ok_now = tokio::select! {
                biased;
                () = tokio::time::sleep_until(deadline.into()) => false,
                lagged = wait_revocation(&mut revoked, mine) => {
                    if !lagged {
                        return;
                    }
                    // Lagged mid-poll: fail closed rather than trust a possibly stale answer.
                    false
                }
                got = async {
                    if !session_ok().await {
                        return false;
                    }
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return false;
                    }
                    door_ok(left).await
                } => got,
            };
            if !ok_now {
                return;
            }
            last_ok = Instant::now();
        }
    };
    let _ = timeout(LONGEST, watching).await;
}

/// Handles `GET /api/novie-tab/screen-card[?task=<uuid>]`. Never writes a log line.
pub(super) async fn serve(
    app: &Arc<App>,
    settings: &Settings,
    him: &Him,
    creds: &server_auth::Creds,
    tasks: Option<&Arc<tasks::Tasks>>,
    mut req: Request<Body>,
) -> Response<Body> {
    let Some(screen_cfg) = app.config.novie_screen.clone() else {
        return not_found();
    };
    if !screen_cfg.is_for(&settings.account) {
        return not_found();
    }
    if !workspace_proxy::is_ws_handshake(req.method(), req.headers()) {
        return not_found();
    }
    let Some(Ok(accept)) = req
        .headers()
        .get(header::SEC_WEBSOCKET_KEY)
        .map(|k| screen_view::accept_key(k.as_bytes()))
        .map(HeaderValue::try_from)
    else {
        return not_found();
    };
    let Ok(task_id) = parse_task(req.uri().query().unwrap_or_default()) else {
        return not_found();
    };
    let Some(pass) = pass_of(creds, him) else {
        return not_found();
    };
    if !novie_screen::may_watch(app, creds).await {
        return not_found();
    }
    let own = match task_id {
        Some(id) => {
            let Some(tasks) = tasks else {
                return not_found();
            };
            let Some(own) = tasks.own_of(&settings.account, &id).await else {
                return not_found();
            };
            Some(own)
        }
        None => None,
    };
    let Ok(permit) = Arc::clone(&settings.screen_card.viewers).try_acquire_owned() else {
        return not_found();
    };
    // Subscribe BEFORE checking the door so a concurrent lock/sign-out can never slip past.
    let mut revoked = settings.screen_card.subscribe();
    let mine = pass_digest(&pass);
    if !check_shown(settings, &pass, own.as_deref(), LATE_AFTER).await {
        return not_found();
    }
    // Check if a revocation arrived while we awaited the door.
    loop {
        match revoked.try_recv() {
            Ok(d) if d == mine => return not_found(),
            Ok(_) => continue,
            Err(broadcast::error::TryRecvError::Lagged(_)) => return not_found(),
            Err(broadcast::error::TryRecvError::Empty) => break,
            Err(broadcast::error::TryRecvError::Closed) => return not_found(),
        }
    }

    let page = hyper::upgrade::on(&mut req);
    let app = Arc::clone(app);
    let settings = settings.clone();
    let creds = creds.clone();
    egress::spawn_in_context(async move {
        let _permit = permit;
        let Ok(page) = page.await else { return };
        let page = screen_view::page_socket(hyper_util::rt::TokioIo::new(page)).await;
        let stop_app = Arc::clone(&app);
        let stop_settings = settings.clone();
        let stop_creds = creds.clone();
        let stop_pass = pass.clone();
        let stop_own = own.clone();
        let stop = async move {
            until_over(
                revoked,
                mine,
                POLL_EVERY,
                LATE_AFTER,
                || novie_screen::may_watch(&stop_app, &stop_creds),
                |wait| check_shown(&stop_settings, &stop_pass, stop_own.as_deref(), wait),
            )
            .await;
            Why::Ended
        };
        tokio::pin!(stop);
        let screen = tokio::select! {
            biased;
            _ = &mut stop => {
                screen_view::close_quiet(page).await;
                return;
            }
            got = timeout(CONNECT_SIGN_IN, novie_screen::sign_in(&screen_cfg)) => match got {
                Ok(Ok(screen)) => screen,
                _ => {
                    screen_view::close_quiet(page).await;
                    return;
                }
            }
        };
        let _ = screen_view::show_card(screen, page, Pace::default(), stop).await;
    });

    let mut out = Response::new(Body::empty());
    *out.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
    let h = out.headers_mut();
    h.insert(header::SEC_WEBSOCKET_ACCEPT, accept);
    h.insert(header::CONNECTION, HeaderValue::from_static("upgrade"));
    h.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    out
}
