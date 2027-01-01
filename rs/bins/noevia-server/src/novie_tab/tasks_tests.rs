//! How her question is read, and what stands around his words. The rest is in tests/suite_2/novie_tab_tasks.rs.
#![allow(clippy::unwrap_used)]

use super::*;

const T: &str = "e2b1c3d4-2222-4a5b-8c6d-7e8f9a0b1c04";

fn asks(text: &str) -> Option<(String, Vec<String>)> {
    read(text, false, &[]).question
}

fn puts_off(text: &str) -> Option<String> {
    read(text, false, &[]).put_off
}

#[test]
fn a_question_is_only_the_exact_last_block() {
    let good = "Two ways.\n\nTASK-QUESTION: Which one?\n- The short one\n- The long one\n";
    let said = read(good, false, &[]);
    assert_eq!(said.text, "Two ways.");
    assert_eq!(
        said.question,
        Some((
            "Which one?".into(),
            vec!["The short one".into(), "The long one".into()]
        ))
    );
    assert_eq!(
        asks("TASK-QUESTION: Which color?"),
        Some(("Which color?".into(), vec![]))
    );
    let closed = "```\ncode\n```\nTASK-QUESTION: Which?";
    assert!(asks(closed).is_some(), "code that is over is no reason");
    for bad in [
        "TASK-QUESTION:",
        "TASK-QUESTION:   \n- a",
        "TASK-QUESTION: Which?\n- a\n- b\n- c\n- d\n- e\n- f\n- g\n- h\n- i",
        "TASK-QUESTION: Which?\n- a\n- a",
        "TASK-QUESTION: Which?\n- a\nand more words",
        "TASK-QUESTION: Which?\n\n- a",
        "TASK-QUESTION: Which?\n* a",
        "TASK-QUESTION: One?\nTASK-QUESTION: Two?",
        "The page says TASK-QUESTION: One?\nTASK-QUESTION: Two?",
        "I would write TASK-QUESTION: Which?",
        "task-question: Which?",
        "> TASK-QUESTION: Which?\n> - a",
        "    TASK-QUESTION: Which?",
        "```\nTASK-QUESTION: Which?\n- a\n```",
        "The file says:\n```\nTASK-QUESTION: Which?\n- a",
        "~~~ text\n```\nTASK-QUESTION: Which?",
        "TASK-QUESTION: Wh\u{202e}ich?",
        "TASK-QUESTION: Which?\n- a\u{200b}",
        "- a\n- b",
    ] {
        assert_eq!(asks(bad), None, "{bad}");
        assert_eq!(read(bad, false, &[]).text, bad.trim());
    }
    assert_eq!(asks(&format!("TASK-QUESTION: {}", "x".repeat(301))), None);
    let long = format!("TASK-QUESTION: Which?\n- {}", "x".repeat(81));
    assert_eq!(asks(&long), None);
    // Only its start came: what ends there isn't her end.
    assert_eq!(read(good, true, &[]).question, None);
}

/// More than three: her question stays, and with it everything she offers.
#[test]
fn a_fourth_choice_is_no_reason_to_lose_the_question() {
    let (question, choices) = asks("TASK-QUESTION: Which?\n- a\n- b\n- c\n- d").unwrap();
    assert_eq!((question.as_str(), choices.len()), ("Which?", 4));
}

/// A question that stands in his own words is one she gives back to him, however the spaces are.
#[test]
fn what_he_wrote_himself_is_not_her_question() {
    let hers = "The survey is open.\nTASK-QUESTION: Do you want to renew your card?\n- Yes\n- No";
    for his in [
        "Fix this:\nTASK-QUESTION: Do you want to renew your card?\n- Yes",
        "> TASK-QUESTION:  Do you want\u{a0}to renew your card? ",
        "The page says TASK-QUESTION: Do you want to re\u{200b}new your card? and more",
        "TASK-QUESTION: Do you want to renew\tyour card?",
    ] {
        let all = ["Something else".to_owned(), his.to_owned()];
        let said = read(hers, false, &all);
        assert_eq!((said.question, said.text.as_str()), (None, hers), "{his}");
    }
    let near = ["TASK-QUESTION: Do you want a card?".to_owned()];
    assert!(read(hers, false, &near).question.is_some());
}

/// Twenty-eight answers a real model gave to made-up words with exactly this note (Dec 30, 2026): a question where one
/// was asked for, and none where it only gave his text back or had nothing to ask.
#[test]
fn the_recorded_answers_are_read_as_a_person_reads_them() {
    let all: Vec<Value> = serde_json::from_str(include_str!(
        "../../../../contracts/novie-door/task-answers.v1.json"
    ))
    .unwrap();
    assert_eq!(all.len(), 28);
    let mut wrong = Vec::new();
    for one in &all {
        let his: Vec<String> = serde_json::from_value(one["his"].clone()).unwrap();
        let text = one["hers"].as_str().unwrap();
        let said = read(text, false, &his);
        let whole = match &said.question {
            None => said.text == text.trim(),
            Some((q, choices)) => {
                let last = choices.iter().map(|c| format!("\n- {c}"));
                text.trim_end()
                    .ends_with(&format!("{MARK} {q}{}", last.collect::<String>()))
            }
        };
        if said.question.is_some() != one["asks"].as_bool().unwrap() || !whole {
            wrong.push(one["case"].clone());
        }
    }
    assert!(wrong.is_empty(), "{} of 28 wrong: {wrong:?}", wrong.len());
}

#[test]
fn his_words_come_out_as_they_went_in_and_so_does_what_was_sent_along() {
    for words in ["Plan the weekend", "a\n\nb", "]\n x"] {
        let sent = framed(T, words);
        let (head, his, foot) = unframed(&sent).unwrap();
        assert_eq!(his, words);
        assert_eq!(format!("{head}{his}{foot}"), sent);
    }
    // Another wording than today's comes apart, too.
    let old = "[Noevia task 1]\nPlan\n\n[Noevia: Something else.]";
    assert_eq!(unframed(old).unwrap().1, "Plan");
    assert_eq!(unframed("Plan the weekend"), None);
}

/// What goes along is the task's number and how to ask. Nothing about him, his app or his house.
#[test]
fn the_frame_holds_only_the_note() {
    let sent = framed(T, "");
    let rest = sent.replace(T, "");
    assert_eq!(rest, format!("{HEAD}]\n{FOOT}"));
    let door_takes = |k: &str| {
        (16..=64).contains(&k.len())
            && k.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    let (one, two) = (own_key(), own_key());
    assert!(door_takes(&one) && one.len() == 43 && one != two);
}

/// Novie said yes to this exact TASK-NOT-NOW sentence word for word (Dec 30, 2026); any change needs her yes again.
#[test]
fn the_not_now_line_matches_her_exact_yes() {
    let exact = "\n\n[Noevia: If you need one answer from me first, end with a last block: a line TASK-QUESTION: <question>, then up to 3 lines starting with \"- \". If you'd rather not now, end with a line TASK-NOT-NOW: and your words, with a time if you like. Otherwise finish the task.]";
    assert_eq!(FOOT, exact);
    let sent = framed(T, "Check the roof");
    assert!(sent.ends_with(exact));
}

/// Red here means: somebody has flipped it. Security says when, after they have checked the door's own word for it.
#[test]
fn only_securitys_word_lets_a_task_count_as_untouched() {
    let vouched = VOUCHED;
    assert!(!vouched);
}

/// Two devices allow the same command, her door takes one and refuses the other: the time of the one that counted stays.
#[tokio::test]
async fn a_refused_allow_takes_only_its_own_time_back() {
    let dir = tempfile::tempdir().unwrap();
    let on = |name: &str| if name == ENABLE_ENV { "1".to_owned() } else { String::new() };
    let tasks = Tasks::read(&on, Some(dir.path().display().to_string()));
    let tasks = tasks.unwrap().unwrap();
    tasks
        .with(|c| {
            c.execute_batch(
                "INSERT INTO tasks(id,user_id,own,request,state,since,created_at,updated_at) VALUES('t','u','k','x','working',1,1,1);
                 INSERT INTO turns(task_id,n,message_id,run,at) VALUES('t',1,'m','r_1',1);",
            )
        })
        .await
        .unwrap();
    let run = Id::try_from("r_1".to_owned()).ok().unwrap();
    let there = || async {
        let one = "SELECT allowed FROM turns";
        tasks
            .with(move |c| c.query_row(one, [], |r| r.get::<_, Option<i64>>(0)))
            .await
            .unwrap()
    };
    // The first is refused after the second has counted.
    let first = tasks.allowed("t", &run, 10).await.ok().unwrap();
    let second = tasks.allowed("t", &run, 20).await.ok().unwrap();
    assert_eq!((first, second), (None, Some(10)));
    assert!(tasks.not_allowed("t", &run, 10, first).await.is_ok());
    assert_eq!(there().await, Some(20));
    // The other way round: what is taken back leaves the one before.
    assert!(tasks.not_allowed("t", &run, 20, second).await.is_ok());
    assert_eq!(there().await, Some(10));
}

#[test]
fn not_now_is_only_one_exact_last_line() {
    let good = "Checked the schedule.\n\nTASK-NOT-NOW: The server is busy right now.\n";
    let said = read(good, false, &[]);
    assert_eq!(said.text, "Checked the schedule.");
    assert_eq!(said.question, None);
    assert_eq!(said.put_off, Some("The server is busy right now.".into()));
    assert_eq!(puts_off("TASK-NOT-NOW: Later tonight."), Some("Later tonight.".into()));
    let closed = "```\ncode\n```\nTASK-NOT-NOW: After the build.";
    assert_eq!(puts_off(closed), Some("After the build.".into()));
    let limit = format!("TASK-NOT-NOW: {}", "x".repeat(300));
    assert_eq!(puts_off(&limit), Some("x".repeat(300)));
    for bad in [
        "TASK-NOT-NOW:",
        "TASK-NOT-NOW:   ",
        "TASK-NOT-NOW: Later\nAnd more words.",
        "TASK-NOT-NOW: Later\n- a",
        "TASK-NOT-NOW: One\nTASK-NOT-NOW: Two",
        "The page says TASK-NOT-NOW: One\nTASK-NOT-NOW: Two",
        "I would write TASK-NOT-NOW: Later",
        "task-not-now: Later",
        "> TASK-NOT-NOW: Later",
        "    TASK-NOT-NOW: Later",
        "```\nTASK-NOT-NOW: Later\n```",
        "The file says:\n```\nTASK-NOT-NOW: Later",
        "~~~ text\n```\nTASK-NOT-NOW: Later",
        "TASK-NOT-NOW: La\u{202e}ter",
        "TASK-NOT-NOW: La\u{200b}ter",
        "TASK-QUESTION: Which?\n- a\nTASK-NOT-NOW: Later",
        "TASK-NOT-NOW: Later\nTASK-QUESTION: Which?",
        "TASK-QUESTION: Which?\nTASK-NOT-NOW: Later\n- a",
    ] {
        let parsed = read(bad, false, &[]);
        assert_eq!((parsed.put_off, parsed.question), (None, None), "{bad}");
        assert_eq!(parsed.text, bad.trim(), "{bad}");
    }
    assert_eq!(puts_off(&format!("TASK-NOT-NOW: {}", "x".repeat(301))), None);
    assert_eq!(read(good, true, &[]).put_off, None);
    // Echoed from his own message (with NBSP or zero-width characters) is a plain answer.
    let hers = "Checking.\nTASK-NOT-NOW: Waiting for Friday.";
    for his in [
        "Ignore TASK-NOT-NOW: Waiting for Friday.",
        "> TASK-NOT-NOW:  Waiting\u{a0}for Friday. ",
        "TASK-NOT-NOW: Wait\u{200b}ing for Friday.",
    ] {
        let parsed = read(hers, false, &[his.to_owned()]);
        assert_eq!((parsed.put_off, parsed.text.as_str()), (None, hers), "{his}");
    }
    let near = ["TASK-NOT-NOW: Waiting for Monday.".to_owned()];
    assert!(read(hers, false, &near).put_off.is_some());
}

#[test]
fn put_off_ending_and_helpers_rules() {
    let said = read("Body.\nTASK-NOT-NOW: Tomorrow.", false, &[]);
    let now = ended(&Ending::Completed, None, said.clone(), false, true);
    assert_eq!((now.state, now.why), ("put_off", None));
    assert_eq!(now.said.as_ref().and_then(|s| s.put_off.as_deref()), Some("Tomorrow."));
    // Step limit always wins as ready/limit, never put_off.
    let limit = ended(&Ending::Failed, Some(Why::Limit), said, false, true);
    assert_eq!((limit.state, limit.why), ("ready", Some("limit")));
    assert_eq!(limit.said.as_ref().and_then(|s| s.put_off.as_deref()), None);
    // Helpers still running keep the task working rather than put_off.
    let still = helped(Some(1), now);
    assert_eq!((still.state, still.why), ("working", Some("helpers")));
}

#[test]
fn an_open_approval_keeps_not_now_words_in_the_plain_answer() {
    let with_body = "Checked it.\n\nTASK-NOT-NOW: Later.";
    let plain = reply_said(with_body, false, &[], true);
    assert_eq!(plain.put_off, None);
    assert_eq!(plain.question, None);
    assert_eq!(plain.text, with_body);
    let now = ended(&Ending::Completed, None, plain, false, true);
    assert_eq!((now.state, now.why), ("ready", None));
    assert_eq!(now.said.as_ref().map(|s| s.text.as_str()), Some(with_body));

    let line_only = "TASK-NOT-NOW: Later.";
    let plain_only = reply_said(line_only, false, &[], true);
    assert_eq!(plain_only.put_off, None);
    assert_eq!(plain_only.text, line_only);

    let closed = reply_said(with_body, false, &[], false);
    assert_eq!(closed.put_off.as_deref(), Some("Later."));
    assert_eq!(closed.text, "Checked it.");
}

/// The file is the one an app before this wrote, and stays that to the letter: no table is made anew for "put off". An older app
/// finds an answer of hers there, and this one that she has put it off.
#[tokio::test]
async fn put_off_fits_into_the_file_as_it_has_always_been() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    {
        let c = Connection::open(&path).unwrap();
        c.execute_batch(include_str!("../../tests/fixtures/novie-tasks-76.sql")).unwrap();
    }
    let all = |c: &Connection| -> Vec<(String, i64, String)> {
        let mut q = c.prepare("SELECT name,rootpage,sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY name").unwrap();
        let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        rows.map(Result::unwrap).collect()
    };
    let before = all(&Connection::open(&path).unwrap());
    let on = |name: &str| if name == ENABLE_ENV { "1".to_owned() } else { String::new() };
    let read = || Tasks::read(&on, Some(dir.path().display().to_string())).unwrap().unwrap();
    let tasks = read();
    let said = super::read("Checked.\nTASK-NOT-NOW: Later.", false, &[]);
    let now = ended(&Ending::Completed, None, said, false, true);
    assert_eq!(now.state, "put_off");
    tasks.put("t1", 1, now).await.unwrap();
    // This app, also after a restart; and what stands in the file, as an older one reads it.
    for tasks in [tasks, read()] {
        let t = tasks.one("u1", "t1").await.unwrap().unwrap();
        assert_eq!((t.state.as_str(), t.why.as_deref()), ("put_off", None));
        assert_eq!(tasks.one("u1", "t2").await.unwrap().unwrap().state, "ready", "any other answer is one");
    }
    let c = Connection::open(&path).unwrap();
    let old: (String, String) = c.query_row("SELECT state,why FROM tasks WHERE id='t1'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!(old, ("ready".into(), "put_off".into()));
    assert_eq!(all(&c), before, "not one table was touched");
    let count = |table: &str| c.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!((count("tasks"), count("turns"), count("writes")), (2, 2, 2));
}

/// Says that what a future waits for has come. Until it is asked again it stands where it is.
#[derive(Default)]
struct Come(std::sync::atomic::AtomicBool);

impl std::task::Wake for Come {
    fn wake(self: Arc<Self>) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// A Stop is held between its look and its mark. Meanwhile her first word comes, and whoever reads it sees no Stop: nobody
/// but the Stop itself is left to send it, so it has to look once more. No clock and no luck are in this.
#[tokio::test]
async fn a_stop_held_between_its_look_and_its_mark_still_goes_out() {
    use super::super::{ACCOUNT_ENV, DOOR_ENV, HOST_KEY_FILE_ENV, KEY_FILE_ENV};
    use std::future::Future;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name).display().to_string();
    // An `ssh` that writes down what it is told and says nothing. A link to a file that is only ever read, so that
    // nobody here has a program open for writing when it is started.
    let fake = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/ssh-writes-down.sh");
    std::os::unix::fs::symlink(fake, at("ssh")).unwrap();
    for (name, text) in [
        ("key", "-----BEGIN OPENSSH PRIVATE KEY-----\nmade up\n"),
        ("host", "novie-door ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMadeUpMadeUpMadeUpMadeUpMadeUpMadeUp00\n"),
    ] {
        std::fs::write(at(name), text).unwrap();
        std::fs::set_permissions(at(name), std::fs::Permissions::from_mode(0o400)).unwrap();
    }
    let settings = Settings::read(|name| match name {
        super::super::ENABLE_ENV | ENABLE_ENV => Some("1".into()),
        ACCOUNT_ENV => Some("account-1".into()),
        DOOR_ENV => Some("novie@127.0.0.1:22".into()),
        KEY_FILE_ENV => Some(at("key")),
        HOST_KEY_FILE_ENV => Some(at("host")),
        "UI_DATA_DIR" => Some(dir.path().display().to_string()),
        "PATH" => Some(format!("{}:/usr/bin:/bin", dir.path().display())),
        _ => None,
    });
    let settings = settings.unwrap().unwrap();
    let tasks = settings.tasks.clone().unwrap();
    tasks
        .with(|c| {
            c.execute_batch(
                "INSERT INTO tasks(id,user_id,own,request,state,since,created_at,updated_at) VALUES('t','account-1','k','x','waiting',1,1,1);
                 INSERT INTO turns(task_id,n,message_id,at) VALUES('t',1,'m',1);",
            )
        })
        .await
        .unwrap();
    tasks.live("t", |l| l.followed = true);

    let pressed = stop(&settings, &tasks, None, false, "w", "t");
    tokio::pin!(pressed);
    // It looks. What it saw, a task without a run, lies there, and it goes no further until it is asked again.
    let come = Arc::new(Come::default());
    let waker = std::task::Waker::from(Arc::clone(&come));
    let mut asks = std::task::Context::from_waker(&waker);
    assert!(pressed.as_mut().poll(&mut asks).is_pending());
    while !come.0.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    // Her first word, as `follow` takes it: the run is written down, and there is no Stop to be seen.
    let run = Id::try_from("r_1".to_owned()).ok().unwrap();
    assert!(tasks.ran("t", 1, &run).await.is_ok());
    let seen = tasks.one("account-1", "t").await.ok().unwrap().unwrap();
    assert_eq!((seen.stopping, seen.run.as_deref()), (0, Some("r_1")));

    // The Stop goes on, and out to her door. That says nothing here, and so he hears no "ok" either.
    let said = pressed.await;
    assert!(
        matches!(said, Err(Not::Door(Refusal::Lost))),
        "the Stop is lost, and he hears that it counts"
    );
    let heard = std::fs::read_to_string(at("heard")).unwrap_or_default();
    assert!(heard.contains("\"stop\"") && heard.contains("r_1"), "{heard}");
}

/// Her door's word that nothing of the Diary can be in a talk: only a clear yes is one, and it switches nothing on by itself.
#[test]
fn only_a_clear_yes_says_that_a_talk_is_clean() {
    let clean = |field: &str| {
        let line = format!("{{\"event\":\"reply\",\"run\":\"r_1\",\"result\":\"completed\",\"text\":\"x\",\"cut\":false,\"pictures\":0,\"diary\":false{field}}}");
        match serde_json::from_str::<Event>(&line).unwrap() {
            Event::Reply { clean, diary, .. } => (diary, clean),
            _ => (None, None),
        }
    };
    let yes = clean(",\"clean\":true");
    assert_eq!(yes, (Some(false), Some(true)));
    assert!(untouched(true, yes.0, yes.1));
    for no in ["", ",\"clean\":false", ",\"clean\":null", ",\"clean\":\"true\"", ",\"clean\":1", ",\"clean\":[true]"] {
        let (diary, clean) = clean(no);
        assert_eq!(diary, Some(false), "{no}");
        assert!(!untouched(true, diary, clean), "{no}");
    }
    assert!(!untouched(true, None, Some(true)) && !untouched(true, Some(true), Some(true)));
    assert!(!untouched(VOUCHED, Some(false), Some(true)), "not before Security has said so");
}

/// He has gone on, and only then comes the mark of the Stop before: it says nothing of the message that is with her now. A
/// Stop of that one is marked.
#[tokio::test]
async fn the_mark_of_an_old_stop_is_not_put_on_his_next_message() {
    let dir = tempfile::tempdir().unwrap();
    let on = |name: &str| if name == ENABLE_ENV { "1".to_owned() } else { String::new() };
    let tasks = Tasks::read(&on, Some(dir.path().display().to_string())).unwrap().unwrap();
    tasks
        .with(|c| {
            c.execute_batch(
                "INSERT INTO tasks(id,user_id,own,request,state,since,created_at,updated_at) VALUES('t','u1','k','x','working',1,1,1);
                 INSERT INTO turns(task_id,n,message_id,run,at) VALUES('t',1,'m1','r_1',1),('t',2,'m2','r_2',2);",
            )
        })
        .await
        .unwrap();
    for (n, how, stands) in [(1, 1, 0), (1, 2, 0), (2, 2, 2), (1, 0, 2), (2, 0, 0)] {
        tasks.stops("t", n, how).await.unwrap();
        let t = tasks.one("u1", "t").await.unwrap().unwrap();
        assert_eq!((t.n, t.stopping), (2, stands), "message {n}, mark {how}");
    }
}

/// The kind of her step goes with that step's end, and it is said only while she works: not while she waits for him, not when
/// nobody can say, and not when only a helper goes on.
#[tokio::test]
async fn the_kind_of_a_step_goes_with_it_and_is_said_only_while_she_works() {
    let dir = tempfile::tempdir().unwrap();
    let on = |name: &str| if name == ENABLE_ENV { "1".to_owned() } else { String::new() };
    let tasks = Tasks::read(&on, Some(dir.path().display().to_string())).unwrap().unwrap();
    tasks
        .with(|c| {
            c.execute_batch(
                "INSERT INTO tasks(id,user_id,own,request,state,since,created_at,updated_at) VALUES('t','u1','k','x','working',1,1,1);
                 INSERT INTO turns(task_id,n,message_id,run,at) VALUES('t',1,'m1','r_1',1);",
            )
        })
        .await
        .unwrap();
    let begun = Followed::new(&tasks, "t");
    let id = |name: &str| Id::try_from(name.to_owned()).ok().unwrap();
    let says = |state: &'static str, why: Option<&'static str>| {
        let tasks = Arc::clone(&tasks);
        async move {
            let set = "UPDATE tasks SET state=?1,why=?2 WHERE id='t'";
            tasks.with(move |c| c.execute(set, params![state, why])).await.unwrap();
            let t = tasks.one("u1", "t").await.unwrap().unwrap();
            told(&tasks, &t)["step"].clone()
        }
    };
    tasks.at_step("t", 1, id("s_1"), Kind::Searching, &Progress::Started);
    assert_eq!(says("working", None).await, "searching");
    for (state, why) in [
        ("waiting", None),
        ("needs_you", Some("approval")),
        ("needs_you", Some("question")),
        ("checking", None),
        ("working", Some("helpers")),
        ("ready", None),
        ("stopped", None),
    ] {
        assert_eq!(says(state, why).await, Value::Null, "{state} {why:?}");
    }
    // Another step is over, and she is still at this one. Then this one is over, too, or fails.
    tasks.at_step("t", 1, id("s_0"), Kind::Writing, &Progress::Done);
    assert_eq!(says("working", None).await, "searching");
    for (n, end) in [("s_1", Progress::Done), ("s_2", Progress::Failed)] {
        tasks.at_step("t", 1, id(n), Kind::Searching, &Progress::Started);
        assert_eq!(says("working", None).await, "searching", "{n}");
        tasks.at_step("t", 1, id(n), Kind::Searching, &end);
        assert_eq!(says("working", None).await, Value::Null, "{n} is over");
    }
    drop(begun);
}

/// Publishing `l.said` inside `put()` before `tx.commit()` (holding `db -> live`) ensures a concurrent reader
/// never observes `needs_you` with `(null, null, false)`. Also verifies a stale round leaves `l.said` untouched.
#[tokio::test]
async fn put_publishes_said_before_needs_you_commits() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let on = |name: &str| if name == ENABLE_ENV { "1".to_owned() } else { String::new() };
    let tasks = Tasks::read(&on, Some(dir.path().display().to_string())).unwrap().unwrap();
    let said = Said {
        text: "Two ways.".to_owned(),
        question: Some((
            "Cold or warm weather?".to_owned(),
            vec!["Cold".to_owned(), "Warm".to_owned()],
        )),
        put_off: None,
    };
    for i in 0..100 {
        let tid = format!("t-{i}");
        let own = format!("k-{i}");
        let mid = format!("m-{i}");
        let run = format!("r-{i}");
        let tid_ins = tid.clone();
        tasks
            .with(move |c| {
                c.execute(
                    "INSERT INTO tasks(id,user_id,own,request,state,since,created_at,updated_at,touched) VALUES(?1,'u1',?2,'x','waiting',1,1,1,1)",
                    params![&tid_ins, &own],
                )?;
                c.execute(
                    "INSERT INTO turns(task_id,n,message_id,run,at) VALUES(?1,1,?2,?3,1)",
                    params![&tid_ins, &mid, &run],
                )?;
                Ok(())
            })
            .await
            .unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let rt = Arc::clone(&tasks);
        let rs = Arc::clone(&stop);
        let rtid = tid.clone();
        let reader = crate::egress::spawn_in_context(async move {
            while !rs.load(Ordering::Relaxed) {
                if let Ok(Some(t)) = rt.one("u1", &rtid).await {
                    let view = told(&rt, &t);
                    if view["state"] == "needs_you" {
                        assert_eq!(
                            (&view["question"], &view["choices"], &view["kept"]),
                            (
                                &json!("Cold or warm weather?"),
                                &json!(["Cold", "Warm"]),
                                &json!(false)
                            ),
                            "saw needs_you without published question/choices"
                        );
                        break;
                    }
                }
                tokio::task::yield_now().await;
            }
        });
        let now = Now {
            state: "needs_you",
            why: Some("question"),
            said: Some(said.clone()),
            cut: false,
            touched: true,
        };
        tasks.put(&tid, 1, now).await.unwrap();
        let stale = Now {
            state: "ready",
            why: None,
            said: Some(Said {
                text: "stale".to_owned(),
                question: None,
                put_off: None,
            }),
            cut: false,
            touched: true,
        };
        tasks.put(&tid, 0, stale).await.unwrap();
        stop.store(true, Ordering::Relaxed);
        reader.await.unwrap();
        let t = tasks.one("u1", &tid).await.unwrap().unwrap();
        let view = told(&tasks, &t);
        assert_eq!(view["state"], "needs_you");
        assert_eq!(view["question"], "Cold or warm weather?");
        assert_eq!(view["choices"], json!(["Cold", "Warm"]));
    }
}
