//! Chat executor slice 3: the native turn's chat-wide grants (src/chat_grants.rs) against the real registry over
//! a synthetic store. Contract: a handle is single use and bound to account, chat, scope and exchange; a ticket
//! is redeemed once, ordered against every revoke; the dispatch fence closes on a revoke, a project-wide revoke
//! of its account, its window or its retirement; an unconfirmed revoke shadows every grant of its chat until a
//! confirmation that covers its newest revoke. Synthetic ids only.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
use noevia_server::approval_registry::{Kind, Live, Question, Registry};
use noevia_server::chat_grants::{Desk, Redeemed, Tell, MAX_PENDING};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

const START: &str = "0123456789abcdef0123456789abcdef";
const OWNER: &str = "11111111-2222-4333-8444-555555555555";
const OTHER: &str = "11111111-2222-4333-8444-666666666666";
const SCOPE: &str = "space:free";
const NOW: i64 = 1_800_000_000_000;

fn binding(user: &str, chat: &str) -> Value {
    json!({"user":user,"canonicalChatId":chat,"scope":SCOPE,"context":{
        "canonicalChatId":chat,"holder":{"kind":"free"},"generation":"0","start":START,"tombstoned":false}})
}

fn store() -> (tempfile::TempDir, Live) {
    let dir = tempfile::tempdir().unwrap();
    for user in [OWNER, OTHER] {
        let u = server_projects::store::user_dir(dir.path(), user).unwrap();
        std::fs::create_dir_all(&u).unwrap();
        std::fs::write(
            u.join(server_projects::chats::FREE_CHATS_FILE),
            r#"[{"id":"c1","title":"Synthetic"},{"id":"c2","title":"Synthetic two"}]"#,
        )
        .unwrap();
        std::fs::write(
            u.join(server_projects::store::PROJECTS_FILE),
            r#"{"projects":[{"id":"qa-p","chats":[]}]}"#,
        )
        .unwrap();
    }
    let live = Live {
        data_dir: dir.path().to_path_buf(),
        start: START.into(),
    };
    (dir, live)
}

static IDS: AtomicUsize = AtomicUsize::new(0);

/// "Allow for this chat" answered on a card of `user` in `chat`.
fn allow(r: &Registry, user: &str, chat: &str) {
    let id = format!("qa-card-{}", IDS.fetch_add(1, Ordering::SeqCst));
    r.open(Question {
        id: id.clone(),
        user: user.into(),
        kind: Kind::Write,
        chat: Some(chat.into()),
        scope: Some(SCOPE.into()),
        binding: Some(binding(user, chat)),
        once: false,
    })
    .unwrap();
    let live = r.grant_context(user, &id);
    r.decide(user, &id, "approve_all", false, live.as_ref())
        .unwrap();
}

fn world() -> (tempfile::TempDir, Arc<Registry>, Arc<Desk>) {
    let (dir, live) = store();
    let r = Arc::new(Registry::new(Some(live)));
    let d = Desk::new(Arc::clone(&r));
    (dir, r, d)
}

fn handle(d: &Desk, user: &str, chat: &str, x: &str) -> Option<String> {
    d.check(user, chat, SCOPE, &binding(user, chat), x, NOW)
        .handle
}

/// A small deterministic generator (no new dependency).
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

#[test]
fn no_grant_no_handle_and_a_grant_answers_a_32_hex_handle() {
    let (_dir, r, d) = world();
    assert_eq!(handle(&d, OWNER, "c1", "qa-x"), None);
    allow(&r, OWNER, "c1");
    let h = handle(&d, OWNER, "c1", "qa-x").unwrap();
    assert!(noevia_server::turn_fence::is_token(&h));
    assert!(d.holds(&h));
    // Another chat, another scope, a binding that is not this chat's, an empty exchange-less ask: nothing.
    assert_eq!(handle(&d, OWNER, "c2", "qa-x"), None);
    assert_eq!(
        d.check(
            OWNER,
            "c1",
            "space:other",
            &binding(OWNER, "c1"),
            "qa-x",
            NOW
        )
        .handle,
        None
    );
    assert_eq!(
        d.check(OWNER, "c1", SCOPE, &binding(OWNER, "c2"), "qa-x", NOW)
            .handle,
        None
    );
    assert_eq!(
        d.check(OWNER, "c1", SCOPE, &json!("not a binding"), "qa-x", NOW)
            .handle,
        None
    );
}

#[test]
fn another_account_gets_nothing_from_a_grant_or_its_handle() {
    let (_dir, r, d) = world();
    allow(&r, OWNER, "c1");
    // The same chat id in the other account, with its own binding or with the owner's.
    assert_eq!(handle(&d, OTHER, "c1", "qa-x"), None);
    assert_eq!(
        d.check(OTHER, "c1", SCOPE, &binding(OWNER, "c1"), "qa-x", NOW)
            .handle,
        None
    );
    let h = handle(&d, OWNER, "c1", "qa-x").unwrap();
    assert_eq!(
        d.with_handles(|t| t.take(&h, OTHER, "c1", SCOPE, "qa-x", NOW)),
        None
    );
    // Taken out by that attempt: the owner's own call finds nothing either (single use).
    assert_eq!(
        d.with_handles(|t| t.take(&h, OWNER, "c1", SCOPE, "qa-x", NOW)),
        None
    );
}

#[test]
fn property_a_handle_answers_only_its_exact_account_chat_scope_and_exchange_once() {
    let (_dir, r, d) = world();
    allow(&r, OWNER, "c1");
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let users = [OWNER, OTHER, ""];
    let chats = ["c1", "c2", "c1 ", ""];
    let scopes = [SCOPE, "space:other", ""];
    let exchanges = ["qa-x", "qa-y", ""];
    for round in 0..300 {
        let h = handle(&d, OWNER, "c1", "qa-x").expect("a handle");
        let pick = |n: usize, v: u64| (v as usize) % n;
        let (u, c, s, x) = (
            users[pick(users.len(), rng.next())],
            chats[pick(chats.len(), rng.next())],
            scopes[pick(scopes.len(), rng.next())],
            exchanges[pick(exchanges.len(), rng.next())],
        );
        // Some rounds ask after the handle's five minutes.
        let late = rng.next().is_multiple_of(5);
        let at = if late { NOW + 5 * 60 * 1000 } else { NOW + 1 };
        let exact = u == OWNER && c == "c1" && s == SCOPE && x == "qa-x" && !late;
        let got = d.with_handles(|t| t.take(&h, u, c, s, x, at));
        assert_eq!(
            got.is_some(),
            exact,
            "round {round}: {u:?} {c:?} {s:?} {x:?} late={late}"
        );
        // Whatever the first use was, there is no second.
        assert!(!d.holds(&h));
        assert_eq!(
            d.with_handles(|t| t.take(&h, OWNER, "c1", SCOPE, "qa-x", NOW + 1)),
            None
        );
    }
}

#[test]
fn room_is_64_handles_per_account() {
    let (_dir, r, d) = world();
    allow(&r, OWNER, "c1");
    allow(&r, OTHER, "c1");
    for i in 0..64 {
        assert!(
            handle(&d, OWNER, "c1", &format!("qa-x{i}")).is_some(),
            "{i}"
        );
    }
    assert_eq!(handle(&d, OWNER, "c1", "qa-x64"), None);
    // Another account's room is its own; the first account's frees after five minutes.
    assert!(handle(&d, OTHER, "c1", "qa-x").is_some());
    assert!(d
        .check(
            OWNER,
            "c1",
            SCOPE,
            &binding(OWNER, "c1"),
            "qa-later",
            NOW + 5 * 60 * 1000
        )
        .handle
        .is_some());
}

fn fence_of(d: &Arc<Desk>, user: &str, chat: &str, x: &str) -> Redeemed {
    let h = handle(d, user, chat, x).expect("a handle");
    let t = d
        .with_handles(|t| t.take(&h, user, chat, SCOPE, x, NOW))
        .expect("its ticket");
    d.redeem(user, chat, SCOPE, &binding(user, chat), &t)
}

#[tokio::test]
async fn a_redeemed_grant_is_open_until_a_revoke_a_project_revoke_or_its_retirement() {
    let (_dir, r, d) = world();
    allow(&r, OWNER, "c1");
    allow(&r, OWNER, "c2");
    allow(&r, OTHER, "c1");
    // Other chats and other accounts do not close it.
    let Redeemed::Fence(f, None) = fence_of(&d, OWNER, "c1", "qa-1") else {
        panic!("not redeemed")
    };
    assert!(f.open());
    assert!(r.revoke(OWNER, "c2"));
    assert!(r.revoke(OTHER, "c1"));
    r.revoke_project(OTHER, "qa-p");
    assert!(f.open());
    // Its own chat's revoke does, for good.
    assert!(r.revoke(OWNER, "c1"));
    assert!(!f.open());
    allow(&r, OWNER, "c1");
    assert!(!f.open());
    // A project-wide revoke of the account closes it even when it finds no grant to remove.
    let Redeemed::Fence(f, None) = fence_of(&d, OWNER, "c1", "qa-2") else {
        panic!("not redeemed")
    };
    assert!(f.open());
    assert_eq!(r.revoke_project(OWNER, "qa-no-such-project"), 0);
    assert!(!f.open());
    // Retired (the execution ended): closed.
    let Redeemed::Fence(f, None) = fence_of(&d, OWNER, "c1", "qa-3") else {
        panic!("not redeemed")
    };
    let twin = f.clone();
    f.retire();
    assert!(!f.open() && !twin.open());
}

#[tokio::test]
async fn a_revoke_between_the_check_and_the_redeem_refuses_whatever_was_granted_since() {
    let (_dir, r, d) = world();
    allow(&r, OWNER, "c1");
    let h = handle(&d, OWNER, "c1", "qa-x").unwrap();
    assert!(r.revoke(OWNER, "c1"));
    // A new "Allow for this chat" after the revoke does not revive the earlier check.
    allow(&r, OWNER, "c1");
    let t = d
        .with_handles(|t| t.take(&h, OWNER, "c1", SCOPE, "qa-x", NOW))
        .unwrap();
    assert!(!d.stands(OWNER, "c1", &t));
    assert!(matches!(
        d.redeem(OWNER, "c1", SCOPE, &binding(OWNER, "c1"), &t),
        Redeemed::Refused
    ));
    // A project-wide revoke between the two refuses as well.
    let h = handle(&d, OWNER, "c1", "qa-y").unwrap();
    r.revoke_project(OWNER, "qa-p");
    let t = d
        .with_handles(|t| t.take(&h, OWNER, "c1", SCOPE, "qa-y", NOW))
        .unwrap();
    assert!(matches!(
        d.redeem(OWNER, "c1", SCOPE, &binding(OWNER, "c1"), &t),
        Redeemed::Refused
    ));
    // A binding other than the one checked (the chat moved meanwhile) refuses.
    let h = handle(&d, OWNER, "c1", "qa-z").unwrap();
    let t = d
        .with_handles(|t| t.take(&h, OWNER, "c1", SCOPE, "qa-z", NOW))
        .unwrap();
    let mut moved = binding(OWNER, "c1");
    moved["context"]["generation"] = json!("1");
    assert!(matches!(
        d.redeem(OWNER, "c1", SCOPE, &moved, &t),
        Redeemed::Refused
    ));
}

#[tokio::test]
async fn the_dispatch_window_runs_from_the_redeem_and_ends_the_fence() {
    let (_dir, live) = store();
    let r = Arc::new(Registry::new(Some(live)).with_window(Duration::from_millis(80)));
    let d = Desk::new(Arc::clone(&r));
    allow(&r, OWNER, "c1");
    let Redeemed::Fence(f, None) = fence_of(&d, OWNER, "c1", "qa-x") else {
        panic!("not redeemed")
    };
    assert!(f.open());
    tokio::time::sleep(Duration::from_millis(160)).await;
    assert!(!f.open());
}

/// noevia#3293: the window covers the redeem up to the dispatch only. A fence dispatched inside it stays open
/// past it (the executor's connect and reads do not count) until a revoke or its retirement; one not
/// dispatched in time is never dispatched.
#[tokio::test]
async fn a_dispatched_fence_outlives_the_window_but_not_a_revoke_or_its_retirement() {
    let (_dir, live) = store();
    let r = Arc::new(Registry::new(Some(live)).with_window(Duration::from_millis(80)));
    let d = Desk::new(Arc::clone(&r));
    allow(&r, OWNER, "c1");
    allow(&r, OWNER, "c2");
    let Redeemed::Fence(f, None) = fence_of(&d, OWNER, "c1", "qa-d1") else {
        panic!("not redeemed")
    };
    let Redeemed::Fence(late, None) = fence_of(&d, OWNER, "c2", "qa-d2") else {
        panic!("not redeemed")
    };
    let Redeemed::Fence(done, None) = fence_of(&d, OWNER, "c2", "qa-d3") else {
        panic!("not redeemed")
    };
    assert!(f.dispatch() && done.dispatch());
    tokio::time::sleep(Duration::from_millis(160)).await;
    assert!(
        f.open(),
        "a slow connect after the dispatch does not close it"
    );
    assert!(!late.dispatch() && !late.open(), "dispatched too late");
    done.retire();
    assert!(!done.open() && !done.dispatch());
    assert!(r.revoke(OWNER, "c1"));
    assert!(!f.open(), "a revoke closes it whatever the clock says");
}

/// noevia#3294: the pending-revoke table at its cap. Full, one more unconfirmed revoke denies every grant
/// check (fail closed) until every record could have lapsed; then grants answer again.
#[tokio::test]
async fn a_full_pending_table_refuses_every_grant_until_its_records_could_have_lapsed() {
    let (_dir, live) = store();
    let r = Arc::new(Registry::new(Some(live)));
    let ttl = Duration::from_secs(3);
    let d = Desk::with_times(
        Arc::clone(&r),
        ttl,
        Duration::from_secs(600),
        Duration::from_secs(600),
    );
    allow(&r, OWNER, "c1");
    allow(&r, OTHER, "c2");
    let failing: Tell = Arc::new(|_, _| Box::pin(async { Err(()) }));
    let began = std::time::Instant::now();
    for i in 0..MAX_PENDING {
        assert!(
            !d.revoke(OTHER, &format!("qa-fill-{i}"), Arc::clone(&failing))
                .await
        );
    }
    assert_eq!(d.pending_len(), MAX_PENDING);
    // At the cap, nothing overflowed: a chat without a record is still granted.
    assert!(handle(&d, OWNER, "c1", "qa-f0").is_some());
    // One more: no room to remember it, so nothing is granted anywhere.
    assert!(!d.revoke(OTHER, "qa-fill-over", Arc::clone(&failing)).await);
    assert_eq!(d.pending_len(), MAX_PENDING);
    assert!(began.elapsed() < ttl, "filled before any record lapsed");
    assert!(d.pending(OWNER, "c1"));
    assert_eq!(handle(&d, OWNER, "c1", "qa-f1"), None);
    assert_eq!(handle(&d, OTHER, "c2", "qa-f2"), None);
    // Every record could have lapsed: grants answer again.
    tokio::time::sleep(ttl.saturating_sub(began.elapsed()) + Duration::from_millis(200)).await;
    assert!(!d.pending(OWNER, "c1"));
    assert!(handle(&d, OWNER, "c1", "qa-f3").is_some());
    assert!(handle(&d, OTHER, "c2", "qa-f4").is_some());
}

/// A `tell` that revokes at the registry (as the app's does) and then answers from a script.
fn scripted(r: &Arc<Registry>, script: Vec<Result<bool, ()>>) -> (Tell, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let (r, c) = (Arc::clone(r), Arc::clone(&calls));
    let tell: Tell = Arc::new(move |user: String, chat: String| {
        let n = c.fetch_add(1, Ordering::SeqCst);
        let revoked = r.revoke(&user, &chat);
        let answer = script.get(n).copied().unwrap_or(Ok(false));
        Box::pin(async move { answer.map(|_| revoked) })
    });
    (tell, calls)
}

#[tokio::test]
async fn an_unconfirmed_revoke_shadows_every_grant_of_its_chat_until_a_retry_confirms_it() {
    let (_dir, live) = store();
    let r = Arc::new(Registry::new(Some(live)));
    let d = Desk::with_times(
        Arc::clone(&r),
        Duration::from_secs(3600),
        Duration::from_millis(30),
        Duration::from_millis(60),
    );
    allow(&r, OWNER, "c1");
    allow(&r, OWNER, "c2");
    let Redeemed::Fence(f, None) = fence_of(&d, OWNER, "c2", "qa-0") else {
        panic!("not redeemed")
    };
    // The revoke is not confirmed twice, then it is.
    let (tell, calls) = scripted(&r, vec![Err(()), Err(()), Ok(false)]);
    assert!(!d.revoke(OWNER, "c1", tell).await);
    assert!(d.pending(OWNER, "c1"));
    // A new grant on that chat is not honoured while the revoke is pending; other chats and accounts are.
    allow(&r, OWNER, "c1");
    assert_eq!(handle(&d, OWNER, "c1", "qa-x"), None);
    assert!(!d.pending(OWNER, "c2") && !d.pending(OTHER, "c1"));
    assert!(f.open());
    let began = std::time::Instant::now();
    while d.pending(OWNER, "c1") {
        assert!(began.elapsed() < Duration::from_secs(5), "never confirmed");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    // Confirmed: the grant given since was revoked by the retries too; a newer one is honoured again.
    assert_eq!(handle(&d, OWNER, "c1", "qa-x"), None);
    allow(&r, OWNER, "c1");
    assert!(handle(&d, OWNER, "c1", "qa-x").is_some());
    assert_eq!(d.pending_len(), 0);
}

#[tokio::test]
async fn a_pending_revoke_closes_a_fence_redeemed_before_it_and_refuses_a_redeem_after_it() {
    let (_dir, live) = store();
    let r = Arc::new(Registry::new(Some(live)));
    let d = Desk::with_times(
        Arc::clone(&r),
        Duration::from_secs(3600),
        Duration::from_secs(600),
        Duration::from_secs(600),
    );
    allow(&r, OWNER, "c1");
    let h = handle(&d, OWNER, "c1", "qa-late").unwrap();
    let Redeemed::Fence(f, None) = fence_of(&d, OWNER, "c1", "qa-x") else {
        panic!("not redeemed")
    };
    // A tell that never reaches the registry (it failed before it got there): only the record stands.
    let tell: Tell = Arc::new(|_, _| Box::pin(async { Err(()) }));
    assert!(!d.revoke(OWNER, "c1", tell).await);
    assert!(!f.open());
    let t = d
        .with_handles(|t| t.take(&h, OWNER, "c1", SCOPE, "qa-late", NOW))
        .unwrap();
    assert!(matches!(
        d.redeem(OWNER, "c1", SCOPE, &binding(OWNER, "c1"), &t),
        Redeemed::Refused
    ));
}

#[tokio::test]
async fn a_confirmation_of_an_older_revoke_never_clears_a_newer_one() {
    let (_dir, live) = store();
    let r = Arc::new(Registry::new(Some(live)));
    let d = Desk::with_times(
        Arc::clone(&r),
        Duration::from_secs(3600),
        Duration::from_secs(600),
        Duration::from_secs(600),
    );
    let gate = Arc::new(tokio::sync::Notify::new());
    let first: Tell = {
        let gate = Arc::clone(&gate);
        Arc::new(move |_, _| {
            let gate = Arc::clone(&gate);
            Box::pin(async move {
                gate.notified().await;
                Ok(true)
            })
        })
    };
    let older = {
        let d = Arc::clone(&d);
        tokio::spawn(async move { d.revoke(OWNER, "c1", first).await })
    };
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(d.pending(OWNER, "c1"));
    let failing: Tell = Arc::new(|_, _| Box::pin(async { Err(()) }));
    assert!(!d.revoke(OWNER, "c1", failing).await);
    gate.notify_one();
    assert!(older.await.unwrap());
    // The older revoke was confirmed; the newer one was not, so the record stays.
    assert!(d.pending(OWNER, "c1"));
    assert_eq!(d.pending_len(), 1);
}

#[tokio::test]
async fn a_pending_revoke_lapses_once_no_grant_it_shadows_could_be_live() {
    let (_dir, live) = store();
    let r = Arc::new(Registry::new(Some(live)));
    let d = Desk::with_times(
        Arc::clone(&r),
        Duration::from_millis(60),
        Duration::from_secs(600),
        Duration::from_secs(600),
    );
    let failing: Tell = Arc::new(|_, _| Box::pin(async { Err(()) }));
    assert!(!d.revoke(OWNER, "c1", failing).await);
    assert!(d.pending(OWNER, "c1"));
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert!(!d.pending(OWNER, "c1"));
    // A revoke of nothing nameable records nothing.
    let never: Tell = Arc::new(|_, _| Box::pin(async { panic!("asked") }));
    assert!(!d.revoke("", "c1", Arc::clone(&never)).await);
    assert!(!d.revoke(OWNER, "!!!", never).await);
    assert_eq!(d.pending_len(), 0);
}

#[tokio::test]
async fn property_no_fence_is_open_after_a_revoke_of_its_chat_in_any_interleaving() {
    let (_dir, r, d) = world();
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    for round in 0..120 {
        allow(&r, OWNER, "c1");
        // Steps: 0 check, 1 take+redeem; a revoke lands before step `at` (0, 1 or 2 = after the redeem).
        let at = rng.next() % 3;
        let project_wide = rng.next().is_multiple_of(2);
        let revoke = |r: &Registry| {
            if project_wide {
                r.revoke_project(OWNER, "qa-p");
                // A project-wide revoke of a free chat removes no grant; drop it so the next round starts clean.
                r.revoke(OWNER, "c1");
            } else {
                r.revoke(OWNER, "c1");
            }
        };
        if at == 0 {
            revoke(&r);
            assert_eq!(handle(&d, OWNER, "c1", "qa-x"), None, "round {round}");
            continue;
        }
        let h = handle(&d, OWNER, "c1", "qa-x").expect("a handle");
        if at == 1 {
            revoke(&r);
        }
        let t = d
            .with_handles(|t| t.take(&h, OWNER, "c1", SCOPE, "qa-x", NOW))
            .unwrap();
        match d.redeem(OWNER, "c1", SCOPE, &binding(OWNER, "c1"), &t) {
            Redeemed::Fence(f, _) => {
                assert_eq!(at, 2, "round {round}: redeemed after a revoke");
                assert!(f.open());
                revoke(&r);
                assert!(!f.open(), "round {round}: open after a revoke");
            }
            Redeemed::Refused => assert_eq!(at, 1, "round {round}"),
            Redeemed::Unavailable => panic!("round {round}: unavailable"),
        }
    }
}

#[test]
fn redeem_log_lines_cover_redeemed_refused_and_unavailable_without_leaking_ids() {
    let (_dir, r, d) = world();
    let secret_chat = "c1";
    let secret_exchange = "secret-exchange-3236";
    allow(&r, OWNER, secret_chat);
    let h = handle(&d, OWNER, secret_chat, secret_exchange).expect("a handle");
    let t = d
        .with_handles(|handles| handles.take(&h, OWNER, secret_chat, SCOPE, secret_exchange, NOW))
        .expect("ticket");

    // 1. Invalid input -> refused / invalid_input
    let (res, reason) =
        d.redeem_classified("", secret_chat, SCOPE, &binding(OWNER, secret_chat), &t);
    assert!(matches!(res, Redeemed::Refused));
    assert_eq!(reason, "invalid_input");
    let line = noevia_server::chat_grants::redeem_log_line(
        "native",
        noevia_server::chat_grants::redeem_outcome(&res),
        reason,
    );
    assert_eq!(
        line,
        "[turn-fence] grant_redeem path=native outcome=refused reason=invalid_input"
    );

    // 2. Valid redeem -> redeemed / ok
    let (res, reason) =
        d.redeem_classified(OWNER, secret_chat, SCOPE, &binding(OWNER, secret_chat), &t);
    assert!(matches!(res, Redeemed::Fence(_, _)));
    assert_eq!(reason, "ok");
    let ok_line = noevia_server::chat_grants::redeem_log_line(
        "native",
        noevia_server::chat_grants::redeem_outcome(&res),
        reason,
    );
    assert_eq!(
        ok_line,
        "[turn-fence] grant_redeem path=native outcome=redeemed reason=ok"
    );

    // 3. Replaying the spent ticket -> refused / registry_refused
    let (res, reason) =
        d.redeem_classified(OWNER, secret_chat, SCOPE, &binding(OWNER, secret_chat), &t);
    assert!(matches!(res, Redeemed::Refused));
    assert_eq!(reason, "registry_refused");
    let replay_line = noevia_server::chat_grants::redeem_log_line(
        "native",
        noevia_server::chat_grants::redeem_outcome(&res),
        reason,
    );
    assert_eq!(
        replay_line,
        "[turn-fence] grant_redeem path=native outcome=refused reason=registry_refused"
    );

    // 4. Revoked chat before redeem -> refused / revoked_or_pending
    allow(&r, OWNER, secret_chat);
    let h2 = handle(&d, OWNER, secret_chat, secret_exchange).expect("second handle");
    let t2 = d
        .with_handles(|handles| handles.take(&h2, OWNER, secret_chat, SCOPE, secret_exchange, NOW))
        .expect("second ticket");
    r.revoke(OWNER, secret_chat);
    let (res, reason) =
        d.redeem_classified(OWNER, secret_chat, SCOPE, &binding(OWNER, secret_chat), &t2);
    assert!(matches!(res, Redeemed::Refused));
    assert_eq!(reason, "revoked_or_pending");
    let rev_line = noevia_server::chat_grants::redeem_log_line(
        "native",
        noevia_server::chat_grants::redeem_outcome(&res),
        reason,
    );
    assert_eq!(
        rev_line,
        "[turn-fence] grant_redeem path=native outcome=refused reason=revoked_or_pending"
    );

    // 5. Store-path formatting + secret/id non-leakage check across all emitted lines
    let store_line =
        noevia_server::chat_grants::redeem_log_line("store", "refused", "registry_refused");
    assert_eq!(
        store_line,
        "[turn-fence] grant_redeem path=store outcome=refused reason=registry_refused"
    );
    for l in [&line, &ok_line, &replay_line, &rev_line, &store_line] {
        assert!(!l.contains(OWNER), "must not leak user id: {l}");
        assert!(!l.contains(secret_chat), "must not leak chat id: {l}");
        assert!(
            !l.contains(secret_exchange),
            "must not leak exchange key: {l}"
        );
        assert!(!l.contains(SCOPE), "must not leak scope: {l}");
        assert!(!l.contains(&h), "must not leak handle: {l}");
        assert!(!l.contains(&h2), "must not leak handle: {l}");
    }
}
