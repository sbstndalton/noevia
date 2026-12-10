//! port-15: the five deliberate breakages run by hand on noevia-rs#703, kept as tests. Each test
//! fails if its mutant is put back into src/turn_fence.rs:
//! 1. revoke covers `>=` the answer time (mutant `>`);
//! 2. a grant handle expires at `expires > now` (mutant `>=`);
//! 3. dropping a revoke for room raises the floor (mutant: floor not raised);
//! 4. a write with a known chat key carrying ANOTHER chat's fence is unfenced (mutant: any fence);
//! 5. a grant handle is bound to its exchange (mutant: exchange not compared).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
use noevia_server::turn_fence::{
    admit_execute, Admission, ExecuteFacts, ExecuteFence, GrantHandles, TurnFences, CAP,
    GRANT_HANDLE_TTL_MS,
};

const T: i64 = 1_800_000_000_000;

#[test]
fn mutant_1_a_revoke_at_the_answer_time_covers_it() {
    let mut f = TurnFences::new();
    assert!(f.held_in_force("qa-user", "qa-chat", Some(T), T + 10));
    f.revoke("qa-user", Some("qa-chat"), Some(T), T + 10);
    assert!(!f.held_in_force("qa-user", "qa-chat", Some(T), T + 10));
    assert!(f.held_in_force("qa-user", "qa-chat", Some(T + 1), T + 10));
}

#[test]
fn mutant_2_a_grant_handle_is_dead_at_its_expiry() {
    let mut g: GrantHandles<u8> = GrantHandles::new();
    let h = g
        .issue("qa-user", "qa-chat", "qa-scope", "qa-x", 1, T)
        .unwrap();
    assert_eq!(
        g.take(
            &h,
            "qa-user",
            "qa-chat",
            "qa-scope",
            "qa-x",
            T + GRANT_HANDLE_TTL_MS
        ),
        None
    );
    let h = g
        .issue("qa-user", "qa-chat", "qa-scope", "qa-x", 2, T)
        .unwrap();
    assert_eq!(
        g.take(
            &h,
            "qa-user",
            "qa-chat",
            "qa-scope",
            "qa-x",
            T + GRANT_HANDLE_TTL_MS - 1
        ),
        Some(2)
    );
}

#[test]
fn mutant_3_dropping_a_revoke_for_room_raises_the_floor() {
    let mut f = TurnFences::new();
    // All recent (none may simply age out): the oldest is dropped by raising the floor to it.
    for i in 0..=CAP as i64 {
        f.revoke("qa-user", Some(&format!("qa-r{i}")), Some(T + i), T + i);
    }
    assert_eq!(f.revocations(), CAP);
    // A chat never revoked, approved at the dropped revoke's time: lapsed by the floor.
    assert!(!f.held_in_force("qa-user", "qa-other", Some(T), T + 20_000));
    assert!(f.held_in_force("qa-user", "qa-other", Some(T + 20_000), T + 20_000));
}

fn write_call(chat_key: &str, fence: Option<ExecuteFence>) -> ExecuteFacts {
    ExecuteFacts {
        user: "qa-user".into(),
        chat_key: Some(chat_key.into()),
        write: true,
        never_standing: false,
        held: false,
        fence,
        grant: None,
        exchange_key: None,
        redeem_available: true,
    }
}

#[test]
fn mutant_4_another_chats_fence_does_not_cover_a_known_chat() {
    let mut f = TurnFences::new();
    let _a = f.start("qa-user", "qa-chat-a").unwrap();
    let b = f.start("qa-user", "qa-chat-b").unwrap();
    let mut g: GrantHandles<()> = GrantHandles::new();
    let other = ExecuteFence {
        chat: "qa-chat-b".into(),
        token: b.clone(),
        approved_at: None,
    };
    assert_eq!(
        admit_execute(
            &f,
            &mut g,
            &write_call("qa-chat-a", Some(other.clone())),
            false,
            T
        ),
        Admission::Aborted
    );
    // Its own chat's fence: proceeds.
    assert_eq!(
        admit_execute(&f, &mut g, &write_call("qa-chat-b", Some(other)), false, T),
        Admission::Proceed { grant: None }
    );
}

#[test]
fn mutant_5_a_grant_handle_is_bound_to_its_exchange() {
    let mut g: GrantHandles<u8> = GrantHandles::new();
    let h = g
        .issue("qa-user", "qa-chat", "qa-scope", "qa-x", 1, T)
        .unwrap();
    assert_eq!(
        g.take(&h, "qa-user", "qa-chat", "qa-scope", "qa-y", T),
        None
    );
    assert_eq!(
        g.take(&h, "qa-user", "qa-chat", "qa-scope", "qa-x", T),
        None,
        "single use"
    );
}
