//! A finished task takes another message (code goes on, step A1): a new task in the same chain, on the
//! same branch, told what was said before. Where the work is no longer what it was, that is said
//! before anything runs, and nothing of his is ever moved, reset or lost.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use crate::waiting::{finished_change, git, id_of, resolved, until, Act, World, PROJECT};
use code_harness::executor::Fail;
use code_harness::service::{Project, Service};
use js_json::{wtf16, JValue};
use std::time::Duration;

/// One message; `more` is the rest of its body, from the comma on.
fn send(w: &World, server: &Service, project: &str, say: &str, more: &str) -> Result<JValue, Fail> {
    let record = JValue::obj([("id", JValue::Str(project.into()))]);
    let project = Project {
        id: project,
        record: &record,
    };
    let body = format!(
        r#"{{"repository":"qa-repo","prompt":"{say}","capabilities":["read_repository","edit_file","execute_command"]{more}}}"#
    );
    server.start(
        &w.tenant,
        Some("qa-user"),
        &project,
        &|| Ok(resolved()),
        &wtf16::parse(&body).unwrap(),
    )
}

fn first(w: &World, server: &Service) -> String {
    let made = send(w, server, PROJECT, "QA: tidy the notes.", "").unwrap();
    let task = task_of(&made);
    w.ended(&task);
    task
}

fn after(task: &str) -> String {
    format!(r#","continues":"{task}""#)
}

fn next(w: &World, server: &Service, task: &str, more: &str) -> Result<JValue, Fail> {
    let more = format!("{}{more}", after(task));
    send(w, server, PROJECT, "QA: now add B.", &more)
}

fn task_of(v: &JValue) -> String {
    v.get("taskId").as_str().unwrap().to_string()
}

fn code(r: Result<JValue, Fail>) -> String {
    let e = r.unwrap_err();
    assert_eq!(e.status, Some(409), "{e:?}");
    e.result.get("code").as_str().unwrap().to_string()
}

fn branch(task: &str) -> String {
    format!("noevia/task-{task}")
}

fn tasks(w: &World) -> usize {
    std::fs::read_dir(std::path::Path::new(&w.tenant).join("jobs"))
        .unwrap()
        .count()
}

fn workspace(w: &World, server: &Service, task: &str) -> JValue {
    server.chain(&w.tenant, PROJECT, task).unwrap().1
}

fn adds_b() -> Vec<Act> {
    vec![Act::Write("B.md"), Act::Commit]
}

#[test]
fn the_next_message_works_on_the_same_branch() {
    let w = World::new(false, 60_000, vec![finished_change(), adds_b()]);
    let server = w.server();
    let one = first(&w, &server);
    let before = std::fs::read(w.journal(&one)).unwrap();
    let made = next(&w, &server, &one, "").unwrap();
    let two = task_of(&made);
    assert_ne!(one, two);
    assert_eq!(made.get("from").as_str(), Some("branch"));
    assert_eq!(made.get("branch").as_str(), Some(branch(&one).as_str()));
    assert_eq!(made.get("chain").as_str(), Some(one.as_str()));
    assert_eq!(made.get("told").get("messages").as_num(), Some(1.0));
    assert_eq!(w.ended(&two).status.as_str(), Some("completed"));
    let files = git(&w.repo(), &["ls-tree", "--name-only", &branch(&one)]);
    assert_eq!(
        files.lines().collect::<Vec<_>>(),
        ["B.md", "NEW.md", "a.txt"]
    );
    let count = ["rev-list", "--count", &branch(&one)];
    assert_eq!(git(&w.repo(), &count), "3", "only new commits");
    assert_eq!(
        std::fs::read(w.journal(&one)).unwrap(),
        before,
        "finished stays finished"
    );
    // What was said is there, quoted, and the new message is the task.
    let prompt = w.seen.lock().unwrap().prompts[1].clone();
    assert!(prompt.contains("> QA: tidy the notes."), "{prompt}");
    assert!(prompt.contains(r"Task:\nQA: now add B."), "{prompt}");
    // Each task shows its own change.
    let change = server.changes(&w.tenant, PROJECT, &two).unwrap();
    let JValue::Arr(files) = change.get("files") else {
        panic!("{change:?}")
    };
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].get("path").as_str(), Some("B.md"));
    // The whole chain from any of its tasks.
    for any in [&one, &two] {
        let (jobs, _) = server.chain(&w.tenant, PROJECT, any).unwrap();
        let ids: Vec<_> = jobs.iter().map(|j| j.id.as_str().unwrap()).collect();
        assert_eq!(ids, [one.as_str(), two.as_str()]);
    }
}

#[test]
fn a_merged_branch_starts_from_main_with_the_conversation() {
    let w = World::new(false, 60_000, vec![finished_change(), adds_b()]);
    let server = w.server();
    let one = first(&w, &server);
    git(&w.repo(), &["merge", "-q", "--ff-only", &branch(&one)]);
    let main = git(&w.repo(), &["rev-parse", "main"]);
    assert_eq!(
        workspace(&w, &server, &one).get("merged"),
        &JValue::Bool(true)
    );
    let made = next(&w, &server, &one, "").unwrap();
    let two = task_of(&made);
    assert_eq!(made.get("from").as_str(), Some("main"));
    assert_eq!(made.get("branch").as_str(), Some(branch(&two).as_str()));
    w.ended(&two);
    let parent = git(&w.repo(), &["rev-parse", &format!("{}^", branch(&two))]);
    assert_eq!(parent, main);
    let prompt = w.seen.lock().unwrap().prompts[1].clone();
    assert!(prompt.contains("in main now") && prompt.contains("> QA: tidy the notes."));
}

#[test]
fn a_squashed_branch_is_recognised_and_a_moved_main_is_not_taken_for_one() {
    let w = World::new(false, 60_000, vec![finished_change(), adds_b(), adds_b()]);
    let server = w.server();
    let one = first(&w, &server);
    let r = w.repo();
    std::fs::write(r.join("his.md"), "his\n").unwrap();
    git(&r, &["add", "his.md"]);
    git(&r, &["commit", "-qm", "His own"]);
    let stands = workspace(&w, &server, &one);
    assert_eq!(stands.get("baseMoved"), &JValue::Bool(true));
    assert_eq!(stands.get("merged"), &JValue::Bool(false));
    let made = next(&w, &server, &one, "").unwrap();
    let two = task_of(&made);
    assert_eq!(
        made.get("from").as_str(),
        Some("branch"),
        "nothing by itself"
    );
    w.ended(&two);
    git(&r, &["merge", "-q", "--squash", &branch(&one)]);
    git(&r, &["commit", "-qm", "Squashed"]);
    assert_eq!(
        workspace(&w, &server, &one).get("merged"),
        &JValue::Bool(true)
    );
    let made = next(&w, &server, &two, "").unwrap();
    assert_eq!(made.get("from").as_str(), Some("main"));
    w.ended(&task_of(&made));
}

#[test]
fn a_missing_branch_is_said_before_anything_runs() {
    let w = World::new(false, 60_000, vec![finished_change(), adds_b()]);
    let server = w.server();
    let one = first(&w, &server);
    git(&w.repo(), &["branch", "-q", "-D", &branch(&one)]);
    assert_eq!(
        workspace(&w, &server, &one).get("gone"),
        &JValue::Bool(true)
    );
    assert_eq!(code(next(&w, &server, &one, "")), "branch_gone");
    assert_eq!(tasks(&w), 1, "no task was made");
    let made = next(&w, &server, &one, r#","startFresh":true"#).unwrap();
    assert_eq!(made.get("from").as_str(), Some("main"));
    w.ended(&task_of(&made));
    assert!(w.seen.lock().unwrap().prompts[1].contains("without it"));
}

/// The server ended in the middle of a turn: what was never saved is not passed over in silence, and
/// the folder it is in stays.
#[test]
fn work_that_was_never_saved_is_said_before_anything_runs() {
    let cut = vec![Act::Write("WORK.md"), Act::Ask("npm test")];
    let w = World::new(false, 60_000, vec![cut, adds_b()]);
    let server = w.server();
    let made = send(&w, &server, PROJECT, "QA: tidy the notes.", "").unwrap();
    let one = task_of(&made);
    w.live_card(&server, &one);
    let tree = made.get("workspace").as_str().unwrap().to_string();
    let after_restart = w.server();
    after_restart.facts(&w.tenant).unwrap();
    assert_eq!(w.status(&one), "interrupted");
    assert_eq!(code(next(&w, &after_restart, &one, "")), "work_unsaved");
    let made = next(&w, &after_restart, &one, r#","startFresh":true"#).unwrap();
    w.ended(&task_of(&made));
    let work = std::path::Path::new(&tree).join("WORK.md");
    assert!(work.exists(), "still there to look at");
}

#[test]
fn a_branch_he_has_open_is_left_alone() {
    let w = World::new(false, 60_000, vec![finished_change(), adds_b()]);
    let server = w.server();
    let one = first(&w, &server);
    let tip = git(&w.repo(), &["rev-parse", &branch(&one)]);
    let mine = w.repo().parent().unwrap().join("his-folder");
    git(
        &w.repo(),
        &[
            "worktree",
            "add",
            "-q",
            mine.to_str().unwrap(),
            &branch(&one),
        ],
    );
    let made = next(&w, &server, &one, "").unwrap();
    let two = task_of(&made);
    assert_eq!(made.get("from").as_str(), Some("beside"));
    w.ended(&two);
    assert_eq!(git(&w.repo(), &["rev-parse", &branch(&one)]), tip);
    let parent = git(&w.repo(), &["rev-parse", &format!("{}^", branch(&two))]);
    assert_eq!(parent, tip, "with all the earlier work");
}

/// Nothing is forced: commits the agent rewrote go on a branch of their own.
#[test]
fn a_rewritten_branch_is_saved_beside_the_old_one() {
    let rewrites = vec![Act::Write("B.md"), Act::Amend];
    let w = World::new(false, 60_000, vec![finished_change(), rewrites]);
    let server = w.server();
    let one = first(&w, &server);
    let tip = git(&w.repo(), &["rev-parse", &branch(&one)]);
    let two = task_of(&next(&w, &server, &one, "").unwrap());
    let job = w.ended(&two);
    assert_eq!(job.status.as_str(), Some("completed"));
    // The result and the row name the branch the work is on.
    let own = branch(&two);
    assert_eq!(job.result.get("branch").as_str(), Some(own.as_str()));
    assert_eq!(job.checkpoint.get("branch").as_str(), Some(own.as_str()));
    assert_eq!(git(&w.repo(), &["rev-parse", &branch(&one)]), tip);
    let files = git(&w.repo(), &["ls-tree", "--name-only", &branch(&two)]);
    assert!(files.contains("B.md") && files.contains("NEW.md"));
    // It was given back cleanly, and the page is told the branch the work is on.
    let stands = workspace(&w, &server, &two);
    assert_eq!(stands.get("unsaved"), &JValue::Bool(false));
    assert_eq!(stands.get("branch").as_str(), Some(branch(&two).as_str()));
}

/// The branch goes between the look at it and the claim: the claim itself refuses, too.
#[test]
fn a_claim_never_starts_from_main_in_silence() {
    let w = World::new(false, 60_000, vec![finished_change()]);
    let server = w.server();
    let one = first(&w, &server);
    git(&w.repo(), &["branch", "-q", "-D", &branch(&one)]);
    let spaces = code_workspace::Workspaces::new(code_workspace::Options {
        dir: w.tenant.clone(),
        tree_root: None,
        owner: None,
        noevia: None,
        mode: None,
        epoch: "qa".into(),
        change_max_buffer: None,
    });
    let repo = w.repo();
    let claim = || code_workspace::Claim {
        task_id: "00000000-0000-4000-8000-00000000000a",
        repo_path: repo.to_str().unwrap(),
        ..Default::default()
    };
    let refused = spaces
        .go_on(claim(), std::slice::from_ref(&one), false)
        .unwrap_err();
    assert_eq!(refused.code, Some("branch_gone"));
    let (_, from) = spaces.go_on(claim(), &[one], true).unwrap();
    assert_eq!(from.name(), "main");
}

#[test]
fn two_messages_at_once_give_one_writer() {
    let hold = vec![Act::Ask("npm test")];
    let w = World::new(false, 60_000, vec![finished_change(), hold]);
    let server = w.server();
    let one = first(&w, &server);
    let made: Vec<_> = std::thread::scope(|s| {
        let all: Vec<_> = (0..5)
            .map(|_| s.spawn(|| next(&w, &server, &one, "")))
            .collect();
        all.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let (ok, no): (Vec<_>, Vec<_>) = made.into_iter().partition(Result::is_ok);
    assert_eq!(ok.len(), 1, "{ok:?}");
    for refused in no {
        assert_eq!(code(refused), "not_the_last");
    }
    assert_eq!(tasks(&w), 2);
    let two = task_of(ok[0].as_ref().unwrap());
    w.live_card(&server, &two);
    assert_eq!(code(next(&w, &server, &two, "")), "running");
    server.cancel(&w.tenant, PROJECT, &two).unwrap();
    w.ended(&two);
}

/// The answer to a message got lost and the page sends it again, with the number it gave it.
#[test]
fn the_same_message_twice_makes_one_task() {
    let w = World::new(false, 60_000, vec![finished_change(), adds_b()]);
    let server = w.server();
    let number = r#","messageId":"qa-message-1""#;
    let made: Vec<_> = std::thread::scope(|s| {
        let all: Vec<_> = (0..4)
            .map(|_| s.spawn(|| send(&w, &server, PROJECT, "QA: tidy.", number).unwrap()))
            .collect();
        all.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let one = task_of(&made[0]);
    assert!(made.iter().all(|m| task_of(m) == one), "{made:?}");
    let again = made.iter().filter(|m| m.get("already").truthy()).count();
    assert_eq!(again, 3);
    w.ended(&one);
    let more = r#","messageId":"qa-message-2""#;
    let two = task_of(&next(&w, &server, &one, more).unwrap());
    w.ended(&two);
    // Also when the chain has gone on, and after a restart.
    let server = w.server();
    let late = next(&w, &server, &one, more).unwrap();
    assert_eq!((task_of(&late), tasks(&w)), (two, 2));
    assert_eq!(late.get("continues").as_str(), Some(one.as_str()));
}

#[test]
fn another_project_s_task_cannot_be_continued() {
    let w = World::new(false, 60_000, vec![finished_change()]);
    let server = w.server();
    let one = first(&w, &server);
    let other = send(&w, &server, "qa-other", "QA: go on.", &after(&one));
    assert_eq!(other.unwrap_err().status, Some(404));
    assert_eq!(tasks(&w), 1);
    assert_eq!(
        server
            .chain(&w.tenant, "qa-other", &one)
            .unwrap_err()
            .status,
        Some(404)
    );
}

#[test]
fn nothing_of_another_task_is_in_it() {
    let w = World::new(false, 60_000, vec![finished_change(), adds_b(), vec![]]);
    let server = w.server();
    let one = first(&w, &server);
    let other = send(&w, &server, PROJECT, "QA: words of another task.", "").unwrap();
    w.ended(&task_of(&other));
    let two = task_of(&next(&w, &server, &one, "").unwrap());
    w.ended(&two);
    let prompt = w.seen.lock().unwrap().prompts[2].clone();
    assert!(prompt.contains("> QA: tidy the notes."));
    assert!(!prompt.contains("another task."), "{prompt}");
}

#[test]
fn a_reviewer_reads_only_the_new_change() {
    let w = World::new(true, 60_000, vec![finished_change(), adds_b()]);
    let server = w.server();
    let one = task_of(&send(&w, &server, PROJECT, "QA: tidy the notes.", "").unwrap());
    let card = w.parked(&one);
    assert_eq!(
        code(next(&w, &server, &one, "")),
        "question",
        "his answer first"
    );
    w.answer(&server, &one, "approve", &id_of(&card)).unwrap();
    let two = task_of(&next(&w, &server, &one, "").unwrap());
    w.parked(&two);
    let state = w.reviewed.lock().unwrap()[1].clone();
    assert_eq!(state.get("request").as_str(), Some("QA: now add B."));
    let files = state.get("execution").get("changedFiles").clone();
    assert_eq!(files, JValue::Arr(vec![JValue::Str("B.md".into())]));
    let prompt = w.seen.lock().unwrap().prompts[1].clone();
    assert!(
        prompt.contains("The person accepted the change."),
        "{prompt}"
    );
}

/// "Allow for this task" ends with its task.
#[test]
fn no_yes_crosses_a_message() {
    let asks = || vec![Act::Ask("npm test")];
    let w = World::new(false, 60_000, vec![asks(), asks()]);
    let server = w.server();
    let one = task_of(&send(&w, &server, PROJECT, "QA: test.", "").unwrap());
    let card = w.live_card(&server, &one);
    w.answer(&server, &one, "approve_all", &card).unwrap();
    w.ended(&one);
    let two = task_of(&next(&w, &server, &one, "").unwrap());
    let again = w.live_card(&server, &two);
    w.answer(&server, &two, "deny", &again).unwrap();
    w.ended(&two);
    let seen = w.seen.lock().unwrap();
    assert_eq!(seen.answers, ["npm test: allowed", "npm test: refused"]);
}

/// A task that went on, slept and goes on again is told the same once more.
#[test]
fn a_task_that_slept_still_knows_what_was_said_before() {
    let asks = vec![Act::Write("B.md"), Act::Ask("npm test")];
    let mut w = World::new(false, 60_000, vec![finished_change(), asks, vec![]]);
    let one = first(&w, &w.server());
    w.hold = Duration::from_millis(250);
    let server = w.server();
    let two = task_of(&next(&w, &server, &one, "").unwrap());
    let card = w.parked(&two);
    w.answer(&server, &two, "deny", &id_of(&card)).unwrap();
    w.ended(&two);
    until("the third turn", || {
        w.seen.lock().unwrap().prompts.len() == 3
    });
    let prompt = w.seen.lock().unwrap().prompts[2].clone();
    assert!(prompt.contains("> QA: tidy the notes."), "{prompt}");
    assert!(prompt.contains("The person declined it."));
}

/// He deleted the branch while the question waited: the task does not start over in silence. The
/// question stays, and Stop still works.
#[test]
fn a_sleeping_task_whose_branch_is_gone_says_so_and_starts_nothing() {
    let asks = vec![Act::Write("B.md"), Act::Ask("npm test")];
    let w = World::new(false, 250, vec![asks, vec![]]);
    let server = w.server();
    let one = task_of(&send(&w, &server, PROJECT, "QA: test.", "").unwrap());
    let card = id_of(&w.parked(&one));
    git(&w.repo(), &["branch", "-q", "-D", &branch(&one)]);
    for said in ["approve", "deny"] {
        assert_eq!(code(w.answer(&server, &one, said, &card)), "work_missing");
    }
    assert_eq!(w.status(&one), "waiting_approval");
    assert_eq!(w.seen.lock().unwrap().prompts.len(), 1);
    server.cancel(&w.tenant, PROJECT, &one).unwrap();
    assert_eq!(w.status(&one), "cancelled");
}

const FAILS: &str = "00000000-0000-4000-8000-00000000000f";

/// A message whose start failed left no workspace. The next one goes on from the work before it, and
/// says so: `again` names the failed task or the one before it.
fn goes_on_past(w: &World, server: &Service, one: &str, again: &str) {
    let tip = git(&w.repo(), &["rev-parse", &branch(one)]);
    let made = next(w, server, again, "").unwrap();
    assert_eq!(made.get("from").as_str(), Some("branch"));
    assert_eq!(made.get("branch").as_str(), Some(branch(one).as_str()));
    let three = task_of(&made);
    assert_eq!(w.ended(&three).status.as_str(), Some("completed"));
    let parent = git(&w.repo(), &["rev-parse", &format!("{}^", branch(one))]);
    assert_eq!(parent, tip, "on top of the first task's work");
    let prompt = w.seen.lock().unwrap().prompts.last().unwrap().clone();
    assert!(prompt.contains("holds the work as it was left"), "{prompt}");
    assert!(!prompt.contains("Nothing was changed then"), "{prompt}");
}

fn harness_home(w: &World) -> std::path::PathBuf {
    std::path::Path::new(&w.tenant).join("code-workspaces/.harness-home")
}

/// The disk takes no new folder. He may also go on from the task he sees, the one before the failure.
#[test]
fn a_start_that_found_no_room_does_not_lose_the_work_before_it() {
    for from_failed in [true, false] {
        let w = World::new(false, 60_000, vec![finished_change(), adds_b()]);
        let server = w.server();
        let one = first(&w, &server);
        let home = harness_home(&w);
        std::fs::remove_dir_all(&home).unwrap();
        std::fs::write(&home, "in the way").unwrap();
        w.ids.lock().unwrap().push(FAILS.into());
        next(&w, &server, &one, "").unwrap_err();
        assert_eq!(w.status(FAILS), "failed");
        std::fs::remove_file(&home).unwrap();
        let again = if from_failed { FAILS } else { one.as_str() };
        goes_on_past(&w, &server, &one, again);
    }
}

/// git cannot make the copy.
#[test]
fn a_start_whose_copy_failed_does_not_lose_the_work_before_it() {
    let w = World::new(false, 60_000, vec![finished_change(), adds_b()]);
    let server = w.server();
    let one = first(&w, &server);
    let tree = std::path::Path::new(&w.tenant)
        .join("code-workspaces")
        .join(FAILS);
    std::fs::create_dir_all(tree.join("in the way")).unwrap();
    w.ids.lock().unwrap().push(FAILS.into());
    next(&w, &server, &one, "").unwrap_err();
    assert_eq!(w.status(FAILS), "failed");
    goes_on_past(&w, &server, &one, FAILS);
}

/// The server ended while the copy was made: the task is there, its workspace is not.
#[test]
fn a_start_cut_off_by_a_restart_does_not_lose_the_work_before_it() {
    let w = World::new(false, 60_000, vec![finished_change(), adds_b()]);
    let one = first(&w, &w.server());
    let store = server_projects::task_store::Store::new(
        std::path::Path::new(&w.tenant),
        server_projects::task_store::Options::default(),
    );
    let job = server_projects::task_store::NewJob {
        kind: "code",
        project_id: Some(PROJECT),
        parent_id: None,
        capabilities: &[],
    };
    let two = store.create_next(job, Some(&one), &[]).unwrap();
    let server = w.server();
    server.facts(&w.tenant).unwrap();
    assert_eq!(w.status(&two), "interrupted");
    goes_on_past(&w, &server, &one, &two);
}

/// The same, and the branch is gone: said before anything exists, as without the failed start.
#[test]
fn a_missing_branch_is_said_past_a_failed_start_too() {
    let w = World::new(false, 60_000, vec![finished_change()]);
    let server = w.server();
    let one = first(&w, &server);
    let home = harness_home(&w);
    std::fs::remove_dir_all(&home).unwrap();
    std::fs::write(&home, "in the way").unwrap();
    w.ids.lock().unwrap().push(FAILS.into());
    next(&w, &server, &one, "").unwrap_err();
    std::fs::remove_file(&home).unwrap();
    git(&w.repo(), &["branch", "-q", "-D", &branch(&one)]);
    assert_eq!(code(next(&w, &server, FAILS, "")), "branch_gone");
    assert_eq!(tasks(&w), 2);
}

/// He looks at the work: its branch is the one open in the registered folder.
#[test]
fn with_its_branch_open_in_the_registered_folder_the_work_is_not_denied() {
    let w = World::new(false, 60_000, vec![finished_change(), adds_b()]);
    let server = w.server();
    let one = first(&w, &server);
    git(&w.repo(), &["checkout", "-q", &branch(&one)]);
    let tip = git(&w.repo(), &["rev-parse", "HEAD"]);
    let made = next(&w, &server, &one, "").unwrap();
    assert_eq!(made.get("from").as_str(), Some("beside"));
    let two = task_of(&made);
    w.ended(&two);
    assert_eq!(
        git(&w.repo(), &["rev-parse", "HEAD"]),
        tip,
        "his folder stays"
    );
    let parent = git(&w.repo(), &["rev-parse", &format!("{}^", branch(&two))]);
    assert_eq!(parent, tip);
    let prompt = w.seen.lock().unwrap().prompts[1].clone();
    assert!(prompt.contains("holds the work as it was left"), "{prompt}");
    assert!(!prompt.contains("Nothing was changed then"), "{prompt}");
}

/// A finished Code task's journal as it could stand on a disk, written by hand.
fn planted(tenant: &str, id: &str, project: &str, continues: &str) {
    let jobs = std::path::Path::new(tenant).join("jobs");
    std::fs::create_dir_all(&jobs).unwrap();
    let rows = format!(
        "{{\"job\":\"{id}\",\"seq\":1,\"type\":\"job.created\",\"at\":1,\"data\":{{\"kind\":\"code\",\"projectId\":\"{project}\",\"parentId\":null,\"capabilities\":[],\"continues\":\"{continues}\"}}}}\n{{\"job\":\"{id}\",\"seq\":2,\"type\":\"job.completed\",\"at\":2,\"data\":{{}}}}\n"
    );
    std::fs::write(jobs.join(format!("{id}.jsonl")), rows).unwrap();
}

/// A chain leads only through this project's own tasks of this account. One wrong link ends it: nothing
/// starts, no other task is taken instead, and nothing of the wrong one is told or shown.
#[test]
fn a_chain_with_a_wrong_link_goes_nowhere() {
    let id = |n: u8| format!("00000000-0000-4000-8000-0000000000{n:02}");
    for wrong in ["another project", "another account", "a circle", "damaged"] {
        let w = World::new(false, 60_000, vec![finished_change()]);
        let server = w.server();
        let one = first(&w, &server);
        let (middle, last) = (id(1), id(2));
        planted(&w.tenant, &last, PROJECT, &middle);
        match wrong {
            "another project" => planted(&w.tenant, &middle, "qa-other", &one),
            // It is there, in the other account's own folder, and it is that account's.
            "another account" => {
                let other = w.repo().parent().unwrap().join("other-tenant");
                planted(other.to_str().unwrap(), &middle, PROJECT, &one);
            }
            "a circle" => planted(&w.tenant, &middle, PROJECT, &last),
            _ => {
                planted(&w.tenant, &middle, PROJECT, &one);
                let file = w.journal(&middle);
                let text = std::fs::read_to_string(&file).unwrap();
                let (first, rest) = text.split_once('\n').unwrap();
                std::fs::write(&file, format!("{first}\nnot a row\n{rest}")).unwrap();
            }
        }
        let before = tasks(&w);
        for more in ["", r#","startFresh":true"#] {
            assert_eq!(
                code(next(&w, &server, &last, more)),
                "chain_broken",
                "{wrong}"
            );
        }
        assert_eq!(tasks(&w), before, "{wrong}: no task was made");
        assert_eq!(w.seen.lock().unwrap().prompts.len(), 1, "{wrong}");
        let shown = server.chain(&w.tenant, PROJECT, &last).unwrap_err();
        assert_eq!(shown.result.get("code").as_str(), Some("chain_broken"));
    }
}

/// A run that failed after it saved work asks about that work (noevia#4687). Nothing goes on past the
/// question; his yes leaves the task failed, and the next message goes on with what was saved.
#[test]
fn after_a_failed_run_his_answer_comes_first_and_the_work_goes_on() {
    let mut fails = adds_b();
    fails.push(Act::Fail("QA: the model did not answer."));
    let more = vec![Act::Write("C.md"), Act::Commit];
    let w = World::new(true, 60_000, vec![fails, more]);
    let server = w.server();
    let made = send(&w, &server, PROJECT, "QA: tidy the notes.", "").unwrap();
    let one = task_of(&made);
    let card = id_of(&w.parked(&one));
    assert_eq!(code(next(&w, &server, &one, "")), "question");
    w.answer(&server, &one, "approve", &card).unwrap();
    let job = w.ended(&one);
    assert_eq!(job.status.as_str(), Some("failed"));
    assert_eq!(job.request.as_str(), Some("QA: tidy the notes."));
    let two = task_of(&next(&w, &server, &one, "").unwrap());
    w.parked(&two);
    let files = git(&w.repo(), &["ls-tree", "--name-only", &branch(&one)]);
    assert!(files.contains("B.md") && files.contains("C.md"), "{files}");
    let seen = w.seen.lock().unwrap();
    assert!(seen.prompts[1].contains("The person accepted what it had saved."));
}

/// Lets the next claim fail: no folder can be made.
fn blocked(w: &World) {
    let home = harness_home(w);
    std::fs::create_dir_all(&home).unwrap();
    std::fs::remove_dir_all(&home).unwrap();
    std::fs::write(&home, "in the way").unwrap();
}

const NETWORK: &str = r#","capabilities":["read_repository","edit_file","network"],"domains":["example.com"]"#;

/// Its start failed and he sends the message again, with its number: he hears how it went this time, and
/// once there is room, or the network, it runs. After that the number stands for that task.
#[test]
fn the_same_message_after_a_failed_start_is_tried_again() {
    for grant in [false, true] {
        for goes_on in [false, true] {
            let mut turns = vec![adds_b()];
            if goes_on {
                turns.insert(0, finished_change());
            }
            let mut w = World::new(false, 60_000, turns);
            w.slow = true;
            let server = w.server();
            let number = format!(r#"{NETWORK},"messageId":"qa-message-1""#);
            let one = goes_on.then(|| first(&w, &server));
            let say = || match &one {
                Some(one) => next(&w, &server, one, &number),
                None => send(&w, &server, PROJECT, "QA: add B.", &number),
            };
            if grant {
                w.no_grant.store(true, std::sync::atomic::Ordering::SeqCst);
            } else {
                blocked(&w);
            }
            for _ in 0..2 {
                say().expect_err("it did not start, and says so each time");
            }
            if grant {
                w.no_grant.store(false, std::sync::atomic::Ordering::SeqCst);
            } else {
                std::fs::remove_file(harness_home(&w)).unwrap();
            }
            let made = say().unwrap();
            assert!(!made.get("already").truthy(), "{made:?}");
            let task = task_of(&made);
            assert_eq!(w.ended(&task).status.as_str(), Some("completed"));
            assert_eq!(task_of(&say().unwrap()), task, "now it is that task");
        }
    }
}

/// The server ended before the message's task had started: sent again, it runs.
#[test]
fn the_same_message_after_a_restart_in_its_start_is_tried_again() {
    let w = World::new(false, 60_000, vec![finished_change(), adds_b()]);
    let one = first(&w, &w.server());
    let store = server_projects::task_store::Store::new(
        std::path::Path::new(&w.tenant),
        server_projects::task_store::Options::default(),
    );
    let job = server_projects::task_store::NewJob {
        kind: "code",
        project_id: Some(PROJECT),
        parent_id: None,
        capabilities: &[],
    };
    let number = [("messageId", JValue::Str("qa-message-1".into()))];
    let two = store.create_next(job, Some(&one), &number).unwrap();
    // The copy was there already, and still counts as held.
    let repo = w.repo();
    let me = std::fs::metadata(&repo).unwrap();
    use std::os::unix::fs::MetadataExt;
    let spaces = code_workspace::Workspaces::new(code_workspace::Options {
        dir: w.tenant.clone(),
        tree_root: None,
        owner: Some(code_workspace::Ids {
            uid: me.uid(),
            gid: me.gid(),
        }),
        noevia: None,
        mode: None,
        epoch: "the server that ended".into(),
        change_max_buffer: None,
    });
    let claim = code_workspace::Claim {
        task_id: &two,
        repo_path: repo.to_str().unwrap(),
        ..Default::default()
    };
    spaces.go_on(claim, std::slice::from_ref(&one), false).unwrap();
    let server = w.server();
    let made = next(&w, &server, &one, r#","messageId":"qa-message-1""#).unwrap();
    let three = task_of(&made);
    assert_ne!(three, two);
    assert_eq!(made.get("from").as_str(), Some("branch"), "nothing is missing");
    assert_eq!(w.ended(&three).status.as_str(), Some("completed"));
}

/// The network's no comes after the work copy was made. It locks him out of neither task.
#[test]
fn a_start_without_its_network_does_not_lock_him_out() {
    for from_failed in [true, false] {
        let mut w = World::new(false, 60_000, vec![finished_change(), adds_b()]);
        w.slow = true;
        let server = w.server();
        let one = first(&w, &server);
        w.no_grant.store(true, std::sync::atomic::Ordering::SeqCst);
        w.ids.lock().unwrap().push(FAILS.into());
        next(&w, &server, &one, NETWORK).unwrap_err();
        assert_eq!(w.status(FAILS), "failed");
        let again = if from_failed { FAILS } else { one.as_str() };
        goes_on_past(&w, &server, &one, again);
    }
}

/// Without a user of its own for the agent a task works in the project's own repository, where it could
/// rewrite the earlier branch: said before anything exists. A task of its own starts as ever.
#[test]
fn without_copies_no_task_goes_on() {
    let mut w = World::new(false, 60_000, vec![adds_b()]);
    w.copies = false;
    let server = w.server();
    assert!(!server.goes_on());
    let one = first(&w, &server);
    let tip = git(&w.repo(), &["rev-parse", &branch(&one)]);
    let refused = next(&w, &server, &one, "").unwrap_err();
    assert!(refused.message.contains("Start a new task instead."));
    assert_eq!(refused.result.get("code").as_str(), Some("off"));
    assert_eq!(tasks(&w), 1);
    assert_eq!(git(&w.repo(), &["rev-parse", &branch(&one)]), tip);
}

/// He looks at the work without its branch (`git checkout --detach`). It is not merged by that.
#[test]
fn looking_at_the_work_does_not_merge_it() {
    let w = World::new(false, 60_000, vec![finished_change(), adds_b()]);
    let server = w.server();
    let one = first(&w, &server);
    git(&w.repo(), &["checkout", "-q", "--detach", &branch(&one)]);
    assert_eq!(workspace(&w, &server, &one).get("merged").as_bool(), Some(false));
    let made = next(&w, &server, &one, "").unwrap();
    assert_eq!(made.get("from").as_str(), Some("branch"));
    w.ended(&task_of(&made));
}
