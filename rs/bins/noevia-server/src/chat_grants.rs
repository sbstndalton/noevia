//! Chat executor slice 3 (`NOEVIA_RUST_CHAT_GRANTS=1`, strict, off by default): the chat-wide grant path of a
//! native turn in this process. Core's side of it was the grant bridge of rust-chat-native.cjs (`grantHandle`,
//! the handle table) and rust-approval-registry.cjs (`chatWideApproved`, `redeemChatGrant`, `revokeChatGrant`,
//! the revocation epochs and the pending-revoke records), all of which asked this front's registry over the
//! private store. Here the same steps run against [`crate::approval_registry::Registry`] directly:
//!
//! - **check** ([`Desk::check`]): no grant while a revoke of the chat is unconfirmed; room for one more handle
//!   (64 per account, 1024 in all, 5 minutes: [`crate::turn_fence::GrantHandles`], replayed against core by
//!   tests/turn_fence_oracle.rs); the revocation mark is read BEFORE the registry is asked for its single-use
//!   ticket, and a revoke since then refuses the answer. The handle (32 hex) binds account, chat, scope and
//!   exchange and names the ticket; it authorises nothing by itself.
//! - **redeem** ([`Desk::redeem`]): the ticket is redeemed once under the registry's lock (the one point where a
//!   write's use of a grant and every revoke of it are ordered). The answer is a [`DispatchFence`]: open only
//!   within the dispatch window measured from when the redeem was asked, while the chat was not revoked since
//!   the check's mark, the account had no project-wide revoke, no revoke is pending, and until it is retired.
//!   The executor asks it right before every outbound effect. noevia#3293: the window covers the redeem up to
//!   the call's dispatch ([`DispatchFence::dispatch`], asked as the runner hands the call to its executor), not
//!   the executor's own connect, token and read time before its write: once dispatched, the clock bound is
//!   [`DISPATCHED_MAX`] (the executor's own budgets end it sooner), while every revoke still closes it at once.
//! - **revoke** ([`Desk::revoke`]): recorded before anything is asked, so a check racing it is already denied;
//!   an unconfirmed revoke stays recorded, shadows every grant of that chat and is retried with a bounded
//!   backoff, one try at a time; a confirmation clears the record only if it covers its newest revoke; the
//!   record lapses once no grant it shadows could still be live.
//!
//! Memory only, as in core: a restart clears every handle, ticket and record, and a grant's binding names the
//! start it was given in. Nothing here logs an id, a binding, a ticket or a handle (noevia#3236 redeem/refusal
//! log lines carry only static path, outcome and reason labels).

use crate::approval_registry::{GrantUse, Registry, DISPATCH_WINDOW, GRANT_TTL};
use crate::turn_fence::GrantHandles;
use serde_json::Value;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::time::{Duration, Instant};

/// The switch (strict `^1$`; unset, empty or `0` off; anything else refuses the start).
pub const SWITCH: &str = "NOEVIA_RUST_CHAT_GRANTS";
/// Printed once at startup when the switch is on (no secrets).
pub const STARTUP_LOG: &str =
    "noevia-server: a native turn's chat-wide grants are checked, redeemed and revoked in this process (NOEVIA_RUST_CHAT_GRANTS=1)";
/// rust-approval-registry.cjs `REVOKE_RETRY`: the first retry and the longest gap between two.
pub const RETRY_FIRST: Duration = Duration::from_secs(1);
pub const RETRY_MAX: Duration = Duration::from_secs(60);
/// Unconfirmed revokes held at once. Past it every grant check is denied until the oldest could have lapsed
/// (fail closed: the card asks). noevia#3294: a record exists only while a revoke's confirmation fails
/// (core or a party unreachable) and lapses after the grant TTL, one per chat; a single front's accounts
/// would need thousands of distinct chats revoked within an hour of such an outage to reach it, so 4096
/// keeps the table small (a few hundred KiB at most) with a wide margin. Tested at the cap in
/// tests/chat_grants.rs.
pub const MAX_PENDING: usize = 4096;
/// noevia#3293: how long a dispatched fence ([`DispatchFence::dispatch`]) may stay open by the clock. The
/// executor's own deadlines (the Drive transfer budget, an MCP call's timeout) end a call well before it,
/// and the runner retires the fence when the executor returns; this only bounds a fence nobody retired.
pub const DISPATCHED_MAX: Duration = Duration::from_secs(300);

/// What a handle holds: the registry's ticket and what was read before it was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ticketed {
    ticket: String,
    /// The registry's revocation sequence before the check.
    mark: u64,
    /// The account's project-wide revoke count before the check.
    account: u64,
}

/// A grant check's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    /// The handle, when a grant covers the write.
    pub handle: Option<String>,
    /// The registry's pending context invalidation for the chat, which the caller must have acknowledged
    /// before the answer counts ([`crate::App::confirm_approval_invalidation`]).
    pub invalidated: Option<u64>,
    /// The registry could not answer (poisoned or exhausted): no grant.
    pub unavailable: bool,
}

/// A redeem's answer.
#[derive(Debug)]
pub enum Redeemed {
    /// The grant was redeemed: the write may be sent while this stays open.
    Fence(DispatchFence, Option<u64>),
    /// Unknown, expired, revoked, moved or not this call's: the call does not run.
    Refused,
    /// The registry could not answer: the call does not run (not checked).
    Unavailable,
}

/// noevia#3236: concise, secret-free structured log line for one grant redeem or refusal so the real
/// production rate can be measured (zero user content, ids, scopes, bindings, handles or tokens).
pub fn redeem_log_line(path: &'static str, outcome: &'static str, reason: &'static str) -> String {
    format!("[turn-fence] grant_redeem path={path} outcome={outcome} reason={reason}")
}

/// Emits one [`redeem_log_line`] to stderr.
pub fn log_redeem(path: &'static str, outcome: &'static str, reason: &'static str) {
    eprintln!("{}", redeem_log_line(path, outcome, reason));
}

/// Outcome label for a [`Redeemed`] result (`redeemed`, `refused`, or `unavailable`).
pub fn redeem_outcome(redeemed: &Redeemed) -> &'static str {
    match redeemed {
        Redeemed::Fence(_, _) => "redeemed",
        Redeemed::Refused => "refused",
        Redeemed::Unavailable => "unavailable",
    }
}

struct PendingRevoke {
    /// The newest revoke this record stands for.
    latest: u64,
    since: Instant,
    delay: Duration,
    /// A retry loop owns this record.
    retrying: bool,
}

#[derive(Default)]
struct State {
    handles: Option<GrantHandles<Ticketed>>,
    pending: HashMap<(String, String), PendingRevoke>,
    generations: u64,
    /// Set when [`MAX_PENDING`] was reached: until then no grant check is answered.
    overflow_until: Option<Instant>,
}

/// How a revoke is carried out and confirmed: `Ok(revoked)` once every party confirmed, `Err(())` otherwise.
pub type Tell = Arc<
    dyn Fn(String, String) -> Pin<Box<dyn Future<Output = Result<bool, ()>> + Send>> + Send + Sync,
>;

/// This process's grant handles and unconfirmed revokes.
pub struct Desk {
    state: Mutex<State>,
    registry: Arc<Registry>,
    ttl: Duration,
    first: Duration,
    max: Duration,
}

impl std::fmt::Debug for Desk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Desk { .. }")
    }
}

/// The registry's chat key (`safe_id`), so a record covers every spelling of the chat.
fn key(user: &str, chat: &str) -> (String, String) {
    (user.to_owned(), crate::approval_registry::safe_id(chat))
}

impl Desk {
    pub fn new(registry: Arc<Registry>) -> Arc<Self> {
        Self::with_times(registry, GRANT_TTL, RETRY_FIRST, RETRY_MAX)
    }

    /// [`Desk::new`] with the lapse time and the retry gaps (tests).
    pub fn with_times(
        registry: Arc<Registry>,
        ttl: Duration,
        first: Duration,
        max: Duration,
    ) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State::default()),
            registry,
            ttl,
            first,
            max,
        })
    }

    /// A poisoned lock is read as it stands: every path below fails closed on what it finds (a handle is
    /// taken out before it is used, a record denies).
    fn st(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether a revoke of this chat still waits for its confirmation (`revokePending`).
    pub fn pending(&self, user: &str, chat: &str) -> bool {
        let now = Instant::now();
        let mut s = self.st();
        if let Some(until) = s.overflow_until {
            if now < until {
                return true;
            }
            s.overflow_until = None;
        }
        let k = key(user, chat);
        match s.pending.get(&k) {
            Some(e) if now.saturating_duration_since(e.since) >= self.ttl => {
                s.pending.remove(&k);
                false
            }
            Some(_) => true,
            None => false,
        }
    }

    /// Whether `handle` is one of this desk's (live or not): such a handle is never sent to core.
    pub fn holds(&self, handle: &str) -> bool {
        self.st().handles.as_ref().is_some_and(|h| h.holds(handle))
    }

    /// Handles held (tests and diagnostics).
    pub fn handles(&self) -> usize {
        self.st().handles.as_ref().map_or(0, GrantHandles::len)
    }

    /// `grantHandle` + `chatWideApproved` (blocking: the registry reads the chat's live context under the
    /// store's file lock). `now_ms` is the wall clock the handles expire on.
    pub fn check(
        &self,
        user: &str,
        chat: &str,
        scope: &str,
        binding: &Value,
        exchange_key: &str,
        now_ms: i64,
    ) -> Checked {
        let none = |invalidated, unavailable| Checked {
            handle: None,
            invalidated,
            unavailable,
        };
        if user.is_empty() || chat.is_empty() || scope.is_empty() || !binding.is_object() {
            return none(None, false);
        }
        if self.pending(user, chat) {
            return none(None, false);
        }
        {
            let mut s = self.st();
            if !s
                .handles
                .get_or_insert_with(GrantHandles::new)
                .room(user, now_ms)
            {
                return none(None, false);
            }
        }
        // Read before the registry is asked: a revoke from here on refuses the answer below, and later the
        // redeem and the dispatch fence.
        let (Some(mark), Some(account)) = (
            self.registry.revocation_mark(),
            self.registry.account_epoch(user),
        ) else {
            return none(None, true);
        };
        let answer = self.registry.check(user, chat, scope, Some(binding), None);
        let invalidated = match self.registry.pending_invalidation(user, chat) {
            Ok(i) => i,
            Err(_) => return none(None, true),
        };
        let ticket = match answer {
            Ok(GrantUse::Ticket(Some(t))) => t,
            Ok(_) => return none(invalidated, false),
            Err(_) => return none(invalidated, true),
        };
        if self.registry.revoked_after(user, chat, mark)
            || self.registry.account_epoch(user) != Some(account)
            || self.pending(user, chat)
        {
            return none(invalidated, false);
        }
        // Asked again inside `issue`: other checks may have filled the room while the registry answered.
        let handle = self
            .st()
            .handles
            .get_or_insert_with(GrantHandles::new)
            .issue(
                user,
                chat,
                scope,
                exchange_key,
                Ticketed {
                    ticket,
                    mark,
                    account,
                },
                now_ms,
            );
        Checked {
            handle,
            invalidated,
            unavailable: false,
        }
    }

    /// Takes `handle` out, always (single use), with the table lent to `f` (the execute admission of
    /// turn_fence.rs runs inside it, so the take-out and the fence test are one step).
    pub fn with_handles<R>(&self, f: impl FnOnce(&mut GrantHandles<Ticketed>) -> R) -> R {
        f(self.st().handles.get_or_insert_with(GrantHandles::new))
    }

    /// Drops a handle a failed check must not leave behind.
    pub fn discard(&self, handle: &str) {
        if let Some(h) = self.st().handles.as_mut() {
            h.discard(handle);
        }
    }

    /// Whether what `grant` was checked against still stands (no revoke of the chat or the account since its
    /// mark, none pending): asked before a taken-out handle is exchanged for core's own.
    pub fn stands(&self, user: &str, chat: &str, grant: &Ticketed) -> bool {
        !self.registry.revoked_after(user, chat, grant.mark)
            && self.registry.account_epoch(user) == Some(grant.account)
            && !self.pending(user, chat)
    }

    /// `redeemChatGrant` (blocking, as [`Desk::check`]): `grant` is what [`Desk::with_handles`] took out, and
    /// `binding` the call's final one. Logs one secret-free [`redeem_log_line`] (#3236).
    pub fn redeem(
        self: &Arc<Self>,
        user: &str,
        chat: &str,
        scope: &str,
        binding: &Value,
        grant: &Ticketed,
    ) -> Redeemed {
        let (out, reason) = self.redeem_classified(user, chat, scope, binding, grant);
        log_redeem("native", redeem_outcome(&out), reason);
        out
    }

    /// [`Desk::redeem`] returning its static reason label without logging, so callers that run an extra
    /// post-redeem barrier (like [`redeem`]) emit exactly one log line per attempt (#3236).
    pub fn redeem_classified(
        self: &Arc<Self>,
        user: &str,
        chat: &str,
        scope: &str,
        binding: &Value,
        grant: &Ticketed,
    ) -> (Redeemed, &'static str) {
        if user.is_empty() || chat.is_empty() || scope.is_empty() || !binding.is_object() {
            return (Redeemed::Refused, "invalid_input");
        }
        if !self.stands(user, chat, grant) {
            return (Redeemed::Refused, "revoked_or_pending");
        }
        let window = self.registry.window().min(DISPATCH_WINDOW);
        // The window runs from when the redeem is asked, never from its answer.
        let sent = Instant::now();
        let answer = self
            .registry
            .check(user, chat, scope, Some(binding), Some(&grant.ticket));
        let Ok(invalidated) = self.registry.pending_invalidation(user, chat) else {
            return (Redeemed::Unavailable, "invalidation_unavailable");
        };
        match answer {
            Ok(GrantUse::Redeemed(true)) => {}
            Ok(_) => return (Redeemed::Refused, "registry_refused"),
            Err(_) => return (Redeemed::Unavailable, "registry_unavailable"),
        }
        if window.is_zero() {
            return (Redeemed::Unavailable, "window_zero");
        }
        let fence = DispatchFence {
            desk: Arc::clone(self),
            user: user.to_owned(),
            chat: chat.to_owned(),
            mark: grant.mark,
            account: grant.account,
            until: sent + window,
            run_until: sent + DISPATCHED_MAX.max(window),
            dispatched: Arc::new(AtomicBool::new(false)),
            retired: Arc::new(AtomicBool::new(false)),
        };
        if !self.stands(user, chat, grant) {
            fence.retire();
            return (Redeemed::Refused, "revoked_after_redeem");
        }
        (Redeemed::Fence(fence, invalidated), "ok")
    }

    /// `revokeChatGrant`: the record exists before `tell` is asked; `true` only for a confirmed revoke that
    /// removed a grant. Unconfirmed: recorded and retried.
    pub async fn revoke(self: &Arc<Self>, user: &str, chat: &str, tell: Tell) -> bool {
        if user.is_empty() || crate::approval_registry::safe_id(chat).is_empty() {
            return false;
        }
        let k = key(user, chat);
        let generation = {
            let now = Instant::now();
            let mut s = self.st();
            s.generations = s.generations.saturating_add(1);
            let generation = s.generations;
            if !s.pending.contains_key(&k) && s.pending.len() >= MAX_PENDING {
                let ttl = self.ttl;
                s.pending
                    .retain(|_, e| now.saturating_duration_since(e.since) < ttl);
                if s.pending.len() >= MAX_PENDING {
                    // No room to remember this one: nothing is granted until every record could have lapsed.
                    s.overflow_until = Some(now + self.ttl);
                }
            }
            if s.pending.len() < MAX_PENDING || s.pending.contains_key(&k) {
                let first = self.first;
                let e = s.pending.entry(k.clone()).or_insert(PendingRevoke {
                    latest: 0,
                    since: now,
                    delay: first,
                    retrying: false,
                });
                e.latest = generation;
                e.since = now;
            }
            generation
        };
        match tell(user.to_owned(), chat.to_owned()).await {
            Ok(revoked) => {
                self.confirmed(&k, generation);
                revoked
            }
            Err(()) => {
                self.retry(k, user.to_owned(), chat.to_owned(), tell);
                false
            }
        }
    }

    /// A confirmation for revoke `generation`: clears the record only when it covers its newest revoke.
    fn confirmed(&self, k: &(String, String), generation: u64) {
        let mut s = self.st();
        if s.pending.get(k).is_some_and(|e| e.latest == generation) {
            s.pending.remove(k);
        }
    }

    /// One retry loop per record, one try at a time, the gap doubling to [`Desk::max`].
    fn retry(self: &Arc<Self>, k: (String, String), user: String, chat: String, tell: Tell) {
        {
            let mut s = self.st();
            match s.pending.get_mut(&k) {
                Some(e) if !e.retrying => e.retrying = true,
                _ => return,
            }
        }
        // Weak: a desk nobody holds any more (tests, shutdown) ends its loops.
        let desk = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                let Some(d) = desk.upgrade() else { return };
                let delay = match d.st().pending.get(&k) {
                    Some(e) => e.delay,
                    None => return,
                };
                drop(d);
                tokio::time::sleep(delay).await;
                let Some(d) = desk.upgrade() else { return };
                let covers = {
                    let mut s = d.st();
                    let ttl = d.ttl;
                    match s.pending.get(&k) {
                        None => return,
                        Some(e) if Instant::now().saturating_duration_since(e.since) >= ttl => {
                            s.pending.remove(&k);
                            return;
                        }
                        // The retry covers the revokes started so far, no newer one.
                        Some(e) => e.latest,
                    }
                };
                let answer = tell(user.clone(), chat.clone()).await;
                let mut s = d.st();
                let max = d.max;
                let Some(e) = s.pending.get_mut(&k) else {
                    return;
                };
                match answer {
                    Ok(_) if e.latest == covers => {
                        s.pending.remove(&k);
                        return;
                    }
                    // Confirmed, but a newer revoke started meanwhile: asked again at the same gap.
                    Ok(_) => {}
                    Err(()) => e.delay = e.delay.saturating_mul(2).min(max),
                }
            }
        });
    }

    /// Unconfirmed revokes recorded (tests and diagnostics).
    pub fn pending_len(&self) -> usize {
        self.st().pending.len()
    }
}

/// A redeemed grant's fence (`redeemChatGrant`'s `{open, started}`).
#[derive(Clone)]
pub struct DispatchFence {
    desk: Arc<Desk>,
    user: String,
    chat: String,
    mark: u64,
    account: u64,
    /// The dispatch window's end: the call must be dispatched by then.
    until: Instant,
    /// The clock's end once dispatched ([`DISPATCHED_MAX`]).
    run_until: Instant,
    dispatched: Arc<AtomicBool>,
    retired: Arc<AtomicBool>,
}

impl std::fmt::Debug for DispatchFence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DispatchFence")
            .field("dispatched", &self.dispatched.load(Ordering::SeqCst))
            .field("retired", &self.retired.load(Ordering::SeqCst))
            .finish_non_exhaustive()
    }
}

impl DispatchFence {
    /// Whether the write may be sent now. The clock only ends the fence early; a revoke closes it whatever
    /// the clock says.
    pub fn open(&self) -> bool {
        let end = if self.dispatched.load(Ordering::SeqCst) {
            self.run_until
        } else {
            self.until
        };
        !self.retired.load(Ordering::SeqCst)
            && Instant::now() < end
            && !self
                .desk
                .registry
                .revoked_after(&self.user, &self.chat, self.mark)
            && self.desk.registry.account_epoch(&self.user) == Some(self.account)
            && !self.desk.pending(&self.user, &self.chat)
    }

    /// noevia#3293: the call is handed to its executor now. Open (inside the dispatch window, no revoke),
    /// the window has done its work: from here the executor's connect, token and reads before its write do
    /// not count against it, and only a revoke, the retirement or [`DISPATCHED_MAX`] close the fence.
    /// Closed, it stays closed (`false`): the call is not run.
    pub fn dispatch(&self) -> bool {
        if !self.open() {
            return false;
        }
        self.dispatched.store(true, Ordering::SeqCst);
        // Asked again: a revoke racing the mark still closes it.
        self.open()
    }

    /// `started()`: the execution ended or was abandoned; the fence is closed for good.
    pub fn retire(&self) {
        self.retired.store(true, Ordering::SeqCst);
    }
}

/// The process's desk, made on first use over the app's registry.
pub fn desk(app: &Arc<crate::App>) -> Arc<Desk> {
    static DESKS: Mutex<Vec<(std::sync::Weak<Registry>, Arc<Desk>)>> = Mutex::new(Vec::new());
    let mut desks = DESKS.lock().unwrap_or_else(PoisonError::into_inner);
    desks.retain(|(r, _)| r.strong_count() > 0);
    if let Some((_, d)) = desks
        .iter()
        .find(|(r, _)| r.upgrade().is_some_and(|r| Arc::ptr_eq(&r, &app.approvals)))
    {
        return Arc::clone(d);
    }
    let d = Desk::new(Arc::clone(&app.approvals));
    desks.push((Arc::downgrade(&app.approvals), Arc::clone(&d)));
    d
}

/// The grant check of a native turn: [`Desk::check`] on the blocking pool for an active account, then the
/// invalidation barrier of the store route (`/v1/approvals/granted`). `None`: no grant, the card asks.
pub async fn check(
    app: &Arc<crate::App>,
    data_dir: &std::path::Path,
    user: &str,
    chat: &str,
    scope: &str,
    binding: &Value,
    exchange_key: &str,
) -> Option<String> {
    let d = desk(app);
    let (data, u, c, sc, b, x) = (
        data_dir.to_path_buf(),
        user.to_owned(),
        chat.to_owned(),
        scope.to_owned(),
        binding.clone(),
        exchange_key.to_owned(),
    );
    let desk2 = Arc::clone(&d);
    let checked = tokio::task::spawn_blocking(move || {
        // rust-chat-native.cjs `ownWorkspace`: the account stands.
        if !crate::project_file_read::account_active(&data, &u) {
            return None;
        }
        Some(desk2.check(&u, &c, &sc, &b, &x, crate::identity::now_ms()))
    })
    .await
    .ok()
    .flatten()?;
    if checked.unavailable {
        app.drain_approval_invalidations();
    }
    if app
        .confirm_approval_invalidation(user, chat, checked.invalidated)
        .await
        .is_err()
    {
        if let Some(h) = &checked.handle {
            d.discard(h);
        }
        return None;
    }
    checked.handle
}

/// The redeem of a native call: [`Desk::redeem`] on the blocking pool, then the invalidation barrier.
pub async fn redeem(
    app: &Arc<crate::App>,
    data_dir: &std::path::Path,
    user: &str,
    chat: &str,
    scope: &str,
    binding: &Value,
    grant: Ticketed,
) -> Redeemed {
    let d = desk(app);
    let (data, u, c, sc, b) = (
        data_dir.to_path_buf(),
        user.to_owned(),
        chat.to_owned(),
        scope.to_owned(),
        binding.clone(),
    );
    let (redeemed, reason) = tokio::task::spawn_blocking(move || {
        if !crate::project_file_read::account_active(&data, &u) {
            return (Redeemed::Refused, "account_inactive");
        }
        d.redeem_classified(&u, &c, &sc, &b, &grant)
    })
    .await
    .unwrap_or((Redeemed::Unavailable, "task_failed"));
    match redeemed {
        Redeemed::Fence(fence, invalidated) => {
            if app
                .confirm_approval_invalidation(user, chat, invalidated)
                .await
                .is_err()
            {
                fence.retire();
                log_redeem("native", "unavailable", "invalidation_failed");
                return Redeemed::Unavailable;
            }
            log_redeem("native", "redeemed", reason);
            Redeemed::Fence(fence, None)
        }
        other => {
            if matches!(other, Redeemed::Unavailable) {
                app.drain_approval_invalidations();
            }
            log_redeem("native", redeem_outcome(&other), reason);
            other
        }
    }
}

/// The revoke of a native turn (a target or permission check failed): the registry, this front's turn fences
/// and Node's acknowledgement (or its proven absence) through [`crate::App::revoke_approvals`].
pub async fn revoke(app: &Arc<crate::App>, user: &str, chat: &str) -> bool {
    let weak = Arc::downgrade(app);
    let tell: Tell = Arc::new(move |user: String, chat: String| {
        let app = weak.upgrade();
        Box::pin(async move {
            let app = app.ok_or(())?;
            app.revoke_approvals(&user, &chat).await.map_err(|_| ())
        })
    });
    desk(app).revoke(user, chat, tell).await
}
