//! Messages that wait for their turn (code goes on, step B1). Nobody reads anything in these tests
//! while a message waits: the page is closed. What the host does ([`run_due`]) is asked for by name, so
//! a message that must not run is one that is not due.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use crate::waiting::{finished_change, git, id_of, resolved, until, Act, World, PROJECT};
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
        let begun = say(&w, &server, &one, what).unwrap_err();
        assert_eq!(begun.result.get("code").as_str(), Some("begun"));
        assert_eq!(begun.result.get("taskId"), &JValue::Null, "not made yet");
    }
    let made = start(&w, &server, PROJECT, &due[0].body).unwrap();
    server.queue_answer(&w.tenant, &due[0], Ran::Started);
    let later = say(&w, &server, &one, &remove(1)).unwrap_err();
    assert_eq!(later.result.get("code").as_str(), Some("begun"));
    assert_eq!(later.result.get("taskId"), made.get("taskId"), "who took it");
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

#[test]
fn a_waiting_message_can_be_moved_and_none_is_lost_or_doubled() {
    let w = World::new(false, 60_000, vec![finished_change(), writes("B.md")]);
    let server = w.server();
    let one = first(&w, &server);
    w.ended(&one);
    for n in 1..=5 {
        add(&w, &server, &one, n).unwrap();
    }
    let to = |n: usize, at: usize| format!(r#""move","messageId":"qa-message-{n}","position":{at}"#);
    let order = |server: &Service| -> String {
        let (_, texts) = queue(&w, server, &one);
        texts.iter().map(|t| t[12..13].to_string()).collect()
    };
    let moved = say(&w, &server, &one, &to(4, 1)).unwrap();
    let JValue::Arr(seen) = moved.get("queue").get("messages") else {
        panic!("{moved:?}")
    };
    assert_eq!(seen[0].get("text").as_str(), Some("QA: message 4."));
    assert_eq!(order(&server), "41235");
    say(&w, &server, &one, &to(4, 99)).unwrap();
    assert_eq!(order(&server), "12354", "past the end is the last place");
    // Many at once: every message is there once.
    std::thread::scope(|s| {
        for n in 1..=5 {
            let (w, server, one, text) = (&w, &server, &one, to(n, 6 - n));
            s.spawn(move || say(w, server, one, &text).unwrap());
        }
    });
    let mut after: Vec<char> = order(&server).chars().collect();
    after.sort_unstable();
    assert_eq!(after.iter().collect::<String>(), "12345");
    // The one that begins cannot be moved, and nothing goes before it.
    let due = server.queue_next(&w.tenant);
    let runs: usize = due[0].message_id[11..].parse().unwrap();
    assert_eq!(code(say(&w, &server, &one, &to(runs, 3))), "begun");
    let other = (1..=5).find(|n| *n != runs).unwrap();
    say(&w, &server, &one, &to(other, 1)).unwrap();
    assert_eq!(order(&server)[..2], format!("{runs}{other}"));
    server.queue_answer(&w.tenant, &due[0], Ran::Locked);
}

/// Fifty newer tasks and a year later: the clean-up leaves the chain with his message alone. When its
/// tasks are gone all the same, the message is kept, shown and can be taken back whole.
#[test]
fn his_words_are_never_dropped_without_him() {
    let w = World::new(false, 60_000, vec![finished_change(), writes("B.md")]);
    let server = w.server();
    let one = first(&w, &server);
    w.ended(&one);
    add(&w, &server, &one, 1).unwrap();
    // Held, so that it waits: he stopped nothing, but the branch is gone.
    git(&w.repo(), &["branch", "-q", "-D", &format!("noevia/task-{one}")]);
    assert!(run_due(&w, &server).is_empty());
    w.pass(24 * 365);
    let made = start(&w, &server, PROJECT, &body(r#"{"repository":"qa-repo","prompt":"QA: other."}"#));
    let other = made.unwrap().get("taskId").as_str().unwrap().to_string();
    w.ended(&other);
    assert!(w.journal(&one).exists(), "the clean-up left the chain alone");
    assert_eq!(queue(&w, &server, &one).1, ["QA: message 1."]);

    std::fs::remove_file(w.journal(&one)).unwrap();
    let server = w.server();
    assert!(run_due(&w, &server).is_empty());
    assert!(run_due(&w, &server).is_empty());
    let left = server.queues_left(&w.tenant, PROJECT);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].get("held").as_str(), Some("chain_gone"));
    assert_eq!(left[0].get("chain").as_str(), Some(one.as_str()));
    assert!(server.queues_left(&w.tenant, "qa-other").is_empty());
    let back = say(&w, &server, &one, r#""remove","messageId":"qa-message-1""#).unwrap();
    assert_eq!(back.get("message").get("text").as_str(), Some("QA: message 1."));
    assert!(server.queues_left(&w.tenant, PROJECT).is_empty());
}

/// A file that cannot be read is no empty queue: nothing is written over it.
#[test]
fn a_damaged_queue_is_not_written_over() {
    let w = World::new(false, 60_000, vec![finished_change()]);
    let server = w.server();
    let one = first(&w, &server);
    w.ended(&one);
    let file = std::path::Path::new(&w.tenant)
        .join("code-queue")
        .join(format!("{one}.json"));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "{ his words, half of them").unwrap();
    assert_eq!(add(&w, &server, &one, 1).unwrap_err().status, Some(503));
    assert!(run_due(&w, &server).is_empty());
    let view = server.queue_view(&w.tenant, PROJECT, &one);
    assert_eq!(view.get("held").as_str(), Some("refused"), "it says so");
    let kept = std::fs::read_to_string(&file).unwrap();
    assert_eq!(kept, "{ his words, half of them");
}

/// The start fails after its task was made: the queue lets go of the message, the task has it whole.
#[test]
fn a_message_whose_start_failed_is_whole_in_its_task() {
    let w = World::new(false, 60_000, vec![finished_change()]);
    let server = w.server();
    let one = first(&w, &server);
    w.ended(&one);
    let long = format!("QA: {}the end.", "many words ".repeat(700));
    let text = format!(
        r#"{{"queue":"add","repository":"qa-repo","prompt":"{long}","continues":"{one}","messageId":"qa-message-1"}}"#
    );
    server.queue(&w.tenant, PROJECT, &body(&text)).unwrap();
    assert_eq!(queue(&w, &server, &one).1, [long.clone()], "read back whole");
    let home = std::path::Path::new(&w.tenant).join("code-workspaces/.harness-home");
    std::fs::remove_dir_all(&home).unwrap();
    std::fs::write(&home, "in the way").unwrap();
    let id = "00000000-0000-4000-8000-00000000000f";
    w.ids.lock().unwrap().push(id.into());
    assert!(run_due(&w, &server).is_empty());
    assert_eq!(w.status(id), "failed");
    assert_eq!(w.job(id).request.as_str(), Some(long.as_str()));
    // From its first row on: the message leaves the queue once that is there, whatever happens next.
    let made = w.rows(id)[0].get("data").get("request").clone();
    assert_eq!(made.as_str(), Some(long.as_str()));
    assert_eq!(queue(&w, &server, &one).1.len(), 0);
}

#[test]
fn a_message_changed_on_two_devices_is_not_lost_in_silence() {
    let w = World::new(false, 60_000, vec![asks()]);
    let server = w.server();
    let one = first(&w, &server);
    w.live_card(&server, &one);
    let added = add(&w, &server, &one, 1).unwrap();
    assert_eq!(added.get("state").as_str(), Some("held"), "it does not come next");
    assert_eq!(added.get("held").as_str(), Some("question"));
    let change = |to: &str, more: &str| {
        format!(r#""change","messageId":"qa-message-1","was":"QA: message 1.","prompt":"{to}"{more}"#)
    };
    let more = r#","capabilities":["read_repository"],"domains":["example.com"]"#;
    say(&w, &server, &one, &change("QA: phone.", more)).unwrap();
    let late = say(&w, &server, &one, &change("QA: desk.", "")).unwrap_err();
    assert_eq!(late.result.get("code").as_str(), Some("changed"));
    let now = late.result.get("message");
    assert_eq!(now.get("text").as_str(), Some("QA: phone."));
    let sites = JValue::Arr(vec![JValue::Str("example.com".into())]);
    assert_eq!(now.get("domains"), &sites);
    server.cancel(&w.tenant, PROJECT, &one).unwrap();
    w.ended(&one);
}

/// "Now": message `n` into the running turn.
fn now(w: &World, server: &Service, task: &str, n: usize) -> JValue {
    let text = format!(
        r#"{{"queue":"now","repository":"qa-repo","prompt":"QA: message {n}.","continues":"{task}","messageId":"qa-message-{n}"}}"#
    );
    server.queue_now(&w.tenant, PROJECT, &body(&text)).unwrap()
}

fn takes(w: &World, server: &Service, task: &str) {
    until("the turn takes messages", || server.takes_now(&w.tenant, task));
}

/// The first message that waits, as the page gets it.
fn front(w: &World, server: &Service, chain: &str) -> JValue {
    let view = server.queue_view(&w.tenant, PROJECT, chain);
    match view.get("messages") {
        JValue::Arr(messages) => messages.first().cloned().unwrap_or(JValue::Null),
        _ => JValue::Null,
    }
}

fn held(w: &World, server: &Service, chain: &str) -> Option<String> {
    queue(w, server, chain).0
}

/// Read in the middle of the turn, it belongs to that task: nothing breaks off, it gets no turn of its
/// own, and the reviewer of the queue's next message is told of it.
#[test]
fn a_message_read_in_the_running_turn_never_runs_again() {
    let turn = vec![Act::Takes(true), Act::Write("B.md"), Act::Commit];
    let w = World::new(false, 60_000, vec![turn, writes("C.md")]);
    let server = w.server();
    let one = first(&w, &server);
    takes(&w, &server, &one);
    // It waited for its turn first.
    add(&w, &server, &one, 1).unwrap();
    let said = now(&w, &server, &one, 1);
    assert_eq!(said.get("state").as_str(), Some("added"), "{said:?}");
    assert_eq!(said.get("at").as_str(), Some("step"));
    assert_eq!(said.get("taskId").as_str(), Some(&*one));
    let job = w.ended(&one);
    assert_eq!(job.added.len(), 1);
    assert_eq!(job.added[0].get("text").as_str(), Some("QA: message 1."));
    assert_eq!(job.added[0].get("state").as_str(), Some("read"));
    assert!(run_due(&w, &server).is_empty(), "not a second time");
    assert!(queue(&w, &server, &one).1.is_empty());
    let again = now(&w, &server, &one, 1);
    assert_eq!(again.get("state").as_str(), Some("read"), "{again:?}");
    let again = add(&w, &server, &one, 1).unwrap();
    assert_eq!(again.get("taskId").as_str(), Some(&*one), "{again:?}");
    add(&w, &server, &one, 2).unwrap();
    let two = run_due(&w, &server);
    w.ended(&two[0]);
    let seen = w.seen.lock().unwrap();
    assert_eq!(seen.taken, ["QA: message 1."]);
    assert_eq!(seen.prompts.len(), 2);
    assert!(seen.prompts[1].contains("the person added:") && seen.prompts[1].contains("> QA: message 1."));
}

/// The turn ended before it was read: it is the next message, before all others, once.
#[test]
fn a_message_that_came_too_late_is_the_next_one() {
    let turn = vec![Act::Takes(false), Act::Write("B.md"), Act::Commit];
    let w = World::new(false, 60_000, vec![turn, writes("C.md"), writes("D.md")]);
    let server = w.server();
    let one = first(&w, &server);
    takes(&w, &server, &one);
    add(&w, &server, &one, 1).unwrap();
    assert_eq!(now(&w, &server, &one, 2).get("state").as_str(), Some("added"));
    assert!(w.ended(&one).added.is_empty(), "the task never read it");
    let next = front(&w, &server, &one);
    assert_eq!(next.get("messageId").as_str(), Some("qa-message-2"));
    assert_eq!(next.get("late").as_bool(), Some(true));
    // And one that finds no running turn at all.
    let said = now(&w, &server, &one, 3);
    assert_eq!(said.get("late").as_bool(), Some(true), "{said:?}");
    let waiting = ["QA: message 3.", "QA: message 2.", "QA: message 1."];
    assert_eq!(queue(&w, &server, &one), (None, waiting.map(String::from).to_vec()));
    let two = run_due(&w, &server);
    w.ended(&two[0]);
    let three = run_due(&w, &server);
    w.ended(&three[0]);
    let seen = w.seen.lock().unwrap();
    assert!(seen.prompts[1].contains("QA: message 3."));
    assert!(seen.prompts[2].contains("QA: message 2."));
}

/// Stop overtook it: his words are still there, whole, with the page closed and after a restart, and
/// nothing but he himself sends them again.
#[test]
fn a_message_a_stop_overtook_waits_for_him() {
    let w = World::new(false, 60_000, vec![vec![Act::Takes(false), Act::Hangs], writes("C.md")]);
    let server = w.server();
    let one = first(&w, &server);
    takes(&w, &server, &one);
    now(&w, &server, &one, 1);
    assert!(queue(&w, &server, &one).1.is_empty(), "the task has it");
    let change = r#""change","messageId":"qa-message-1","prompt":"QA: other words.""#;
    let refused = say(&w, &server, &one, change).unwrap_err();
    assert_eq!(refused.result.get("taskId").as_str(), Some(&*one));
    server.cancel(&w.tenant, PROJECT, &one).unwrap();
    w.ended(&one);
    for server in [server, w.server()] {
        let message = front(&w, &server, &one);
        assert_eq!(message.get("state").as_str(), Some("not_read"));
        assert_eq!(message.get("text").as_str(), Some("QA: message 1."));
        assert_eq!(held(&w, &server, &one).as_deref(), Some("stopped"));
    }
    let server = w.server();
    say(&w, &server, &one, r#""go_on""#).unwrap();
    assert!(run_due(&w, &server).is_empty(), "his go on is not for this one");
    assert_eq!(held(&w, &server, &one).as_deref(), Some("not_read"));
    add(&w, &server, &one, 1).unwrap();
    let two = run_due(&w, &server);
    assert_eq!(two.len(), 1);
    w.ended(&two[0]);
    assert_eq!(w.seen.lock().unwrap().prompts.len(), 2);
}

/// The server ends while the agent has it: it was written down before the agent got it.
#[test]
fn a_message_given_to_a_turn_survives_the_end_of_the_server() {
    let w = World::new(false, 60_000, vec![vec![Act::Takes(false), Act::Hangs]]);
    let old = w.server();
    let one = first(&w, &old);
    takes(&w, &old, &one);
    now(&w, &old, &one, 1);
    let server = w.server();
    assert_eq!(w.status(&one), "interrupted");
    let (why, texts) = queue(&w, &server, &one);
    assert_eq!((why.as_deref(), texts), (Some("failed"), vec!["QA: message 1.".to_string()]));
    old.cancel(&w.tenant, PROJECT, &one).unwrap();
}

/// An agent can only have read what it was given.
#[test]
fn an_agent_cannot_make_a_waiting_message_disappear() {
    let turn = vec![Act::Takes(true), Act::Claims("qa-message-2"), Act::Write("B.md"), Act::Commit];
    let w = World::new(false, 60_000, vec![turn]);
    let server = w.server();
    let one = first(&w, &server);
    takes(&w, &server, &one);
    add(&w, &server, &one, 2).unwrap();
    now(&w, &server, &one, 1);
    assert_eq!(w.ended(&one).added.len(), 1);
    assert_eq!(queue(&w, &server, &one).1, ["QA: message 2."]);
}

/// A task that read it and then slept on a question still knows it when it goes on.
#[test]
fn a_message_read_before_a_sleep_is_not_forgotten() {
    let turn = vec![Act::Takes(true), Act::Ask("npm test")];
    let w = World::new(false, 300, vec![turn, asks()]);
    let server = w.server();
    let one = w.start(&server).unwrap();
    takes(&w, &server, &one);
    now(&w, &server, &one, 1);
    let card = id_of(&w.parked(&one));
    assert!(!server.takes_now(&w.tenant, &one), "nothing runs that could take one");
    w.answer(&server, &one, "approve", &card).unwrap();
    w.ended(&one);
    let seen = w.seen.lock().unwrap();
    assert!(seen.prompts[1].contains("Added while you worked:") && seen.prompts[1].contains("QA: message 1."));
}
