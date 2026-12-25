//! Messages that wait for their turn (code goes on, step B1). Nobody reads anything in these tests
//! while a message waits: the page is closed. What the host does ([`run_due`]) is asked for by name, so
//! a message that must not run is one that is not due.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use crate::waiting::{finished_change, git, id_of, resolved, Act, World, PROJECT};
use code_harness::executor::Fail;
use code_harness::service::{Project, Ran, Service, MAX_QUEUED};
use js_json::{wtf16, JValue};

fn body(text: &str) -> JValue {
    wtf16::parse(text).unwrap()
}

fn start(w: &World, server: &Service, project: &str, body: &JValue) -> Result<JValue, Fail> {
    let record = JValue::obj([("id", JValue::Str(project.into()))]);
    let project = Project {
        id: project,
        record: &record,
    };
    let resolve = || Ok(resolved());
    server.start(&w.tenant, Some("qa-user"), &project, &resolve, body)
}

fn first(w: &World, server: &Service) -> String {
    let made = start(
        w,
        server,
        PROJECT,
        &body(r#"{"repository":"qa-repo","prompt":"QA: tidy the notes."}"#),
    );
    made.unwrap().get("taskId").as_str().unwrap().to_string()
}

fn add(w: &World, server: &Service, task: &str, n: usize) -> Result<JValue, Fail> {
    let text = format!(
        r#"{{"queue":"add","repository":"qa-repo","prompt":"QA: message {n}.","continues":"{task}","messageId":"qa-message-{n}"}}"#
    );
    server.queue(&w.tenant, PROJECT, &body(&text))
}

fn say(w: &World, server: &Service, task: &str, what: &str) -> Result<JValue, Fail> {
    let text = format!(r#"{{"queue":{what},"continues":"{task}"}}"#);
    server.queue(&w.tenant, PROJECT, &body(&text))
}

/// The host's part: starts what is due, says what became of it, and gives the new tasks.
fn run_due(w: &World, server: &Service) -> Vec<String> {
    let mut made = Vec::new();
    for due in server.queue_next(&w.tenant) {
        let ran = match start(w, server, &due.project_id, &due.body) {
            Ok(v) => {
                made.push(v.get("taskId").as_str().unwrap().to_string());
                Ran::Started
            }
            Err(e) => Ran::Refused(e),
        };
        server.queue_answer(&w.tenant, &due, ran);
    }
    made
}

/// `held` and the texts that wait.
fn queue(w: &World, server: &Service, chain: &str) -> (Option<String>, Vec<String>) {
    let view = server.queue_view(&w.tenant, PROJECT, chain);
    let JValue::Arr(messages) = view.get("messages") else {
        panic!("{view:?}")
    };
    let texts = messages
        .iter()
        .map(|m| m.get("text").as_str().unwrap().to_string())
        .collect();
    (view.get("held").as_str().map(str::to_string), texts)
}

fn code(r: Result<JValue, Fail>) -> String {
    let e = r.unwrap_err();
    e.result.get("code").as_str().unwrap_or("").to_string()
}

fn writes(name: &'static str) -> Vec<Act> {
    vec![Act::Write(name), Act::Commit]
}

fn asks() -> Vec<Act> {
    vec![Act::Ask("npm test")]
}

#[test]
fn a_queued_message_runs_after_the_task_with_the_page_closed() {
    let w = World::new(false, 60_000, vec![asks(), writes("B.md"), writes("C.md")]);
    let server = w.server();
    let one = first(&w, &server);
    let card = w.live_card(&server, &one);
    let added = add(&w, &server, &one, 1).unwrap();
    assert_eq!(added.get("position").as_num(), Some(1.0));
    add(&w, &server, &one, 2).unwrap();
    assert!(run_due(&w, &server).is_empty(), "the task is still at work");
    w.answer(&server, &one, "deny", &card).unwrap();
    w.ended(&one);
    let two = run_due(&w, &server);
    assert_eq!(two.len(), 1, "one after the other");
    assert_eq!(w.ended(&two[0]).status.as_str(), Some("completed"));
    let three = run_due(&w, &server);
    w.ended(&three[0]);
    assert!(run_due(&w, &server).is_empty());
    let seen = w.seen.lock().unwrap();
    assert!(seen.prompts[1].contains("QA: message 1.") && seen.prompts[2].contains("QA: message 2."));
    let files = git(&w.repo(), &["ls-tree", "--name-only", &format!("noevia/task-{one}")]);
    assert_eq!(files.lines().collect::<Vec<_>>(), ["B.md", "C.md", "a.txt"], "one branch");
}

/// The server ends at the worst moment: the task is made, the queue does not know it yet.
#[test]
fn a_queue_survives_a_restart_and_runs_once() {
    let w = World::new(false, 60_000, vec![finished_change(), writes("B.md")]);
    let server = w.server();
    let one = first(&w, &server);
    w.ended(&one);
    add(&w, &server, &one, 1).unwrap();
    let server = w.server();
    assert_eq!(queue(&w, &server, &one).1, ["QA: message 1."]);
    let due = server.queue_next(&w.tenant);
    let made = start(&w, &server, PROJECT, &due[0].body).unwrap();
    w.ended(made.get("taskId").as_str().unwrap());
    let server = w.server();
    let again = run_due(&w, &server);
    assert_eq!(again, [made.get("taskId").as_str().unwrap()], "the same task");
    assert!(run_due(&w, &server).is_empty());
    assert_eq!(queue(&w, &server, &one).1.len(), 0);
    assert_eq!(w.seen.lock().unwrap().prompts.len(), 2, "it ran once");
}

#[test]
fn a_question_holds_the_queue() {
    let w = World::new(true, 60_000, vec![finished_change(), writes("B.md")]);
    let server = w.server();
    let one = first(&w, &server);
    let card = w.parked(&one);
    add(&w, &server, &one, 1).unwrap();
    assert!(run_due(&w, &server).is_empty());
    assert_eq!(queue(&w, &server, &one).0.as_deref(), Some("question"));
    let lifted = say(&w, &server, &one, r#""go_on""#);
    assert_eq!(code(lifted), "not_held", "only his answer ends it");
    w.answer(&server, &one, "approve", &id_of(&card)).unwrap();
    assert_eq!(run_due(&w, &server).len(), 1);
}

/// Stop, a failure and a no hold it, over a restart too, until he says so, and then only this once.
#[test]
fn a_stop_a_failure_and_a_no_hold_the_queue_until_he_says_go_on() {
    for why in ["stopped", "failed", "declined"] {
        let turns = match why {
            "declined" => vec![finished_change(), asks()],
            _ => vec![asks(), asks()],
        };
        let w = World::new(why == "declined", 60_000, turns);
        let mut server = w.server();
        let one = first(&w, &server);
        add(&w, &server, &one, 1).unwrap();
        add(&w, &server, &one, 2).unwrap();
        match why {
            "stopped" => {
                w.live_card(&server, &one);
                server.cancel(&w.tenant, PROJECT, &one).unwrap();
                w.ended(&one);
            }
            "failed" => {
                w.live_card(&server, &one);
                server = w.server();
                server.facts(&w.tenant).unwrap();
            }
            _ => {
                let card = w.parked(&one);
                w.answer(&server, &one, "deny", &id_of(&card)).unwrap();
            }
        }
        assert!(run_due(&w, &server).is_empty(), "{why}");
        let server = w.server();
        assert!(run_due(&w, &server).is_empty(), "{why}, after a restart");
        assert_eq!(queue(&w, &server, &one).0.as_deref(), Some(why));
        // The cut-off task never saved its work: that is asked about before anything runs.
        let said = r#""go_on","startFresh":true"#;
        say(&w, &server, &one, said).unwrap();
        let two = run_due(&w, &server);
        assert_eq!(two.len(), 1, "{why}");
        w.live_card(&server, &two[0]);
        server.cancel(&w.tenant, PROJECT, &two[0]).unwrap();
        w.ended(&two[0]);
        assert!(run_due(&w, &server).is_empty(), "his word was for one task");
        assert_eq!(queue(&w, &server, &one).1, ["QA: message 2."]);
    }
}

#[test]
fn missing_work_holds_the_queue_and_is_named() {
    let w = World::new(false, 60_000, vec![finished_change(), writes("B.md")]);
    let server = w.server();
    let one = first(&w, &server);
    w.ended(&one);
    git(&w.repo(), &["branch", "-q", "-D", &format!("noevia/task-{one}")]);
    add(&w, &server, &one, 1).unwrap();
    assert!(run_due(&w, &server).is_empty());
    assert!(run_due(&w, &server).is_empty(), "not tried over and over");
    assert_eq!(queue(&w, &server, &one).0.as_deref(), Some("branch_gone"));
    say(&w, &server, &one, r#""go_on""#).unwrap();
    assert!(run_due(&w, &server).is_empty(), "he did not agree to that");
    assert_eq!(queue(&w, &server, &one).0.as_deref(), Some("branch_gone"));
    say(&w, &server, &one, r#""go_on","startFresh":true"#).unwrap();
    assert_eq!(run_due(&w, &server).len(), 1);
}

#[test]
fn a_waiting_message_can_be_changed_or_taken_back_until_it_begins() {
    let w = World::new(false, 60_000, vec![finished_change(), writes("B.md")]);
    let server = w.server();
    let one = first(&w, &server);
    w.ended(&one);
    add(&w, &server, &one, 1).unwrap();
    add(&w, &server, &one, 2).unwrap();
    let change = r#""change","messageId":"qa-message-1","prompt":"QA: better words.""#;
    say(&w, &server, &one, change).unwrap();
    let remove = |n: u8| format!(r#""remove","messageId":"qa-message-{n}""#);
    let back = say(&w, &server, &one, &remove(2)).unwrap();
    assert_eq!(back.get("message").get("text").as_str(), Some("QA: message 2."));
    assert_eq!(code(say(&w, &server, &one, &remove(2))), "not_found");
    let due = server.queue_next(&w.tenant);
    for what in [change, &remove(1)] {
        assert_eq!(code(say(&w, &server, &one, what)), "begun");
    }
    let made = start(&w, &server, PROJECT, &due[0].body).unwrap();
    server.queue_answer(&w.tenant, &due[0], Ran::Started);
    assert_eq!(code(say(&w, &server, &one, &remove(1))), "begun", "also later");
    w.ended(made.get("taskId").as_str().unwrap());
    assert!(w.seen.lock().unwrap().prompts[1].contains("QA: better words."));
}

#[test]
fn the_same_message_waits_once_and_ten_are_enough() {
    let w = World::new(false, 60_000, vec![asks()]);
    let server = w.server();
    let one = first(&w, &server);
    w.live_card(&server, &one);
    let ok: Vec<bool> = std::thread::scope(|s| {
        let all: Vec<_> = (0..4)
            .map(|_| s.spawn(|| add(&w, &server, &one, 1).unwrap().get("already").truthy()))
            .collect();
        all.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert_eq!(ok.iter().filter(|already| !**already).count(), 1);
    for n in 2..=MAX_QUEUED {
        add(&w, &server, &one, n).unwrap();
    }
    assert_eq!(code(add(&w, &server, &one, 99)), "queue_full");
    assert_eq!(queue(&w, &server, &one).1.len(), MAX_QUEUED);
    server.cancel(&w.tenant, PROJECT, &one).unwrap();
    w.ended(&one);
}

/// Another project neither reads, changes nor adds to it.
#[test]
fn a_queue_belongs_to_its_project() {
    let w = World::new(false, 60_000, vec![finished_change()]);
    let server = w.server();
    let one = first(&w, &server);
    w.ended(&one);
    add(&w, &server, &one, 1).unwrap();
    for what in [
        r#""add","messageId":"qa-message-7","prompt":"QA: mine.""#,
        r#""remove","messageId":"qa-message-1""#,
        r#""go_on""#,
    ] {
        let text = body(&format!(r#"{{"queue":{what},"continues":"{one}"}}"#));
        let refused = server.queue(&w.tenant, "qa-other", &text).unwrap_err();
        assert_eq!(refused.status, Some(404), "{what}");
    }
    let seen = server.queue_view(&w.tenant, "qa-other", &one);
    assert_eq!(seen.get("messages"), &JValue::Arr(Vec::new()));
    assert_eq!(queue(&w, &server, &one).1, ["QA: message 1."]);
}

/// The Diary lock: it waits, says so, and runs when the lock is off.
#[test]
fn a_locked_diary_holds_the_queue() {
    let w = World::new(false, 60_000, vec![finished_change(), writes("B.md")]);
    let server = w.server();
    let one = first(&w, &server);
    w.ended(&one);
    add(&w, &server, &one, 1).unwrap();
    for due in server.queue_next(&w.tenant) {
        server.queue_answer(&w.tenant, &due, Ran::Locked);
    }
    assert_eq!(queue(&w, &server, &one).0.as_deref(), Some("locked"));
    assert_eq!(run_due(&w, &server).len(), 1, "it is tried again by itself");
}
