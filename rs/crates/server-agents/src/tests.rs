#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
use super::*;

const A: &str = "qa-user-a";
const B: &str = "qa-user-b";

fn store() -> (tempfile::TempDir, Store) {
    let d = tempfile::tempdir().unwrap();
    let s = Store::open(d.path()).unwrap();
    (d, s)
}

#[test]
fn user_b_never_reads_or_changes_user_as_rows() {
    let (_d, s) = store();
    let run = s
        .create_run(A, "brief", "manual", "brief", "QA brief", 1000)
        .unwrap()
        .unwrap();
    let item = s
        .add_feed(
            A,
            NewFeed {
                run_id: Some(&run),
                kind: "briefing",
                channel: "brief",
                title: "QA",
                body: &json!({"points":["x"]}),
            },
            1000,
        )
        .unwrap();
    s.audit(
        A,
        1000,
        &Audit {
            run_id: Some(&run),
            actor: "user",
            action: "run.start",
            target: None,
            outcome: "ok",
            detail_code: None,
        },
    )
    .unwrap();
    assert!(s.run(B, &run).unwrap().is_none());
    assert!(s.runs(B, None, None, 50).unwrap().is_empty());
    assert!(s.events(B, &run).unwrap().is_empty());
    assert!(s.feed(B, None, None, 50).unwrap().is_empty());
    assert!(s.audit_entries(B, None, 50).unwrap().is_empty());
    assert!(!s.mark_feed(B, &item, false, 2000).unwrap());
    assert!(!s.mark_feed(B, &item, true, 2000).unwrap());
    assert_eq!(s.archive(B, &run, true).unwrap(), None);
    assert!(!s.set_state(B, &run, "running", None, 2000).unwrap());
    assert!(!s.finish(B, &run, "cancelled", None, 2000).unwrap());
    assert!(s
        .states_of(B, std::slice::from_ref(&run))
        .unwrap()
        .is_empty());
    assert_eq!(s.counts(B).unwrap(), (0, 0, 0));
    // A's rows are untouched by B's attempts.
    assert_eq!(s.run(A, &run).unwrap().unwrap().state, "queued");
    assert_eq!(s.feed(A, None, None, 50).unwrap()[0].read_at, None);
}

#[test]
fn one_run_at_a_time_per_deployment_and_paused_refuses() {
    let (_d, s) = store();
    let r = s
        .create_run(A, "brief", "manual", "brief", "t", 1)
        .unwrap()
        .unwrap();
    assert_eq!(
        s.create_run(B, "brief", "manual", "brief", "t", 2).unwrap(),
        Err(Refusal::Busy)
    );
    assert_eq!(
        s.create_run(A, "brief", "manual", "brief", "t", 2).unwrap(),
        Err(Refusal::Busy)
    );
    assert!(s.finish(A, &r, "done", None, 3).unwrap());
    assert!(
        !s.finish(A, &r, "failed", Some("x"), 4).unwrap(),
        "an ended run stays ended"
    );
    let mut set = s.settings(B).unwrap();
    set.paused = true;
    s.put_settings(B, &set).unwrap();
    assert_eq!(
        s.create_run(B, "brief", "manual", "brief", "t", 5).unwrap(),
        Err(Refusal::Paused)
    );
    assert!(s
        .create_run(A, "brief", "manual", "brief", "t", 5)
        .unwrap()
        .is_ok());
}

#[test]
fn caps_refuse_new_runs_for_the_utc_day() {
    let (_d, s) = store();
    let now = 10 * 86_400_000 + 5_000;
    let r = s
        .create_run(A, "brief", "manual", "brief", "t", now)
        .unwrap()
        .unwrap();
    s.add_tokens(A, &r, 200_000, 100_000).unwrap();
    s.finish(A, &r, "done", None, now + 1).unwrap();
    assert_eq!(
        s.create_run(A, "brief", "manual", "brief", "t", now + 2)
            .unwrap(),
        Err(Refusal::Cap)
    );
    // The admin's deployment cap covers every user.
    assert_eq!(
        s.create_run(B, "brief", "manual", "brief", "t", now + 2)
            .unwrap(),
        Err(Refusal::Cap)
    );
    // The next UTC day starts again.
    assert!(s
        .create_run(A, "brief", "manual", "brief", "t", now + 86_400_000)
        .unwrap()
        .is_ok());
}

#[test]
fn restart_marks_queued_and_running_runs_interrupted() {
    let d = tempfile::tempdir().unwrap();
    let id = {
        let s = Store::open(d.path()).unwrap();
        let id = s
            .create_run(A, "brief", "manual", "brief", "t", 1)
            .unwrap()
            .unwrap();
        assert!(s.set_state(A, &id, "running", None, 2).unwrap());
        id
    };
    let s = Store::open(d.path()).unwrap();
    assert_eq!(s.recover(9).unwrap(), 1);
    let run = s.run(A, &id).unwrap().unwrap();
    assert_eq!(run.state, "interrupted");
    assert_eq!(run.error_code.as_deref(), Some("restart"));
    assert_eq!(run.ended_at, Some(9));
    assert_eq!(s.recover(10).unwrap(), 0);
}

#[test]
fn a_newer_schema_is_refused_unchanged() {
    let d = tempfile::tempdir().unwrap();
    {
        let c = Connection::open(d.path().join(FILE)).unwrap();
        c.pragma_update(None, "user_version", SCHEMA + 1).unwrap();
    }
    assert_eq!(Store::open(d.path()).err(), Some(Error::SchemaTooNew));
}

#[test]
fn archive_only_ended_runs_and_filter() {
    let (_d, s) = store();
    let r = s
        .create_run(A, "brief", "manual", "brief", "t", 1)
        .unwrap()
        .unwrap();
    assert_eq!(s.archive(A, &r, true).unwrap(), Some(false));
    s.finish(A, &r, "done", None, 2).unwrap();
    assert_eq!(s.archive(A, &r, true).unwrap(), Some(true));
    assert!(s.runs(A, None, Some(false), 50).unwrap().is_empty());
    assert_eq!(s.runs(A, None, Some(true), 50).unwrap().len(), 1);
    assert_eq!(s.runs(A, Some("done"), None, 50).unwrap().len(), 1);
}

#[test]
fn feed_read_dismiss_counts_and_cursor() {
    let (_d, s) = store();
    let a = s
        .add_feed(
            A,
            NewFeed {
                run_id: None,
                kind: "update",
                channel: "brief",
                title: "one",
                body: &json!({}),
            },
            100,
        )
        .unwrap();
    let b = s
        .add_feed(
            A,
            NewFeed {
                run_id: None,
                kind: "update",
                channel: "other",
                title: "two",
                body: &json!({}),
            },
            200,
        )
        .unwrap();
    assert_eq!(s.counts(A).unwrap().0, 2);
    assert!(s.mark_feed(A, &a, false, 300).unwrap());
    assert!(s.mark_feed(A, &a, false, 400).unwrap());
    assert_eq!(s.feed(A, None, None, 50).unwrap()[1].read_at, Some(300));
    assert!(s.mark_feed(A, &b, true, 500).unwrap());
    let left = s.feed(A, None, None, 50).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].id, a);
    assert_eq!(s.counts(A).unwrap().0, 0);
    assert_eq!(s.feed(A, Some("other"), None, 50).unwrap().len(), 0);
    assert_eq!(s.feed(A, None, Some(100), 50).unwrap().len(), 0);
}

#[test]
fn prune_drops_old_feed_and_runs_beyond_the_newest_200() {
    let (_d, s) = store();
    for i in 0..205 {
        let r = s
            .create_run(A, "brief", "manual", "brief", "t", i)
            .unwrap()
            .unwrap();
        s.append_event(
            A,
            &r,
            i,
            NewEvent {
                event: "step.started",
                step: Some("x"),
                ..Default::default()
            },
        )
        .unwrap();
        s.finish(A, &r, "done", None, i).unwrap();
    }
    s.add_feed(
        A,
        NewFeed {
            run_id: None,
            kind: "update",
            channel: "brief",
            title: "old",
            body: &json!({}),
        },
        0,
    )
    .unwrap();
    s.prune(KEEP_FEED_MS + 10).unwrap();
    assert_eq!(s.runs(A, None, None, 1000).unwrap().len(), 200);
    assert!(s.feed(A, None, None, 50).unwrap().is_empty());
}

#[test]
fn admin_defaults_off_and_round_trips() {
    let (_d, s) = store();
    let a = s.admin().unwrap();
    assert!(!a.enabled && a.allowed_users.is_empty() && !a.allows(A));
    s.put_admin(&Admin {
        enabled: true,
        global_token_cap: 1000,
        allowed_users: vec![A.into()],
    })
    .unwrap();
    let a = s.admin().unwrap();
    assert!(a.allows(A) && !a.allows(B));
    assert!(valid_allowed_users(&[A.into()]));
    assert!(!valid_allowed_users(&["a b".into()]));
    assert!(!valid_allowed_users(&[String::new()]));
}

#[test]
fn ids_are_32_hex() {
    let id = new_id();
    assert!(id_shaped(&id));
    assert!(!id_shaped("../etc"));
    assert_ne!(new_id(), id);
}

#[test]
fn finish_with_feed_posts_only_while_the_run_is_active() {
    let (_d, s) = store();
    let id = s
        .create_run("a", "brief", "manual", "brief", "t", 1_000)
        .unwrap()
        .unwrap();
    let body = serde_json::json!({"body": "x"});
    let item = || NewFeed {
        run_id: Some(&id),
        kind: "briefing",
        channel: "brief",
        title: "t",
        body: &body,
    };
    assert!(s.finish_with_feed("a", &id, item(), 2_000).unwrap());
    assert_eq!(s.run("a", &id).unwrap().unwrap().state, "done");
    assert_eq!(s.feed("a", None, None, 10).unwrap().len(), 1);
    // Ended already: nothing more is posted.
    assert!(!s.finish_with_feed("a", &id, item(), 3_000).unwrap());
    assert_eq!(s.feed("a", None, None, 10).unwrap().len(), 1);
    // An interrupted run posts nothing.
    let other = s
        .create_run("a", "brief", "manual", "brief", "t", 4_000)
        .unwrap()
        .unwrap();
    s.recover(5_000).unwrap();
    let item2 = NewFeed {
        run_id: Some(&other),
        kind: "briefing",
        channel: "brief",
        title: "t",
        body: &body,
    };
    assert!(!s.finish_with_feed("a", &other, item2, 6_000).unwrap());
    assert_eq!(s.feed("a", None, None, 10).unwrap().len(), 1);
}

#[test]
fn supersede_ends_only_runs_waiting_for_a_model() {
    let (_d, s) = store();
    let waiting = s
        .create_run("a", "brief", "manual", "brief", "t", 1_000)
        .unwrap()
        .unwrap();
    assert!(s
        .set_state("a", &waiting, "queued", Some("no-model"), 1_100)
        .unwrap());
    let ended = s.supersede_waiting(2_000).unwrap();
    assert_eq!(ended, vec![("a".to_owned(), waiting.clone())]);
    let run = s.run("a", &waiting).unwrap().unwrap();
    assert_eq!(
        (run.state.as_str(), run.error_code.as_deref()),
        ("cancelled", Some("superseded"))
    );
    // Busy or running runs are not touched.
    let busy = s
        .create_run("b", "brief", "manual", "brief", "t", 3_000)
        .unwrap()
        .unwrap();
    assert!(s
        .set_state("b", &busy, "queued", Some("busy"), 3_100)
        .unwrap());
    assert!(s.supersede_waiting(4_000).unwrap().is_empty());
    assert_eq!(s.run("b", &busy).unwrap().unwrap().state, "queued");
}
