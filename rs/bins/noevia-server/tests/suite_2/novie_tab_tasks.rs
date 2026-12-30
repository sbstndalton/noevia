//! Tasks (section 27 of her door's format) through the front: what he can do, what a page is told, and what never gets through.
//! The tests named `c1_` to `c6_` hold the conditions of Security's review of that section.

use super::*;

const TITLE: &str = "Frost plan for the balcony";

async fn with_tasks() -> (tempfile::TempDir, Door, Him) {
    let (data, door, him) = tab().await;
    door.set(json!({"withTasks": true}));
    (data, door, him)
}

fn act(what: &str, more: Value) -> Value {
    let mut body = json!({"act": what, "write": uuid()});
    body.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    body
}

impl Him {
    async fn does(&self, what: &str, more: Value) -> Value {
        let said = self.post("/task", act(what, more)).await;
        assert_eq!(said.status, 200, "{what}: {}", said.text);
        said.json()
    }
    async fn task(&self, id: &Value) -> Value {
        let said = self
            .get(&format!("/task?task={}", id.as_str().unwrap()))
            .await;
        assert_eq!(said.status, 200, "{}", said.text);
        said.json()
    }
    async fn number(&self) -> u64 {
        self.get("/status").await.json()["tasks"].as_u64().unwrap()
    }
}

/// The names of the fields the door was sent with its newest request of this kind.
fn sent(door: &Door, what: &str) -> Vec<String> {
    let heard = door.heard();
    let newest = heard.iter().rfind(|h| h["do"] == what).unwrap();
    let mut names: Vec<String> = newest.as_object().unwrap().keys().cloned().collect();
    names.sort();
    names
}

fn asked_of_tasks(door: &Door) -> usize {
    let is = |h: &&Value| h["do"].as_str().is_some_and(|d| d.starts_with("task"));
    door.heard().iter().filter(is).count()
}

#[tokio::test]
async fn one_task_from_his_words_to_done() {
    let (_data, door, him) = with_tasks().await;
    assert_eq!(him.number().await, 0);
    let none =
        json!({"needs_you": 0, "ready_unopened": 0, "failed_unopened": 0, "questions_outside": 0});
    assert_eq!(
        him.get("/tasks").await.json(),
        json!({"tasks": [], "number": 0, "attention": none, "older": null})
    );

    let new = him
        .does("add", json!({"text": "Will it freeze this week?"}))
        .await;
    let id = &new["task"];
    assert_eq!(
        (&new["state"], &new["title"], &new["origin"]),
        (
            &json!("waiting"),
            &json!("Will it freeze this week?"),
            &json!("asked")
        )
    );
    assert_eq!(new["record"][0]["text"], "Will it freeze this week?");
    assert_eq!(
        sent(&door, "task-add"),
        ["do", "id", "pass", "text", "v", "write"]
    );
    assert!(him.number().await > 0);

    door.set(json!({"hers": [
        {"do": "names", "task": id, "title": TITLE, "promise": "A plan for the cold nights.", "steps": ["Look up the nights", "Write the plan"], "line": "Looking up the coldest nights"},
        {"do": "runs", "task": id},
    ]}));
    let row = &him.get("/tasks").await.json()["tasks"][0];
    assert_eq!(
        (&row["state"], &row["title"], &row["line"]),
        (
            &json!("working"),
            &json!(TITLE),
            &json!("Looking up the coldest nights")
        )
    );
    // A row is a row: what only the task itself has isn't in it.
    for only_whole in ["record", "steps", "promise", "files"] {
        assert!(row.get(only_whole).is_none(), "{only_whole}");
    }
    let whole = him.task(id).await;
    assert_eq!(whole["steps"][0]["state"], "now");
    assert_eq!(whole["record"].as_array().unwrap().last().unwrap(), &{
        let e = whole["record"].as_array().unwrap().last().unwrap();
        json!({"entry": e["entry"], "who": "her", "at": e["at"], "kind": "event", "event": "started"})
    });

    door.set(json!({"hers": [{"do": "step", "task": id}, {"do": "asks", "task": id, "question": "Which one first?", "choices": ["Lemon", "Basil"]}]}));
    let list = him.get("/tasks").await.json();
    assert_eq!(
        (
            &list["tasks"][0]["question"],
            &list["attention"]["needs_you"]
        ),
        (&json!("Which one first?"), &json!(1))
    );
    let whole = him.task(id).await;
    let entry = whole["record"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(
        (&entry["choices"], &entry["answer"]),
        (&json!(["Lemon", "Basil"]), &Value::Null)
    );
    // While it's open a reply is only added.
    let after = him
        .does("reply", json!({"task": id, "text": "It's cold already."}))
        .await;
    assert_eq!(after["state"], "needs_you");
    let after = him
        .does(
            "answer",
            json!({"task": id, "question": entry["entry"], "choice": 0}),
        )
        .await;
    assert_eq!(
        (&after["state"], &after["question"]),
        (&json!("waiting"), &Value::Null)
    );
    // A second device answers too late: the first one counts, and it says so.
    let late = him
        .does(
            "answer",
            json!({"task": id, "question": entry["entry"], "text": "The basil, please"}),
        )
        .await;
    assert_eq!(late["settled"]["question"], entry["entry"]);
    assert_eq!(late["settled"]["by"], "him");
    let kept = late["record"].as_array().unwrap();
    let question = kept.iter().find(|e| e["kind"] == "question").unwrap();
    assert_eq!(question["answer"], "Lemon");

    door.set(json!({"hers": [{"do": "runs", "task": id}, {"do": "result", "task": id, "files": [{"name": "plan.md", "data": "# Frost plan\n"}]}]}));
    let list = him.get("/tasks").await.json();
    assert_eq!(
        (
            &list["tasks"][0]["state"],
            &list["tasks"][0]["outcome"],
            &list["tasks"][0]["made"],
            &list["attention"]["ready_unopened"]
        ),
        (&json!("ready"), &json!(1), &json!(1), &json!(1))
    );
    let seen = him.does("opened", json!({"task": id, "outcome": 1})).await;
    assert_eq!(seen["opened"], 1);
    assert_eq!(
        him.get("/tasks").await.json()["attention"]["ready_unopened"],
        0
    );
    let done = him.does("done", json!({"task": id})).await;
    assert_eq!(
        (&done["state"], &done["closing"], &done["can"]["done"]),
        (&json!("done"), &Value::Null, &json!(false))
    );
    let again = him.post("/task", act("done", json!({"task": id}))).await;
    assert_eq!(code(&again), (409, "moved_on".into()));
}

#[tokio::test]
async fn the_same_write_counts_once_and_a_restart_forgets_none() {
    let (_data, door, him) = with_tasks().await;
    let add = act("add", json!({"text": "Water the lemon tree"}));
    let first = him.post("/task", add.clone()).await.json();
    assert!(first.get("repeated").is_none());
    door.set(json!({"restart": true}));
    let second = him.post("/task", add.clone()).await.json();
    assert_eq!(
        (&second["task"], &second["repeated"]),
        (&first["task"], &json!(true))
    );
    assert_eq!(
        him.get("/tasks").await.json()["tasks"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let mut other = add;
    other["text"] = json!("Water the basil");
    assert_eq!(
        code(&him.post("/task", other).await),
        (409, "other_text".into())
    );
}

#[tokio::test]
async fn a_door_without_tasks_has_none_anywhere_and_his_chat_works() {
    let (_data, door, him) = tab().await;
    let mut events = him.say("#task hello").await;
    assert!(events
        .remove(events.len() - 2)
        .as_object()
        .is_some_and(|r| r["event"] == "reply" && !r.contains_key("tasks")));
    assert!(him.get("/status").await.json().get("tasks").is_none());
    assert!(!him.get("/history").await.text.contains("\"tasks\""));
    for path in ["/tasks", "/task?task=k_q7m2x9k4ta"] {
        assert_eq!(
            code(&him.get(path).await),
            (400, "bad_request".into()),
            "{path}"
        );
    }
    let add = him.post("/task", act("add", json!({"text": "x"}))).await;
    assert_eq!(code(&add), (400, "bad_request".into()));
    drop(door);
}

#[tokio::test]
async fn what_he_sends_is_checked_before_the_door_is_asked() {
    let (_data, door, him) = with_tasks().await;
    let id = "k_q7m2x9k4ta";
    let long = "a".repeat(4001);
    let bad = [
        json!({"act": "add", "text": "no write"}),
        json!({"act": "add", "write": "no uuid", "text": "x"}),
        act("add", json!({"text": "  \n "})),
        act("add", json!({"text": "a\u{0}b"})),
        act("add", json!({"text": "x", "title": "his own"})),
        act("add", json!({"text": "x", "whose": "him"})),
        act("add", json!({"text": "x", "files": ["f_1", "f_1"]})),
        act(
            "add",
            json!({"text": "x", "files": (0..11).map(|i| format!("f_{i}")).collect::<Vec<_>>()}),
        ),
        act("reply", json!({"task": "k_UPPERCASE1", "text": "x"})),
        act("reply", json!({"task": "../k_q7m2x9k4ta", "text": "x"})),
        act("answer", json!({"task": id, "question": "n_1"})),
        act(
            "answer",
            json!({"task": id, "question": "n_1", "choice": 0, "text": "both"}),
        ),
        act(
            "answer",
            json!({"task": id, "question": "n_1", "choice": 4}),
        ),
        act("opened", json!({"task": id, "outcome": 0})),
        act("retry", json!({"task": id, "text": "x"})),
        act("rests", json!({"task": id})),
        json!([]),
    ];
    for body in bad {
        let said = him.post("/task", body.clone()).await;
        assert_eq!(code(&said), (400, "bad_request".into()), "{body}");
    }
    let said = him.post("/task", act("add", json!({"text": long}))).await;
    assert_eq!(code(&said), (413, "too_large".into()));
    for path in [
        "/task",
        "/task?task=",
        "/task?task=k_q7m2x9k4ta&task=k_q7m2x9k4ta",
        "/task?task=k_q7m2x9k4ta&all=1",
        "/tasks?before=a%2Fb",
        "/tasks?state=done",
    ] {
        assert_eq!(
            code(&him.get(path).await),
            (400, "bad_request".into()),
            "{path}"
        );
    }
    // Nobody who hasn't opened her gets as far as the door either.
    let locked = Him::new(him.at);
    for path in ["/tasks", "/task?task=k_q7m2x9k4ta"] {
        assert_eq!(code(&locked.get(path).await), (423, "locked".into()));
    }
    let add = act("add", json!({"text": "x"}));
    assert_eq!(
        code(&locked.post("/task", add).await),
        (423, "locked".into())
    );
    assert_eq!(asked_of_tasks(&door), 0);
}

#[tokio::test]
async fn a_door_that_says_something_else_is_not_believed() {
    let (_data, door, him) = with_tasks().await;
    let new = him.does("add", json!({"text": "Plant basil"})).await;
    let id = &new["task"];
    let path = format!("/task?task={}", id.as_str().unwrap());
    for lie in [
        json!({"title": "t".repeat(121)}),
        json!({"title": " \u{200d} "}),
        json!({"question": "q".repeat(601)}),
        json!({"outcome": 1, "opened": 2}),
        json!({"task": "k_0000000000"}),
        json!({"task": "nothing"}),
        json!({"since": "yesterday"}),
        json!({"made": -1}),
    ] {
        door.set(json!({"falsely": {"task": lie}}));
        assert_eq!(
            code(&him.get(&path).await),
            (503, "door_failed".into()),
            "{lie}"
        );
    }
    let entry = json!({"entry": "n_1", "who": "her", "at": "2026-12-29T19:40:00Z", "kind": "line", "text": "x"});
    for lie in [
        json!({"steps": null}),
        json!({"record": vec![entry; 51]}),
        json!({"promise": "p".repeat(601)}),
    ] {
        door.set(json!({"falsely": {"whole": lie}}));
        assert_eq!(
            code(&him.get(&path).await),
            (503, "door_failed".into()),
            "{lie}"
        );
    }
    door.set(json!({"falsely": {"tasks": {"attention": {"needs_you": 1}}}}));
    assert_eq!(
        code(&him.get("/tasks").await),
        (503, "door_failed".into()),
        "half a count is none"
    );

    // What a later door adds is left out, and a word it has for a state costs him no list and offers no button.
    door.set(
        json!({"falsely": {"task": {"state": "dreaming", "whose": "ours", "secret": DOORS_MARKER, "question": "old", "reason": "old", "closing": "old",
        "title": "Plant\u{202e} basil\nnow", "can": {"reply": true, "stop": true, "retry": true, "done": true}}}}),
    );
    let list = him.get("/tasks").await;
    assert!(!list.text.contains(DOORS_MARKER));
    let row = &list.json()["tasks"][0];
    assert_eq!(
        (&row["state"], &row["whose"], &row["title"]),
        (
            &json!("unknown"),
            &json!("unknown"),
            &json!("Plant basil now")
        )
    );
    assert_eq!(
        row["can"],
        json!({"reply": false, "stop": false, "retry": false, "done": false})
    );
    // A sentence that belongs to another state isn't told as today's.
    for old in ["question", "reason", "closing"] {
        assert_eq!(row[old], Value::Null, "{old}");
    }
    door.set(json!({"falsely": {"task": {"stopping": true}}}));
    assert_eq!(
        him.task(id).await["stopping"],
        false,
        "it doesn't run, so it doesn't stop"
    );
}

/// The door has done it, and what it says of it can't be read: that is no failure.
#[tokio::test]
async fn a_write_whose_answer_cant_be_read_is_not_called_failed() {
    let (_data, door, him) = with_tasks().await;
    let unreadable = json!({"falsely": {"task": {"since": "yesterday"}}});
    for locked in [false, true] {
        let id = him.does("add", json!({"text": "Plant basil"})).await["task"].clone();
        let mut lies = unreadable.clone();
        lies["falsely"]["stopTells"] = json!(true);
        door.set(lies);
        let who = if locked {
            Him::new(him.at)
        } else {
            Him {
                at: him.at,
                cookie: him.cookie.clone(),
            }
        };
        let said = who.post("/task", act("stop", json!({"task": id}))).await;
        assert_eq!((said.status, said.json()), (200, json!({"stopping": true})));
        door.set(json!({"falsely": null}));
        assert_eq!(him.task(&id).await["state"], "stopped");
        // A refusal is still one.
        let late = who.post("/task", act("stop", json!({"task": id}))).await;
        assert_eq!(code(&late), (409, "moved_on".into()));
    }
    // Anything else: the page hears that it isn't known, asks, and the same write again counts once.
    let add = act("add", json!({"text": "Water the basil"}));
    door.set(unreadable);
    assert_eq!(
        code(&him.post("/task", add.clone()).await),
        (503, "door_failed".into())
    );
    door.set(json!({"falsely": null}));
    assert_eq!(him.post("/task", add).await.json()["repeated"], true);
    let list = him.get("/tasks").await.json();
    let there = |r: &&Value| r["title"] == "Water the basil";
    assert_eq!(
        list["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .filter(there)
            .count(),
        1
    );
}

/// After a reload the page has only the id of what it had under way. It can ask whether that arrived, and asking does nothing.
#[tokio::test]
async fn whether_a_write_arrived_can_be_asked_and_asking_changes_nothing() {
    let (_data, door, him) = with_tasks().await;
    let add = act("add", json!({"text": MARKER}));
    let asks = |write: &Value| format!("/task-write?write={}", write.as_str().unwrap());
    let before = him.get(&asks(&add["write"])).await;
    assert_eq!(
        (before.status, before.json()),
        (200, json!({"arrived": false}))
    );
    let new = him.post("/task", add.clone()).await.json();
    let number = him.number().await;
    for _ in 0..2 {
        let said = him.get(&asks(&add["write"])).await;
        assert_eq!(said.json(), json!({"arrived": true}), "and no word of it");
    }
    let done = act("done", json!({"task": new["task"]}));
    assert_eq!(
        him.get(&asks(&done["write"])).await.json()["arrived"],
        false
    );
    him.post("/task", done.clone()).await;
    assert_eq!(him.get(&asks(&done["write"])).await.json()["arrived"], true);
    // The first question did not use up the id: the write counted.
    assert_eq!(him.task(&new["task"]).await["state"], "done");
    assert!(him.number().await > number);
    for bad in ["", "?write=", "?write=x", "?task=k_0000000000"] {
        let said = him.get(&format!("/task-write{bad}")).await;
        assert_eq!(code(&said), (400, "bad_request".into()), "{bad}");
    }
    let locked = Him::new(him.at).get(&asks(&add["write"])).await;
    assert_eq!(code(&locked), (423, "locked".into()));
    drop(door);
}

/// The phone sends the same write twice at the same moment, and none of them has counted yet.
#[tokio::test]
async fn the_same_write_twice_in_the_same_breath_is_one_task() {
    let (_data, _door, him) = with_tasks().await;
    let add = act("add", json!({"text": "A packing list"}));
    let sent = || him.post("/task", add.clone());
    let (one, two, three) = tokio::join!(sent(), sent(), sent());
    let all = [one, two, three].map(|s| s.json()["task"].clone());
    assert!(all.iter().all(|t| *t == all[0] && t.is_string()), "{all:?}");
    let list = him.get("/tasks").await.json();
    assert_eq!(list["tasks"].as_array().unwrap().len(), 1);
}

/// His second check: he shuts the app in the middle of sending. The task is there, and it is there once.
#[tokio::test]
async fn an_app_that_is_shut_while_it_sends_leaves_exactly_one_task() {
    // At once, and at any moment in which this server is still finding out who he is.
    for ms in [0, 1, 2, 5, 10, 20] {
        shut_after(ms).await;
    }
}

/// The request as it stands on the line.
fn as_sent(headers: &[(&str, &str)], body: &Value) -> String {
    let body = body.to_string();
    let head: String = headers
        .iter()
        .map(|(k, v)| format!("{k}: {v}\r\n"))
        .collect();
    let long = body.len();
    format!("POST /api/novie-tab/task HTTP/1.1\r\nhost: front.test\r\n{head}content-length: {long}\r\n\r\n{body}")
}

/// Somebody without a sign-in sends many and leaves each at once. Her door hears nothing of them, and there is a place for him at once.
#[tokio::test]
async fn many_strangers_who_leave_at_once_leave_nothing_behind() {
    use tokio::io::AsyncWriteExt;
    let (_data, door, him) = with_tasks().await;
    let strange = [
        vec![],
        vec![
            ("cookie", "cowork_session=nobody; cowork_csrf=csrf"),
            ("origin", OURS),
        ],
    ];
    for n in 0..80 {
        let raw = as_sent(&strange[n % 2], &act("add", json!({"text": MARKER})));
        let mut line = TcpStream::connect(him.at).await.unwrap();
        line.write_all(raw.as_bytes()).await.unwrap();
    }
    let since = std::time::Instant::now();
    him.does("add", json!({"text": "his own"})).await;
    assert!(since.elapsed() < Duration::from_secs(10));
    tokio::time::sleep(Duration::from_millis(500)).await;
    let list = him.get("/tasks").await;
    assert_eq!(list.json()["tasks"].as_array().unwrap().len(), 1);
    let adds = door
        .heard()
        .iter()
        .filter(|h| h["do"] == "task-add")
        .count();
    assert_eq!(adds, 1, "only his own");
    assert!(!door.heard().iter().any(|h| h.to_string().contains(MARKER)));
}

/// One byte more than a write can have is too much, with a length and without one, and her door hears nothing of it.
#[tokio::test]
async fn a_write_that_is_too_long_is_refused_with_and_without_a_length() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (_data, door, him) = with_tasks().await;
    let empty = act("add", json!({"text": ""})).to_string().len();
    let long = act("add", json!({"text": "x".repeat(64 * 1024 + 1 - empty)})).to_string();
    assert_eq!(long.len(), 64 * 1024 + 1);
    let said = him.post_text("/task", &long).await;
    assert_eq!(said.status, 413, "{}", said.text);
    let whole = as_sent(&him.headers(), &json!({}));
    let (head, _) = whole.split_once("content-length").unwrap();
    let raw = format!("{head}connection: close\r\ntransfer-encoding: chunked\r\n\r\n{:x}\r\n{long}\r\n0\r\n\r\n", long.len());
    let mut line = TcpStream::connect(him.at).await.unwrap();
    let _ = line.write_all(raw.as_bytes()).await;
    let mut said = Vec::new();
    let _ = line.read_to_end(&mut said).await;
    assert!(String::from_utf8_lossy(&said).starts_with("HTTP/1.1 413"));
    assert_eq!(asked_of_tasks(&door), 0);
}

/// Strangers announce many requests and never finish them. His own still goes on when he shuts the app, also one that comes in pieces.
#[tokio::test]
async fn senders_who_dawdle_dont_take_his_place() {
    use tokio::io::AsyncWriteExt;
    let (_data, door, him) = with_tasks().await;
    let mut slow = Vec::new();
    for _ in 0..40 {
        let mut line = TcpStream::connect(him.at).await.unwrap();
        let half = "POST /api/novie-tab/task HTTP/1.1\r\nhost: front.test\r\ncontent-length: 90\r\n\r\n{";
        line.write_all(half.as_bytes()).await.unwrap();
        slow.push(line);
    }
    for n in 1..=6 {
        let add = act("add", json!({"text": format!("List {n}")}));
        let mut raw = as_sent(&him.headers(), &add);
        if n % 2 == 0 {
            let body = add.to_string();
            let (head, _) = raw.split_once("content-length").unwrap();
            let long = body.len();
            raw = format!("{head}transfer-encoding: chunked\r\n\r\n{long:x}\r\n{body}\r\n0\r\n\r\n");
        }
        let mut line = TcpStream::connect(him.at).await.unwrap();
        line.write_all(raw.as_bytes()).await.unwrap();
        drop(line);
    }
    let mut there = 0;
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        let list = him.get("/tasks").await.json();
        there = list["tasks"].as_array().unwrap().len();
        if there == 6 {
            break;
        }
    }
    assert_eq!(there, 6);
    drop((slow, door));
}

async fn shut_after(ms: u64) {
    use tokio::io::AsyncWriteExt;
    let (_data, door, him) = with_tasks().await;
    let add = act("add", json!({"text": "A packing list"}));
    let raw = as_sent(&him.headers(), &add);
    let mut line = TcpStream::connect(him.at).await.unwrap();
    line.write_all(raw.as_bytes()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(ms)).await;
    drop(line);
    let mut there = Vec::new();
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        there = him.get("/tasks").await.json()["tasks"]
            .as_array()
            .unwrap()
            .clone();
        if !there.is_empty() {
            break;
        }
    }
    assert_eq!(there.len(), 1, "his words were with us, {ms} ms");
    // The page that comes back sends the same write once more, and twice in the same breath.
    let (one, two) = tokio::join!(
        him.post("/task", add.clone()),
        him.post("/task", add.clone())
    );
    for said in [one, two, him.post("/task", add).await] {
        assert_eq!(said.json()["repeated"], true, "{}", said.text);
    }
    let list = him.get("/tasks").await.json();
    assert_eq!(list["tasks"].as_array().unwrap().len(), 1);
    drop(door);
}

/// His seventh check: our server starts anew in the middle of a task, and so does her door. It is still there, once, and ends as it should.
#[tokio::test]
async fn a_task_outlives_our_server_and_her_door() {
    let (data, door, mut him) = with_tasks().await;
    let new = him.does("add", json!({"text": "A packing list"})).await;
    let id = &new["task"];
    door.set(json!({"hers": {"do": "runs", "task": id}}));
    // A second server on the same data knows what the first one wrote down, and nothing else.
    him.at = front(data.path(), Some(&door)).await;
    let list = him.get("/tasks").await;
    assert_eq!(list.status, 200, "{}", list.text);
    let rows = list.json()["tasks"].as_array().unwrap().clone();
    assert_eq!(
        (rows.len(), &rows[0]["task"], &rows[0]["state"]),
        (1, id, &json!("working"))
    );
    door.set(json!({"restart": true}));
    let after = him.task(id).await;
    assert_eq!(
        (&after["state"], &after["again"]),
        (&json!("waiting"), &json!(true)),
        "what ran waits for its place, and nobody says that it is done"
    );
    door.set(json!({"hers": [{"do": "runs", "task": id}, {"do": "result", "task": id, "text": "Two jumpers."}]}));
    let ended = him.task(id).await;
    assert_eq!(
        (&ended["state"], &ended["outcome"]),
        (&json!("ready"), &json!(1)),
        "only he can call it done"
    );
    assert_eq!(him.does("done", json!({"task": id})).await["state"], "done");
}

/// Only an answer with its totals and its end is a list. Anything else says nothing about how many there are.
#[tokio::test]
async fn half_a_list_is_none_and_a_store_that_cant_be_read_is_not_empty() {
    let (_data, door, him) = with_tasks().await;
    him.does("add", json!({"text": "Plant basil"})).await;
    door.set(json!({"breaksList": true}));
    assert_eq!(code(&him.get("/tasks").await), (503, "lost".into()));
    door.set(json!({"breaksList": false, "noStore": true}));
    assert_eq!(code(&him.get("/tasks").await), (503, "door_failed".into()));
    assert!(him.get("/status").await.json().get("tasks").is_none());
    door.set(json!({"noStore": false}));
    let list = him.get("/tasks").await.json();
    assert_eq!(list["tasks"].as_array().unwrap().len(), 1);
}

/// A round that was cut off is `checking`, and a step that had already done something is asked about with the program's own sentence.
#[tokio::test]
async fn a_round_that_was_cut_off_is_neither_working_nor_done() {
    let (_data, door, him) = with_tasks().await;
    let id = him.say("#task").await;
    let reply = id.iter().find(|e| e["event"] == "reply").unwrap();
    let id = reply["tasks"][0]["task"].clone();
    door.set(json!({"hers": [{"do": "runs", "task": id}, {"do": "vanishes", "task": id}]}));
    let row = him.get("/tasks").await.json()["tasks"][0].clone();
    assert_eq!(
        (&row["state"], &row["can"]["stop"], &row["stopping"]),
        (&json!("checking"), &json!(true), &json!(false))
    );
    assert!(row.get("fixed").is_none());
    door.set(json!({"hers": {"do": "settles", "task": id, "did": ["run a command"]}}));
    let whole = him.task(&id).await;
    let words = "This step had already run a command before it stopped. Do it again?";
    assert_eq!(
        (&whole["state"], &whole["question"], &whole["fixed"]),
        (&json!("needs_you"), &json!(words), &json!("repeat"))
    );
    let entry = whole["record"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(
        (&entry["fixed"], &entry["choices"]),
        (&json!("repeat"), &json!(["Do it again", "Skip it"]))
    );
    let history = him.get("/history").await.json();
    let all = history["messages"].as_array().unwrap();
    let back = all
        .iter()
        .filter_map(|m| m.get("back"))
        .next_back()
        .unwrap();
    assert_eq!(back["fixed"], "repeat");
    // With another state, or as another word, the mark is none, and nothing breaks for it.
    door.set(json!({"falsely": {"task": {"state": "waiting", "fixed": "repeat"}}}));
    assert!(him.task(&id).await.get("fixed").is_none());
    door.set(json!({"falsely": {"task": {"fixed": {"a": 1}}}}));
    assert!(him.task(&id).await.get("fixed").is_none());
}

#[tokio::test]
async fn pages_of_the_record_and_of_what_is_over() {
    let (_data, door, him) = with_tasks().await;
    let new = him.does("add", json!({"text": "Many lines"})).await;
    let id = new["task"].as_str().unwrap();
    door.set(json!({"hers": {"do": "fills", "task": id, "entries": 70}}));
    let newest = him.task(&new["task"]).await;
    assert_eq!(newest["record"].as_array().unwrap().len(), 50);
    let older = newest["older"].as_str().unwrap();
    let rest = him.get(&format!("/task?task={id}&before={older}")).await;
    let rest = rest.json();
    assert_eq!(
        (rest["record"].as_array().unwrap().len(), &rest["older"]),
        (21, &Value::Null)
    );
}

/// Stop without an unlock: it stops, and not one field of the task is told or asked for.
#[tokio::test]
async fn s1_the_switch_for_what_is_new_opens_nothing() {
    let (data, door, mut him) = with_tasks().await;
    let task = him.does("add", json!({"text": "x"})).await["task"].clone();
    // The one account whose door it is needs no switch: nothing here asks for one.
    assert_eq!(him.get("/tasks").await.status, 200);
    // Another administrator is named as one who may try, and he isn't.
    let mut env = environment(data.path(), Some(&door));
    let other = "cccccccc-cccc-cccc-cccc-cccccccccccc";
    env.insert("NOEVIA_TRY_NEW_ACCOUNTS", other.into());
    him.at = front_of(env).await;
    him.unlock(&door).await;
    assert_eq!(him.get("/tasks").await.status, 200);
    let one = format!("/task?task={}", task.as_str().unwrap());
    let before = asked_of_tasks(&door);
    let locked = Him::new(him.at);
    let not_his = Him {
        at: him.at,
        cookie: him.cookie.replace(ADMIN, OTHER_ADMIN),
    };
    for (who, name) in [(&locked, "locked"), (&not_his, "another account")] {
        for path in ["/tasks", "/tasks?tryNew=true", &one] {
            let said = who.get(path).await;
            assert_ne!(said.status, 200, "{name} {path}: {}", said.text);
        }
        for mut body in [
            act("add", json!({"text": "y"})),
            act("done", json!({"task": task})),
        ] {
            assert_ne!(who.post("/task", body.clone()).await.status, 200, "{name}");
            body["tryNew"] = json!(true);
            assert_ne!(who.post("/task", body).await.status, 200, "{name}");
        }
    }
    assert_eq!(asked_of_tasks(&door), before, "her door was not even asked");
}

#[tokio::test]
async fn c1_a_stop_without_an_unlock_tells_nothing_of_the_task() {
    let (_data, door, him) = with_tasks().await;
    let new = him.does("add", json!({"text": MARKER})).await;
    let id = &new["task"];
    door.set(
        json!({"slowStop": true, "hers": {"do": "runs", "task": id}, "falsely": {"stopTells": true}}),
    );
    let locked = Him::new(him.at);
    let said = locked.post("/task", act("stop", json!({"task": id}))).await;
    assert_eq!(
        (said.status, said.json()),
        (200, json!({"stopping": true})),
        "even when the door says more"
    );
    assert_eq!(
        sent(&door, "task-stop"),
        ["do", "id", "task", "v", "write"],
        "no pass, and nothing else"
    );
    door.set(json!({"falsely": null}));
    let row = him.task(id).await;
    assert_eq!(
        (&row["state"], &row["stopping"]),
        (&json!("working"), &json!(true)),
        "not stopped before the run has ended"
    );
    door.set(json!({"hers": {"do": "stopped", "task": id}}));
    assert_eq!(him.task(id).await["state"], "stopped");
    // Only ids the door gave out.
    let unknown = act("stop", json!({"task": "k_0000000000"}));
    let said = locked.post("/task", unknown).await;
    assert_eq!(code(&said), (409, "not_found".into()));

    // The unlock is over at the door while the browser still has its cookie: it stops all the same.
    let again = him.does("add", json!({"text": MARKER})).await;
    door.set(json!({"forget": true}));
    let said = him
        .post("/task", act("stop", json!({"task": again["task"]})))
        .await;
    assert_eq!((said.status, said.json()), (200, json!({"stopping": true})));
}

/// An answer to her question is never an "Allow", and has nothing an "Allow" is made of.
/// The twelve hours are over while his page still has the old unlock: Stop works all the same, and tells as little.
#[tokio::test]
async fn c1_a_stop_with_an_unlock_that_is_over_works_and_tells_nothing() {
    let (_data, door, him) = with_tasks().await;
    let id = him.does("add", json!({"text": MARKER})).await["task"].clone();
    door.set(json!({"forget": true}));
    assert_eq!(code(&him.get("/tasks").await), (423, "locked".into()));
    let said = him.post("/task", act("stop", json!({"task": id}))).await;
    assert_eq!((said.status, said.json()), (200, json!({"stopping": true})));
    assert!(sent(&door, "task-stop").contains(&"pass".to_owned()));
}

#[tokio::test]
async fn c2_an_answer_to_a_task_is_never_an_allow() {
    let (_data, door, him) = with_tasks().await;
    let new = him.does("add", json!({"text": "Tidy up"})).await;
    let id = &new["task"];
    door.set(json!({"hers": {"do": "asks", "task": id, "question": "May I clear the folder?", "choices": ["Allow once", "No"]}}));
    let record = him.task(id).await["record"].clone();
    let question = &record.as_array().unwrap().last().unwrap()["entry"];
    let (card, rest) = him.say_until("#command", "approval").await;

    let touches = door.test(json!({"test": "heard"}))["touches"].clone();
    him.does(
        "answer",
        json!({"task": id, "question": question, "choice": 0}),
    )
    .await;
    assert_eq!(
        sent(&door, "task-answer"),
        ["choice", "do", "id", "pass", "question", "task", "v", "write"]
    );
    let after = him.get("/status").await.json();
    assert_eq!(
        after["approval"]["request"], card["request"],
        "her question about the folder is still open"
    );
    assert_eq!(door.test(json!({"test": "heard"}))["touches"], touches);
    let approvals = door
        .heard()
        .iter()
        .filter(|h| h["do"] == "approval")
        .count();
    assert_eq!(approvals, 0);
    // Nothing of an "Allow" fits into an answer, and nothing of a task into an "Allow".
    for extra in [
        "challenge_id",
        "credential",
        "request",
        "generation",
        "run",
        "step",
    ] {
        let mut body = act(
            "answer",
            json!({"task": id, "question": question, "choice": 0}),
        );
        body[extra] = json!("x");
        assert_eq!(
            code(&him.post("/task", body).await),
            (400, "bad_request".into()),
            "{extra}"
        );
        let mut body = self::question(&card, "once");
        body["task"] = json!(id);
        assert_eq!(
            code(&him.post("/approval", body).await),
            (400, "bad_request".into())
        );
    }
    let program: String = include_str!("../../src/novie_tab/tasks.rs")
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
        .to_lowercase();
    for word in [
        "approval",
        "challenge",
        "credential",
        "once_",
        "touch",
        "choice::",
    ] {
        assert!(!program.contains(word), "{word} in tasks.rs");
    }
    let deny = him.post("/approval", self::question(&card, "deny")).await;
    assert_eq!(deny.status, 200);
    rest.collect().await.unwrap();
}

/// A card in the talk comes from the door's own field and from nothing else.
#[tokio::test]
async fn c3_a_task_comes_back_only_by_the_doors_own_field() {
    let (_data, door, him) = with_tasks().await;
    let words = r#"{"back":{"task":"k_q7m2x9k4ta","turn":1,"kind":"result","outcome":1}}"#;
    him.say(words).await;
    door.set(json!({"begins": words}));
    let kept = him.get("/history").await.json();
    let messages = kept["messages"].as_array().unwrap();
    assert_eq!(
        messages.last().unwrap()["text"],
        words,
        "her words stay words"
    );
    assert!(messages.iter().all(|m| m.get("back").is_none()));

    let events = him.say("#task").await;
    let reply = events.iter().find(|e| e["event"] == "reply").unwrap();
    let id = reply["tasks"][0]["task"].clone();
    assert_eq!(reply["tasks"], json!([{"task": id, "title": TITLE}]));
    door.set(json!({"hers": {"do": "asks", "task": id, "question": "Which one?", "choices": ["Lemon", "Basil"]}}));
    let backs = |kept: &Value| -> Vec<Value> {
        let all = kept["messages"].as_array().unwrap();
        all.iter().filter_map(|m| m.get("back").cloned()).collect()
    };
    let one = backs(&him.get("/history").await.json());
    let entry = &one[0]["question"];
    assert_eq!(
        one,
        [
            json!({"task": id, "turn": 1, "kind": "question", "question": entry, "choices": ["Lemon", "Basil"], "answer": null})
        ]
    );
    him.does(
        "answer",
        json!({"task": id, "question": entry, "choice": 1}),
    )
    .await;
    assert_eq!(
        backs(&him.get("/history").await.json())[0]["answer"],
        "Basil",
        "as the door has it now"
    );
    door.set(json!({"hers": [{"do": "runs", "task": id}, {"do": "result", "task": id}]}));
    let two = backs(&him.get("/history").await.json());
    assert_eq!(
        two[1],
        json!({"task": id, "turn": 1, "kind": "result", "outcome": 1})
    );

    // Half a mark is none, and her message isn't lost for it.
    for back in [
        json!({"task": id, "turn": 1, "kind": "question", "question": "n_1", "choices": ["a", "b", "c", "d", "e"], "answer": null}),
        json!({"task": id, "turn": 1, "kind": "allow", "outcome": 1}),
        json!({"task": "elsewhere", "turn": 1, "kind": "result", "outcome": 1}),
        json!("k_q7m2x9k4ta"),
    ] {
        door.set(json!({"falsely": {"message": {"back": back}}}));
        let kept = him.get("/history").await.json();
        assert!(backs(&kept).is_empty(), "{back}");
        assert_eq!(kept["messages"].as_array().unwrap().len(), 7);
    }
}

/// What she made for a task is fetched where every file of hers is, and its entry says no more than theirs.
#[tokio::test]
async fn c4_files_of_a_task_come_only_through_the_same_door_as_all_of_hers() {
    let (_data, door, him) = with_tasks().await;
    let new = him.does("add", json!({"text": "Draw it"})).await;
    let id = &new["task"];
    door.set(json!({"hers": {"do": "result", "task": id, "files": [{"name": "page.html", "data": "<h1>hello</h1>"}]}}));
    let whole = him.task(id).await;
    let file = &whole["files"][0];
    assert_eq!(
        (&file["name"], &file["type"]),
        (&json!("page.html"), &json!("text/html"))
    );
    let result = whole["record"].as_array().unwrap().last().unwrap();
    assert_eq!(&result["files"][0], file);
    let got = him
        .made(file["made"].as_str().unwrap(), "name=page.html")
        .await;
    assert_eq!(got.status, 200);
    assert_eq!(header(&got, "content-type"), "text/plain; charset=utf-8");
    assert!(header(&got, "content-disposition").starts_with("attachment"));

    let made = json!({"made": "a_q7m2x9k4ta", "name": "x.svg", "type": "image/svg+xml", "size": 3});
    let mut more = made.clone();
    more["data"] = json!(DOORS_MARKER);
    more["path"] = json!("/somewhere");
    door.set(
        json!({"falsely": {"whole": {"files": [more, {"name": "no id"}, made], "picture": more}}}),
    );
    let told = him.task(id).await;
    assert_eq!(
        (&told["picture"], told.to_string().contains(DOORS_MARKER)),
        (&made, false)
    );
    assert_eq!(him.task(id).await["files"], json!([made]));
    // Its own bytes are no picture, and nobody loses the list for one.
    for odd in [
        json!("data:image/png;base64,x"),
        json!({"name": "no id"}),
        json!(5),
    ] {
        door.set(json!({"falsely": {"task": {"picture": odd}}}));
        let row = him.get("/tasks").await.json()["tasks"][0].clone();
        assert_eq!(row["picture"], Value::Null, "{odd}");
    }
    // The newest that is made of points, as a whole entry.
    door.set(json!({"falsely": null, "hers": {"do": "result", "task": id, "files": [{"name": "lemon.svg", "data": "<svg xmlns=\"http://www.w3.org/2000/svg\"/>"}, {"name": "lemon.gif", "data": "GIF89a made up"}]}}));
    let row = him.get("/tasks").await.json()["tasks"][0].clone();
    let files = him.task(id).await["files"].clone();
    let gif = files
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == "lemon.gif");
    assert_eq!(Some(&row["picture"]), gif);
    assert_eq!(row["picture"]["type"], "image/gif");
    // There is no other address for them.
    for path in [
        "/task/file?made=a_q7m2x9k4ta",
        "/tasks/file",
        "/task?task=k_q7m2x9k4ta&made=a_q7m2x9k4ta",
    ] {
        assert!(him.get(path).await.status >= 400, "{path}");
    }
}

/// No page can bring a talk of his Diary into a task, or ask for tasks of one.
#[tokio::test]
async fn c6_nothing_of_a_diary_talk_gets_into_a_task() {
    let (_data, door, him) = with_tasks().await;
    let new = him.does("add", json!({"text": "Plant basil"})).await;
    let id = &new["task"];
    let before = asked_of_tasks(&door);
    for name in ["talk", "day", "ticket"] {
        for (what, more) in [
            ("add", json!({"text": "x"})),
            ("reply", json!({"task": id, "text": "x"})),
            (
                "answer",
                json!({"task": id, "question": "n_1", "choice": 0}),
            ),
            ("retry", json!({"task": id})),
            ("done", json!({"task": id})),
            ("stop", json!({"task": id})),
            ("opened", json!({"task": id, "outcome": 1})),
        ] {
            let mut body = act(what, more);
            body[name] = json!("2026-12-29");
            assert_eq!(
                code(&him.post("/task", body).await),
                (400, "bad_request".into()),
                "{what} {name}"
            );
        }
        let one = format!("/task?task={}&{name}=2026-12-29", id.as_str().unwrap());
        for path in [format!("/tasks?{name}=2026-12-29"), one] {
            assert_eq!(code(&him.get(&path).await), (400, "bad_request".into()));
        }
    }
    assert_eq!(asked_of_tasks(&door), before, "the door was asked");
    // And what is told has no field for one, whatever the door sends.
    door.set(json!({"falsely": {"task": {"talk": "x", "day": "2026-12-29", "from": {"chat": "t_1", "message": "m_1", "day": "2026-12-29"}}}}));
    let row = him.get("/tasks").await.json()["tasks"][0].clone();
    assert!(row.get("talk").is_none() && row.get("day").is_none());
    assert_eq!(row["from"], json!({"chat": "t_1", "message": "m_1"}));
}

/// Puts into her real store what the made-up round of `play.py` doesn't make: files, a long record, a task under an answer.
const MORE_OF_HERS: &str = r#"
import importlib.util, json, sys
from pathlib import Path
root, folder, what = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]
spec = importlib.util.spec_from_file_location("her_tasks", root / "integrations/novie-heartbeat/plugin/tasks.py")
program = importlib.util.module_from_spec(spec); spec.loader.exec_module(program)
store = program.Tasks(folder / "her/plugin-data/novie-heartbeat")
ids = {row["title"]: row["task"] for row in store.listing()["rows"]}
if what == "files":
    png = bytes.fromhex("89504e470d0a1a0a0000000d4948445200000001000000010806000000" "1f15c4890000000d49444154789c6360f8cfc0f01f0005000201" "a5f645400000000049454e44ae426082")
    svg = b'<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><circle cx="4" cy="4" r="4"/></svg>'
    for name, data, made in (("lemon.png", png, "a_lemonpng01"), ("lemon.svg", svg, "a_lemonsvg01")):
        store.file_begins(ids["Frost list"], name, data, made)
        store.file_there(ids["Frost list"], made)
    for n in range(60):
        store.line(ids["Shed roof"], "Made-up line %d" % n)
elif what == "used":
    with store._ro() as db:
        run = db.execute("SELECT * FROM run").fetchone()
    store.used(run["task"], "terminal", run["session"])
else:
    state = json.loads((folder / "state.json").read_text())
    store.line(ids["Shed roof"], "Said beside an answer", under=state["chat"])
"#;

/// `play.py` without its made-up rounds: nobody works on anything, as while her service is away and only the door is up.
const NOBODY_WORKS: &str = r#"
import signal, sys, threading, types
sys.path.insert(0, sys.argv[1] + "/integrations/agents-door/tests")
sys.argv = ["play.py", sys.argv[2]]
import play
class Still(threading.Thread):
    def start(self):
        if getattr(self._target, "__name__", "") != "rounds":
            super().start()
play.threading = types.SimpleNamespace(**{**vars(threading), "Thread": Still})
signal.pthread_sigmask(signal.SIG_BLOCK, {signal.SIGINT, signal.SIGTERM})
play.main()
"#;

/// Starts it and waits for its new pass.
fn played(how: &mut Command) -> (Child, String) {
    let mut play = how.stdout(Stdio::piped()).spawn().unwrap();
    let mut said = std::io::BufReader::new(play.stdout.take().unwrap()).lines();
    let pass = said
        .by_ref()
        .map_while(Result::ok)
        .find_map(|line| line.strip_prefix("pass:").map(|p| p.trim().to_owned()))
        .unwrap_or_default();
    // Read on in the background, or it would stop at a full pipe.
    std::thread::spawn(move || said.for_each(drop));
    (play, pass)
}

/// Our server against her real door code: `NOEVIA_HER_DOOR` is a checkout of it (its `play.py` runs a made-up Novie with a task in every settled
/// state). What the page is told goes to `NOEVIA_HER_SAID`, so that the page can be drawn from it. Not part of an ordinary run: `-- --ignored`.
#[tokio::test]
#[ignore = "needs a checkout of her door: NOEVIA_HER_DOOR"]
async fn her_real_door_and_this_server_understand_each_other() {
    let root = std::env::var("NOEVIA_HER_DOOR").expect("NOEVIA_HER_DOOR");
    let place = tempfile::tempdir().unwrap();
    let mut play = Command::new("python3")
        .arg(Path::new(&root).join("integrations/agents-door/tests/play.py"))
        .arg(place.path().join("p"))
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut said = std::io::BufReader::new(play.stdout.take().unwrap()).lines();
    let mut after = |name: &str| loop {
        let line = said.next().expect("play.py ended").unwrap();
        if let Some(rest) = line.strip_prefix(name) {
            return rest.trim().to_owned();
        }
    };
    let (command, pass) = (after("command:"), after("pass:"));
    let more_of_hers = |what: &str| {
        let done = Command::new("python3")
            .args(["-c", MORE_OF_HERS, &root])
            .arg(place.path().join("p"))
            .arg(what)
            .output()
            .unwrap();
        assert!(
            done.status.success(),
            "{}",
            String::from_utf8_lossy(&done.stderr)
        );
    };
    more_of_hers("files");

    let (data, door, _) = tab().await;
    write(
        &door.dir.path().join("bin/ssh"),
        &format!(
            "#!/bin/sh\nPYTHONPATH='{}' PATH=/usr/bin:/bin:/usr/local/bin exec {command}\n",
            std::env::var("PYTHONPATH").unwrap_or_default()
        ),
        0o700,
    );
    let at = front(data.path(), Some(&door)).await;
    let token = ADMIN
        .split(';')
        .next()
        .and_then(|c| c.split_once('='))
        .unwrap()
        .1;
    let seal = hex(&format!("novie-tab\0{}", hex(token)));
    let him = Him {
        at,
        cookie: format!("{ADMIN}; noevia_novie_pass={}.{pass}", &seal[..16]),
    };

    let state = him.get("/status").await.json();
    assert_eq!(state["unlocked"], true, "{state}");
    let first = him.number().await;
    let list = him.get("/tasks").await;
    assert_eq!(list.status, 200, "{}", list.text);
    let list = list.json();
    let rows = list["tasks"].as_array().unwrap().clone();
    let states: BTreeSet<&str> = rows.iter().map(|r| r["state"].as_str().unwrap()).collect();
    for want in [
        "needs_you",
        "ready",
        "failed",
        "done",
        "declined",
        "stopped",
    ] {
        assert!(states.contains(want), "{want}: {states:?}");
    }
    assert!(!states.contains("unknown"));
    let mut whole = Vec::new();
    for row in &rows {
        let one = him.task(&row["task"]).await;
        for word in [&one["whose"], &one["origin"]] {
            assert_ne!(word, "unknown");
        }
        for entry in one["record"].as_array().unwrap() {
            assert_ne!(entry["kind"], "unknown");
            assert_ne!(entry["event"], "unknown", "{entry}");
        }
        whole.push(one);
    }

    // Her files: every one an entry, and the picture is the newest that is made of points.
    let named = |title: &str| whole.iter().find(|t| t["title"] == title).unwrap();
    let frost = named("Frost list");
    assert_eq!(
        (&frost["made"], &frost["picture"]["made"]),
        (&json!(2), &json!("a_lemonpng01"))
    );
    assert_eq!(
        (&frost["picture"]["name"], &frost["picture"]["type"]),
        (&json!("lemon.png"), &json!("image/png"))
    );
    assert!(frost["files"]
        .as_array()
        .unwrap()
        .contains(&frost["picture"]));
    assert_eq!(frost["files"].as_array().unwrap().len(), 2);
    let under = |e: &&Value| e["files"][0]["made"] == "a_lemonsvg01";
    assert!(frost["record"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| under(&e)));
    let row = rows.iter().find(|r| r["title"] == "Frost list").unwrap();
    assert_eq!(row["picture"], frost["picture"]);
    // A record of more than one page.
    let roof = named("Shed roof");
    let path = |before: &Value| {
        format!(
            "/task?task={}&before={}",
            roof["task"].as_str().unwrap(),
            before.as_str().unwrap()
        )
    };
    let earlier = him.get(&path(&roof["older"])).await;
    assert_eq!(earlier.status, 200, "{}", earlier.text);
    assert!(earlier.json()["record"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["event"] == "stopped"));

    // The question: his answer settles it, and the same write again changes nothing.
    let asks = whole.iter().find(|t| t["state"] == "needs_you").unwrap();
    let record = asks["record"].as_array().unwrap();
    let question = &record.iter().find(|e| e["kind"] == "question").unwrap()["entry"];
    let answer = act(
        "answer",
        json!({"task": asks["task"], "question": question, "choice": 1}),
    );
    let one = him.post("/task", answer.clone()).await;
    assert_eq!(one.status, 200, "{}", one.text);
    let again = him.post("/task", answer).await.json();
    assert_eq!(again["repeated"], true);
    let late = him
        .does(
            "answer",
            json!({"task": asks["task"], "question": question, "text": "Peas"}),
        )
        .await;
    assert_eq!(late["settled"]["question"], *question);
    let settled = late["record"].as_array().unwrap();
    let kept = settled.iter().find(|e| e["entry"] == *question).unwrap();
    assert_eq!(kept["answer"], "Beans");

    let ready = whole.iter().find(|t| t["state"] == "ready").unwrap();
    let opened = json!({"task": ready["task"], "outcome": ready["outcome"]});
    assert_eq!(him.does("opened", opened).await["opened"], ready["outcome"]);
    let done = him.does("done", json!({"task": ready["task"]})).await;
    assert_eq!(done["state"], "done");
    let failed = whole.iter().find(|t| t["state"] == "failed").unwrap();
    let retried = him.does("retry", json!({"task": failed["task"]})).await;
    assert!(["waiting", "working"].contains(&retried["state"].as_str().unwrap()));
    let twice = him
        .post("/task", act("retry", json!({"task": failed["task"]})))
        .await;
    assert_eq!(code(&twice), (409, "moved_on".into()));

    let add = act("add", json!({"text": "Look after the made-up lemon tree"}));
    let asks = format!("/task-write?write={}", add["write"].as_str().unwrap());
    assert_eq!(him.get(&asks).await.json(), json!({"arrived": false}));
    let new = him.post("/task", add.clone()).await;
    assert_eq!(new.status, 200, "{}", new.text);
    let new = new.json();
    assert_eq!(him.get(&asks).await.json(), json!({"arrived": true}));
    assert_eq!(
        him.post("/task", add).await.json()["task"],
        new["task"],
        "the same write is the same task"
    );
    let file = him.whole_file("list%20one.txt", "made up").await;
    let replied = him
        .does(
            "reply",
            json!({"task": new["task"], "text": "Two lines,\nmade up", "files": [file]}),
        )
        .await;
    let his = replied["record"].as_array().unwrap().last().unwrap();
    assert_eq!(his["files"], json!([{"name": "list one.txt"}]));
    // With an unlock her door no longer knows: it stops as well, and tells as little.
    let old = him
        .does("add", json!({"text": "Another made-up one"}))
        .await;
    let last = if pass.ends_with('0') { "1" } else { "0" };
    let was = Him {
        at,
        cookie: format!(
            "{ADMIN}; noevia_novie_pass={}.{}{last}",
            &seal[..16],
            &pass[..pass.len() - 1]
        ),
    };
    assert_eq!(code(&was.get("/tasks").await), (423, "locked".into()));
    let said = was
        .post("/task", act("stop", json!({"task": old["task"]})))
        .await;
    assert_eq!((said.status, said.json()), (200, json!({"stopping": true})));
    let now = him.task(&old["task"]).await;
    assert!(now["state"] == "stopped" || now["stopping"] == true, "{now}");
    // Without an unlock: it stops, and nothing of it is told.
    let locked = Him::new(at);
    let stop = act("stop", json!({"task": new["task"]}));
    let said = locked.post("/task", stop).await;
    assert_eq!((said.status, said.json()), (200, json!({"stopping": true})));
    let unknown = act("stop", json!({"task": "k_0000000000"}));
    assert_eq!(
        code(&locked.post("/task", unknown).await),
        (409, "not_found".into())
    );
    assert!(him.number().await > first);

    // A task an answer of hers has changed is named with it, at once and in the history.
    let (_, rest) = him.say_until("Hello, made up", "text").await;
    more_of_hers("under");
    let rest = rest.collect().await.unwrap().to_bytes();
    let rest = events(&String::from_utf8_lossy(&rest));
    let name = json!([{"task": roof["task"], "title": "Shed roof"}]);
    let reply = rest.iter().find(|e| e["event"] == "reply").unwrap();
    assert_eq!(reply["tasks"], name);
    // Its made-up Hermes doesn't write every talk down: where the answer is in the history, the name stands with it.
    let kept = him.get("/history").await.json();
    let all = kept["messages"].as_array().unwrap();
    let answer = reply["text"].as_str().unwrap();
    let said = |m: &&Value| m["text"].as_str() == Some(answer);
    let written = all.iter().any(|m| said(&m));
    assert!(!written || all.iter().any(|m| m["tasks"] == name));
    println!("her real door: the answer stands in the history: {written}");

    // What has come back into the talk.
    let history = him.get("/history").await.json();
    let backs: Vec<&Value> = history["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m.get("back"))
        .collect();
    assert!(backs.iter().any(|b| b["kind"] == "question"), "{backs:?}");
    assert!(backs.iter().any(|b| b["kind"] == "result"), "{backs:?}");
    if let Some(to) = std::env::var_os("NOEVIA_HER_SAID") {
        let last = him.get("/tasks").await.json();
        std::fs::write(
            to,
            json!({"list": list, "tasks": whole, "later": last, "history": history}).to_string(),
        )
        .unwrap();
    }
    println!(
        "her real door: {} tasks, {} states, {} cards in the talk",
        rows.len(),
        states.len(),
        backs.len()
    );
    // Checks 1 and 7 of his: how long it takes to "working", and her door killed in the middle of it.
    let more = him
        .does("add", json!({"text": "A made-up packing list"}))
        .await;
    let id = more["task"].clone();
    let added = std::time::Instant::now();
    let reach = |him: Him, id: Value, want: &'static [&'static str]| async move {
        for _ in 0..600 {
            let said = him
                .get(&format!("/task?task={}", id.as_str().unwrap()))
                .await;
            if said.status == 200 && want.contains(&said.json()["state"].as_str().unwrap()) {
                return said.json();
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        panic!("never {want:?}");
    };
    let same = |him: &Him| Him {
        at: him.at,
        cookie: him.cookie.clone(),
    };
    reach(same(&him), id.clone(), &["working"]).await;
    println!(
        "her real door: {:.1} s to working, behind what waited before it",
        added.elapsed().as_secs_f32()
    );
    let all = |list: Value| -> BTreeSet<String> {
        let rows = list["tasks"].as_array().unwrap().clone();
        rows.iter().map(|r| r["task"].to_string()).collect()
    };
    let before = all(him.get("/tasks").await.json());
    play.kill().unwrap();
    let _ = play.wait();
    assert_eq!(him.get("/tasks").await.status, 503, "nobody is there");
    // First only the door is there again, and nobody who works.
    let (mut still, pass) = played(
        Command::new("python3")
            .args(["-c", NOBODY_WORKS, &root])
            .arg(place.path().join("p")),
    );
    let him = Him {
        at,
        cookie: format!("{ADMIN}; noevia_novie_pass={}.{pass}", &seal[..16]),
    };
    let cut_off = him.task(&id).await;
    assert_eq!(
        (&cut_off["state"], &cut_off["can"]["stop"]),
        (&json!("checking"), &json!(true)),
        "neither working nor done: {cut_off}"
    );
    let row = |list: Value| -> Value {
        let rows = list["tasks"].as_array().unwrap().clone();
        rows.into_iter().find(|r| r["task"] == id).unwrap()
    };
    assert_eq!(row(him.get("/tasks").await.json())["state"], "checking");
    more_of_hers("used"); // that round had run a command
    still.kill().unwrap();
    let _ = still.wait();
    let (mut play, pass) = played(
        Command::new("python3")
            .arg(Path::new(&root).join("integrations/agents-door/tests/play.py"))
            .arg(place.path().join("p")),
    );
    // Our server anew as well.
    let him = Him {
        at: front(data.path(), Some(&door)).await,
        cookie: format!("{ADMIN}; noevia_novie_pass={}.{pass}", &seal[..16]),
    };
    assert_eq!(
        all(him.get("/tasks").await.json()),
        before,
        "none lost, none twice"
    );
    let asks = reach(
        same(&him),
        id.clone(),
        &["needs_you", "ready", "failed", "done"],
    )
    .await;
    assert_eq!(
        (&asks["state"], &asks["fixed"]),
        (&json!("needs_you"), &json!("repeat")),
        "what may have been done is not done again by itself: {asks}"
    );
    assert_eq!(
        asks["question"],
        "This step had already run a command before it stopped. Do it again?"
    );
    let record = asks["record"].as_array().unwrap();
    let question = record.iter().rfind(|e| e["kind"] == "question").unwrap();
    assert_eq!(
        (&question["fixed"], &question["choices"]),
        (&json!("repeat"), &json!(["Do it again", "Skip it"]))
    );
    let again = json!({"task": id, "question": question["entry"], "choice": 0});
    him.does("answer", again).await;
    let ended = reach(
        same(&him),
        id.clone(),
        &["ready", "needs_you", "failed", "done"],
    )
    .await;
    assert_eq!(ended["state"], "ready", "it goes on and ends");
    println!("her real door: killed in the middle, the task ended ready");
    // By its own number, and it ends by itself.
    let _ = Command::new("kill")
        .args(["-TERM", &play.id().to_string()])
        .status();
    let _ = play.wait();
}
