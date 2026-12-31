//! His tasks for Novie (`src/novie_tab/tasks.rs`) against the made-up door: saved before they are sent, each in a talk of its own, asked about and never
//! guessed when nobody read along, and nothing else kept. The letters are those of the conditions these tests were agreed by.

use super::*;
use noevia_server::novie_tab::tasks::FILE;

/// The app in a runtime of its own, so that it can go as in a crash: every task and every `ssh` of it at once.
struct Running {
    at: SocketAddr,
    runtime: Option<tokio::runtime::Runtime>,
}

fn with_tasks(data: &Path, door: &Door) -> HashMap<&'static str, String> {
    let mut env = environment(data, Some(door));
    env.insert("NOEVIA_NOVIE_TASKS", "1".into());
    env.insert("NOEVIA_TRY_NEW_ACCOUNTS", A.into());
    env
}

impl Running {
    fn start(data: &Path, door: &Door) -> Running {
        let env = with_tasks(data, door);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let (tell, told) = std::sync::mpsc::channel();
        runtime.spawn(async move { tell.send(front_of(env).await).unwrap() });
        let at = told.recv().unwrap();
        Running {
            at,
            runtime: Some(runtime),
        }
    }
    /// It is gone, and another one stands in its place. His browser still has the same unlock.
    fn again(self, data: &Path, door: &Door, him: &mut Him) -> Running {
        drop(self);
        let app = Running::start(data, door);
        him.at = app.at;
        app
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

async fn begin() -> (tempfile::TempDir, Door, Running, Him) {
    let data = tempfile::tempdir().unwrap();
    accounts(data.path());
    let door = Door::open();
    let app = Running::start(data.path(), &door);
    let mut him = Him::new(app.at);
    him.unlock(&door).await;
    (data, door, app, him)
}

fn act(what: &str, more: Value) -> Value {
    let mut all = json!({"act": what, "write": uuid()});
    all.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    all
}

impl Him {
    async fn does(&self, what: &str, more: Value) -> Value {
        let said = self.post("/task", act(what, more)).await;
        assert_eq!(said.status, 200, "{what}: {}", said.text);
        said.json()["task"].clone()
    }
    /// Something about this task that needs nothing but its name.
    async fn just(&self, what: &str, task: &Value) -> Value {
        self.does(what, json!({"task": task["task"]})).await
    }
    async fn add(&self, text: &str) -> Value {
        self.does("add", json!({"text": text})).await
    }
    async fn tasks(&self) -> Vec<Value> {
        let said = self.get("/tasks").await;
        assert_eq!(said.status, 200, "{}", said.text);
        said.json()["tasks"].as_array().unwrap().clone()
    }
    async fn task(&self, task: &Value) -> Value {
        let id = task["task"].as_str().unwrap();
        let said = self.get(&format!("/task?task={id}")).await;
        assert_eq!(said.status, 200, "{}", said.text);
        said.json()["task"].clone()
    }
    async fn press(&self, what: &str, task: &Value) -> Said {
        self.post("/task", act(what, json!({"task": task["task"]})))
            .await
    }
    async fn answer(&self, asks: &Value, how: Value) -> Said {
        let mut more = json!({"task": asks["task"], "question": asks["round"]});
        more.as_object_mut()
            .unwrap()
            .extend(how.as_object().unwrap().clone());
        self.post("/task", act("answer", more)).await
    }
    /// The task, once it stands like that. He looks at her meanwhile, as her page does.
    async fn until(&self, task: &Value, state: &str) -> Value {
        for _ in 0..240 {
            assert_eq!(self.get("/status").await.status, 200);
            let now = self.task(task).await;
            if now["state"] == state {
                return now;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("never {state}: {:?}", self.tasks().await);
    }
}

fn sent(door: &Door, what: &str) -> Vec<Value> {
    door.heard()
        .into_iter()
        .filter(|h| h["do"] == what)
        .collect()
}

/// Everything in the file and beside it, as it lies on the disk.
fn on_disk(data: &Path) -> String {
    let mut all = Vec::new();
    for end in ["", "-wal", "-shm", "-journal"] {
        all.extend(std::fs::read(data.join(format!("{FILE}{end}"))).unwrap_or_default());
    }
    String::from_utf8_lossy(&all).into_owned()
}

const ASKS: &str =
    "I can do that two ways.\n\nTASK-QUESTION: Cold or warm weather?\n- Cold\n- Warm";

// ── His own list, as far as the server can show it ──

#[tokio::test]
async fn a_task_is_asked_about_answered_and_only_he_ends_it() {
    let (_data, door, _app, him) = begin().await;
    door.set(json!({"says": [{"text": ASKS}, {"text": "A coat and a hat."}]}));
    let task = him.add("  Make a packing list  ").await;
    assert_eq!(
        (&task["state"], &task["title"]),
        (&json!("waiting"), &json!("Make a packing list")),
        "she hasn't said a word yet"
    );
    // While she has it there is nothing to end, and no second one beside it.
    let moved = (409, "moved_on".to_owned());
    assert_eq!(code(&him.press("done", &task).await), moved);
    let second = act("add", json!({"text": "Another"}));
    assert_eq!(
        code(&him.post("/task", second).await),
        (409, "one_at_a_time".into())
    );

    let asks = him.until(&task, "needs_you").await;
    assert_eq!(
        (
            &asks["why"],
            &asks["question"],
            &asks["choices"],
            &asks["result"]
        ),
        (
            &json!("question"),
            &json!("Cold or warm weather?"),
            &json!(["Cold", "Warm"]),
            &json!("I can do that two ways.")
        )
    );
    assert_eq!(him.get("/tasks").await.json()["needs_you"], 1);
    assert_eq!(code(&him.press("done", &asks).await), moved);
    let on = him.answer(&asks, json!({"choice": 0})).await;
    assert_eq!(on.json()["task"]["state"], "waiting", "{}", on.text);
    let ready = him.until(&task, "ready").await;
    assert_eq!(
        (&ready["result"], &ready["question"], &ready["can"]["done"]),
        (&json!("A coat and a hat."), &Value::Null, &json!(true))
    );
    // Another browser of his sees the same.
    let mut other = Him::new(him.at);
    other.cookie = other.cookie.replace("admin-token", "second-session");
    assert_eq!(code(&other.get("/tasks").await), (423, "locked".into()));
    let asked = other.post("/unlock", json!({"step": "begin"})).await.json();
    let touch = json!({"step": "answer", "challenge_id": asked["challenge_id"], "credential": door.touch(&asked)});
    let said = other.post("/unlock", touch).await;
    let pass = said.cookies()[0].split(';').next().unwrap().to_owned();
    other.cookie = format!("{}; {pass}", other.cookie);
    assert_eq!(other.task(&task).await, ready);

    // He asks for more: the same task goes on, and fails.
    let more = json!({"task": task["task"], "text": "#fail-model And the shoes?"});
    him.does("reply", more).await;
    let failed = him.until(&task, "failed").await;
    assert_eq!(
        (&failed["why"], &failed["result"]),
        (&json!("model"), &Value::Null)
    );
    assert_eq!(him.just("done", &failed).await["state"], "done");
    let late = json!({"task": task["task"], "text": "more"});
    assert_eq!(code(&him.post("/task", act("reply", late)).await), moved);
    assert_eq!(him.tasks().await.len(), 1);
}

#[tokio::test]
async fn an_ordinary_message_makes_no_task_and_is_kept_nowhere() {
    let (data, _door, _app, him) = begin().await;
    him.say("#tool ORDINARYword about the shelf").await;
    assert_eq!(him.tasks().await, Vec::<Value>::new());
    let task = him.add("Plan the shelf").await;
    him.until(&task, "ready").await;
    him.say("ORDINARYword again").await;
    assert_eq!(him.tasks().await.len(), 1);
    let disk = on_disk(data.path());
    assert!(disk.contains("Plan the shelf") && !disk.contains("ORDINARYword"));
}

/// Each ending of hers, and what the task says then.
#[tokio::test]
async fn every_ending_has_its_state() {
    let (_data, _door, _app, him) = begin().await;
    for (words, state, why) in [
        ("#fail-limit", "ready", json!("limit")),
        ("#fail-model", "failed", json!("model")),
        ("#fail-too_long", "failed", json!("too_long")),
        ("#fail-door", "failed", json!("failed")),
        ("#fail-something_new", "failed", json!("failed")),
        // She has it, and answers when she is back or when the line is there again.
        ("#fail-kept", "ready", Value::Null),
        ("#fail-away", "ready", Value::Null),
    ] {
        let task = him.add(&format!("{words} Plan the shelf")).await;
        let mut seen = BTreeSet::new();
        let over = loop {
            him.get("/status").await;
            let now = him.task(&task).await;
            seen.insert(now["state"].as_str().unwrap().to_owned());
            if now["state"] == state {
                break now;
            }
            assert!(seen.len() < 6, "{words}: {seen:?}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        assert_eq!(over["why"], why, "{words}");
        if words == "#fail-away" {
            assert!(seen.contains("checking"), "{seen:?}");
        }
        assert!(!seen.contains("failed") || state == "failed", "{words}");
        him.just("done", &over).await;
    }
}

// ── One talk for each task ──

#[tokio::test]
async fn each_task_has_a_talk_of_its_own_and_his_open_one_hears_nothing() {
    let (_data, door, _app, him) = begin().await;
    door.set(json!({"says": [{"text": "One."}, {"text": "Two."}]}));
    let one = him.add("First").await;
    him.until(&one, "ready").await;
    let two = him.add("Second").await;
    him.until(&two, "ready").await;
    let state = door.test(json!({"test": "state"}));
    assert_eq!(state["history"], json!([]), "his open talk");
    let owns = state["owns"].as_array().unwrap();
    assert_eq!(owns.len(), 2);
    for (own, words) in owns.iter().zip(["First", "Second"]) {
        let (key, all) = (own["own"].as_str().unwrap(), own["history"].to_string());
        assert!(key.len() == 43 && all.contains(words));
        // The key is the server's alone.
        for path in ["/tasks", "/status", "/history"] {
            assert!(!him.get(path).await.text.contains(key));
        }
    }
    // The page reads the talk of the task it shows, with his words and, beside them, exactly what went along.
    let whole = him.task(&one).await;
    let talk = whole["talk"].as_array().unwrap();
    assert_eq!(talk.len(), 2);
    assert_eq!(
        (&talk[0]["text"], &talk[1]["text"]),
        (&json!("First"), &json!("One."))
    );
    let along = talk[0]["along"].as_array().unwrap();
    let sent = &sent(&door, "send")[0];
    assert_eq!(
        json!(format!(
            "{}First{}",
            along[0].as_str().unwrap(),
            along[1].as_str().unwrap()
        )),
        sent["text"]
    );
    assert!(!whole.to_string().contains(owns[0]["own"].as_str().unwrap()));
    assert!(him.get("/history").await.json()["messages"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn a_door_without_talks_for_tasks_is_sent_nothing() {
    let (data, door, _app, him) = begin().await;
    door.set(json!({"noOwn": true}));
    assert_eq!(him.get("/status").await.json().get("tasks"), None);
    assert_eq!(code(&him.get("/tasks").await), (400, "bad_request".into()));
    let add = act("add", json!({"text": MARKER}));
    assert_eq!(
        code(&him.post("/task", add).await),
        (400, "bad_request".into())
    );
    assert!(sent(&door, "send").is_empty());
    assert!(!on_disk(data.path()).contains(MARKER));
    // His talk is what it always was.
    assert!(names(&him.say("Hello").await).contains(&"reply"));
}

#[tokio::test]
async fn both_switches_or_nothing_at_all() {
    for (saves, may) in [(false, true), (true, false), (false, false)] {
        let data = tempfile::tempdir().unwrap();
        accounts(data.path());
        let door = Door::open();
        let mut env = with_tasks(data.path(), &door);
        if !saves {
            env.remove("NOEVIA_NOVIE_TASKS");
        }
        if !may {
            env.insert("NOEVIA_TRY_NEW_ACCOUNTS", C.into());
        }
        let mut him = Him::new(front_of(env).await);
        him.unlock(&door).await;
        assert_eq!(him.get("/status").await.json().get("tasks"), None);
        for path in ["/tasks", "/task?task=x", "/task-write?write=x"] {
            assert_eq!(him.get(path).await.status, 404, "{saves} {may} {path}");
        }
        let add = act("add", json!({"text": "Plan the shelf"}));
        assert_eq!(him.post("/task", add).await.status, 404);
        assert!(!data.path().join(FILE).exists() && sent(&door, "send").is_empty());
    }
}

// ── Saved, then sent, and once ──

#[tokio::test]
async fn the_same_press_twice_is_one_task_said_once() {
    let (_data, door, _app, him) = begin().await;
    let body = act("add", json!({"text": "Plan the shelf"}));
    let (one, two) = tokio::join!(
        him.post("/task", body.clone()),
        him.post("/task", body.clone())
    );
    assert_eq!((one.status, two.status), (200, 200), "{}", two.text);
    let task = one.json()["task"].clone();
    assert_eq!(task["task"], two.json()["task"]["task"]);
    him.until(&task, "ready").await;
    let again = him.post("/task", body.clone()).await.json();
    assert_eq!(again["task"]["state"], "ready");
    assert_eq!(sent(&door, "send").len(), 1);
    // The number belongs to these words.
    let mut other = body.clone();
    other["text"] = json!("Something else");
    assert_eq!(
        code(&him.post("/task", other).await),
        (409, "other_text".into())
    );
    // Whether it has arrived can be asked, and asking changes nothing.
    let there = |write: String| {
        let him = &him;
        async move { him.get(&format!("/task-write?write={write}")).await.json()["arrived"].clone() }
    };
    let write = body["write"].as_str().unwrap().to_owned();
    assert_eq!(
        (there(write).await, there(uuid()).await),
        (json!(true), json!(false))
    );
    // "Try again" over a broken line, too.
    let task = him.add("#fail-model Plan the roof").await;
    him.until(&task, "failed").await;
    let retry = act("retry", json!({"task": task["task"]}));
    for _ in 0..2 {
        assert_eq!(him.post("/task", retry.clone()).await.status, 200);
    }
    him.until(&task, "failed").await;
    assert_eq!(sent(&door, "send").len(), 3);
}

/// A file that can't be read takes nothing from Our talk: what she asks there can be allowed and denied as ever.
#[tokio::test]
async fn a_broken_file_leaves_his_open_talk_alone() {
    let (data, door, _app, him) = begin().await;
    std::fs::write(data.path().join(FILE), "no database at all, and longer than a header is".repeat(9)).unwrap();
    let (card, rest) = him.say_until("#command", "approval").await;
    let mut other = question(&card, "deny");
    other["task"] = json!(uuid());
    assert!(him.post("/approval", other).await.status >= 400);
    assert!(sent(&door, "approval").is_empty());
    assert_eq!(him.post("/approval", question(&card, "deny")).await.status, 200);
    drop(rest);
    let (card, _rest) = him.say_until("#command", "approval").await;
    let said = allow(&him, &door, &card, None).await;
    assert_eq!((said.status, said.json()), (200, json!({"choice": "once"})));
    assert!(sent(&door, "approval").iter().all(|a| a.get("own").is_none()));
}

/// Her question is in memory only, and his answer can't be saved: she still asks the same.
#[tokio::test]
async fn an_answer_that_cant_be_saved_leaves_her_question_there() {
    let (data, door, _app, him) = begin().await;
    door.set(json!({"diary": "missing", "says": [{"text": ASKS}]}));
    let task = him.add("Plan the shelf").await;
    let asks = him.until(&task, "needs_you").await;
    let c = Connection::open(data.path().join(FILE)).unwrap();
    c.execute_batch("CREATE TRIGGER no BEFORE INSERT ON turns BEGIN SELECT RAISE(ABORT,'full'); END")
        .unwrap();
    let said = him.answer(&asks, json!({"choice": 0})).await;
    assert_eq!(code(&said), (503, "not_kept".into()));
    let still = him.task(&task).await;
    assert_eq!((&still["question"], &still["choices"]), (&asks["question"], &asks["choices"]));
    c.execute_batch("DROP TRIGGER no").unwrap();
    assert_eq!(him.answer(&asks, json!({"choice": 0})).await.status, 200);
    // It is saved when he hears of it, and goes out after that.
    him.until(&task, "ready").await;
    assert_eq!(sent(&door, "send").len(), 2);
}

#[tokio::test]
async fn what_cant_be_saved_isnt_sent() {
    let (data, door, _app, him) = begin().await;
    std::fs::create_dir(data.path().join(FILE)).unwrap();
    let add = act("add", json!({"text": "Plan the shelf"}));
    assert_eq!(
        code(&him.post("/task", add).await),
        (503, "not_kept".into())
    );
    assert!(sent(&door, "send").is_empty());
    assert!(names(&him.say("Hello").await).contains(&"reply"));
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

/// D3. His app is shut at once or a moment later, with strangers who announce requests and never finish them: his words
/// were with us, so there is one task.
#[tokio::test]
async fn d3_an_app_that_is_shut_while_it_sends_leaves_exactly_one_task() {
    use tokio::io::AsyncWriteExt;
    let (_data, door, _app, him) = begin().await;
    let mut slow = Vec::new();
    for _ in 0..40 {
        let mut line = TcpStream::connect(him.at).await.unwrap();
        let half =
            "POST /api/novie-tab/task HTTP/1.1\r\nhost: front.test\r\ncontent-length: 90\r\n\r\n{";
        line.write_all(half.as_bytes()).await.unwrap();
        slow.push(line);
    }
    for (n, ms) in [None, None, Some(0), Some(1), Some(2), Some(5), Some(20)]
        .into_iter()
        .enumerate()
    {
        let add = act("add", json!({"text": format!("List {n}")}));
        let mut raw = as_sent(&him.headers(), &add);
        if n == 1 {
            let body = add.to_string();
            let (head, _) = raw.split_once("content-length").unwrap();
            let long = body.len();
            raw =
                format!("{head}transfer-encoding: chunked\r\n\r\n{long:x}\r\n{body}\r\n0\r\n\r\n");
        }
        let mut line = TcpStream::connect(him.at).await.unwrap();
        line.write_all(raw.as_bytes()).await.unwrap();
        if let Some(ms) = ms {
            tokio::time::sleep(Duration::from_millis(ms)).await;
        }
        drop(line);
        let mut mine = Vec::new();
        for _ in 0..100 {
            tokio::time::sleep(Duration::from_millis(30)).await;
            mine = him.tasks().await;
            mine.retain(|t| t["title"] == format!("List {n}"));
            if !mine.is_empty() {
                break;
            }
        }
        assert_eq!(mine.len(), 1, "his words were with us: {n}, {ms:?}");
        // The page that comes back sends the same once more.
        let same = him.post("/task", add).await.json()["task"].clone();
        assert_eq!(same["task"], mine[0]["task"]);
        him.until(&same, "ready").await;
        him.just("done", &same).await;
    }
    assert_eq!(him.tasks().await.len(), 7);
    assert_eq!(sent(&door, "send").len(), 7);
    drop(slow);
}

#[tokio::test]
async fn d3_a_write_that_is_too_long_or_a_strangers_gets_nowhere() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (_data, door, _app, him) = begin().await;
    let long = act("add", json!({"text": "x".repeat(70 * 1024)}));
    assert_eq!(him.post("/task", long.clone()).await.status, 413);
    // Without a length it is read no further than a write can be long.
    let raw = as_sent(&him.headers(), &json!({}));
    let (head, _) = raw.split_once("content-length").unwrap();
    let body = long.to_string();
    let raw = format!(
        "{head}connection: close\r\ntransfer-encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n",
        body.len()
    );
    let mut line = TcpStream::connect(him.at).await.unwrap();
    let _ = line.write_all(raw.as_bytes()).await;
    let mut said = Vec::new();
    let _ = line.read_to_end(&mut said).await;
    assert!(String::from_utf8_lossy(&said).starts_with("HTTP/1.1 413"));
    for cookie in ["", "cowork_session=nobody; cowork_csrf=csrf", OTHER_ADMIN] {
        let stranger = Him {
            at: him.at,
            cookie: cookie.into(),
        };
        let add = act("add", json!({"text": MARKER}));
        assert_ne!(stranger.post("/task", add).await.status, 200, "{cookie}");
        assert_ne!(stranger.get("/tasks").await.status, 200, "{cookie}");
    }
    // One who only announces something hears no at once: nobody waits for the rest of it, and it takes no place.
    let mut line = TcpStream::connect(him.at).await.unwrap();
    let half =
        "POST /api/novie-tab/task HTTP/1.1\r\nhost: front.test\r\ncontent-length: 90\r\n\r\n{";
    line.write_all(half.as_bytes()).await.unwrap();
    let mut said = [0; 12];
    let heard = tokio::time::timeout(Duration::from_secs(5), line.read_exact(&mut said)).await;
    assert!(heard.is_ok_and(|read| read.is_ok()), "a stranger is waited for");
    assert_ne!(&said, b"HTTP/1.1 200");
    assert!(sent(&door, "send").is_empty());
    assert!(him.tasks().await.is_empty());
}

// ── Nobody read along ──

#[tokio::test]
async fn an_app_that_goes_in_the_middle_finds_the_task_again() {
    let (data, door, app, mut him) = begin().await;
    door.set(json!({"diary": "missing", "says": [{"steps": [["searching", "Searching", "the shop"]], "ms": 2500, "text": "It is done.\n\nTASK-QUESTION: Order it?\n- Yes\n- No"}, {"text": "Ordered."}]}));
    let task = him.add("#notes Plan the shelf").await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    let app = app.again(data.path(), &door, &mut him);
    // Nobody knows yet how it stands, and that is what it says.
    assert_eq!(him.tasks().await[0]["state"], "checking");
    him.until(&task, "working").await;
    let asks = him.until(&task, "needs_you").await;
    assert_eq!(
        (&asks["question"], &asks["choices"]),
        (&json!("Order it?"), &json!(["Yes", "No"]))
    );
    assert_eq!(asks["result"], "It is done.", "and not her note before it");
    him.answer(&asks, json!({"choice": 0})).await;
    assert_eq!(him.until(&task, "ready").await["result"], "Ordered.");
    assert_eq!(sent(&door, "send").len(), 2, "nothing was sent to find out");
    drop(app);
}

/// Her door has said that she has it, and not a word of hers has come: she hasn't begun, and nobody says that she works.
#[tokio::test]
async fn that_she_has_it_is_no_sign_that_she_works() {
    let (data, _door, _app, him) = begin().await;
    let task = him.add("#silent Plan the shelf").await;
    let c = Connection::open(data.path().join(FILE)).unwrap();
    let has = "SELECT run IS NOT NULL FROM turns";
    let mut known = false;
    for _ in 0..200 {
        known = c.query_row(has, [], |r| r.get(0)).unwrap();
        if known {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(known, "her door has said that she has it");
    tokio::time::sleep(Duration::from_millis(400)).await;
    let now = him.task(&task).await;
    assert_eq!((&now["state"], &now["why"]), (&json!("waiting"), &Value::Null));
}

/// "Working" comes with her first sign. Before that she has it and hasn't begun, and it says why where her door does.
#[tokio::test]
async fn she_works_from_her_first_sign_on_and_not_before() {
    let (data, door, app, mut him) = begin().await;
    door.set(json!({"novie": "asleep"}));
    let task = him.add("#asleep #night Plan the shelf").await;
    let waits = him.until(&task, "waiting").await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    let now = him.task(&task).await;
    assert_eq!((&now["state"], &now["why"]), (&json!("waiting"), &json!("asleep")), "{waits}");
    // The same after a restart, from her door's own word.
    let app = app.again(data.path(), &door, &mut him);
    assert_eq!(him.until(&task, "waiting").await["why"], "asleep");
    door.set(json!({"novie": "awake"}));
    him.until(&task, "ready").await;
    // One she is at says so after a restart, too.
    let task = him.add("#tillstop Run it").await;
    him.until(&task, "working").await;
    // The one before is gone: otherwise it would still read along, and know how it ended.
    let _app = app.again(data.path(), &door, &mut him);
    assert_eq!(him.task(&task).await["state"], "checking");
    him.until(&task, "working").await;
    // What was found again is never written down as untouched.
    him.just("stop", &task).await;
    assert_eq!(him.until(&task, "stopped").await["kept"], false);
}

/// Her answer is over, and a helper of hers goes on: nothing is ready.
#[tokio::test]
async fn while_a_helper_is_at_it_nothing_is_ready() {
    let (data, door, _app, him) = begin().await;
    door.set(json!({"helpers": 1}));
    let task = him.add("Plan the shelf").await;
    for _ in 0..200 {
        let now = him.task(&task).await;
        assert_ne!(now["state"], "ready");
        if now["why"] == "helpers" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let now = him.task(&task).await;
    assert_eq!((&now["state"], &now["can"]["stop"]), (&json!("working"), &json!(false)));
    // A Stop that came too late for her: nothing is being stopped any more.
    let c = Connection::open(data.path().join(FILE)).unwrap();
    c.execute("UPDATE tasks SET stopping=2", []).unwrap();
    assert_eq!(him.task(&task).await["stopping"], false);
    // It is in no other's way.
    let other = him.add("Plan the roof").await;
    him.until(&other, "working").await;
    door.set(json!({"helpers": 0}));
    him.until(&task, "ready").await;
}

/// Her door doesn't know a message sent just now: it may still be on its way, and a second one could make two of it. Only
/// a minute later she didn't get it.
#[tokio::test]
async fn that_she_didnt_get_it_is_believed_a_minute_later() {
    let (data, door, app, mut him) = begin().await;
    let task = him.add("#tillstop Run it").await;
    him.until(&task, "working").await;
    let c = Connection::open(data.path().join(FILE)).unwrap();
    c.execute("UPDATE turns SET run=NULL", []).unwrap();
    door.set(json!({"forgetMessages": true}));
    let _app = app.again(data.path(), &door, &mut him);
    for _ in 0..8 {
        him.get("/status").await;
        assert_eq!(him.task(&task).await["state"], "checking");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    c.execute("UPDATE turns SET at=at-61000", []).unwrap();
    assert_eq!(him.until(&task, "failed").await["why"], "not_sent");
}

/// Her door takes no more just now: that is said, his words are still the task, and he can try again.
#[tokio::test]
async fn a_door_that_is_full_is_called_busy() {
    let (_data, door, _app, him) = begin().await;
    door.set(json!({"full": true}));
    let task = him.add("Plan the shelf").await;
    let failed = him.until(&task, "failed").await;
    assert_eq!((&failed["why"], &failed["can"]["retry"]), (&json!("busy"), &json!(true)));
    door.set(json!({"full": false}));
    him.just("retry", &task).await;
    him.until(&task, "ready").await;
}

/// Whatever her door says of a message, and when it can say nothing.
#[tokio::test]
async fn after_a_restart_only_her_doors_word_counts() {
    for (words, wait, forget, state, why) in [
        ("#tillstop", false, true, "unclear", Value::Null),
        ("#fail-model", true, false, "failed", json!("model")),
        ("#fail-limit", true, false, "ready", json!("limit")),
        ("Plan it", true, false, "ready", Value::Null),
    ] {
        let (data, door, app, mut him) = begin().await;
        let task = him.add(&format!("{words} the shelf")).await;
        if wait {
            // The app goes before it could write down how it ended.
            him.until(&task, state).await;
            let c = Connection::open(data.path().join(FILE)).unwrap();
            c.execute("UPDATE tasks SET state='working',why=NULL", [])
                .unwrap();
        } else {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        if forget {
            door.set(json!({"forgetMessages": true}));
        }
        let _app = app.again(data.path(), &door, &mut him);
        assert_eq!(him.task(&task).await["state"], "checking", "{words}");
        assert_eq!(him.until(&task, state).await["why"], why, "{words}");
        assert_eq!(sent(&door, "send").len(), 1, "{words}");
    }
}

/// She has answered, and her door doesn't name the message. Her words stand in the task's talk: then they are read there.
/// When they aren't there either it says so, and no empty result is shown as hers.
#[tokio::test]
async fn an_answer_whose_words_cant_be_found_is_said_to_be_that() {
    for there in [true, false] {
        let (data, door, app, mut him) = begin().await;
        door.set(json!({"noMessage": true, "says": [{"text": "A coat."}]}));
        // A small note of hers stands there, too, before the answer: that is none, also when nothing else is left there.
        let task = him.add("#notes Plan the shelf").await;
        him.until(&task, "ready").await;
        let c = Connection::open(data.path().join(FILE)).unwrap();
        c.execute("UPDATE tasks SET state='working',result=NULL", [])
            .unwrap();
        if !there {
            // Her talk has lost the answer. His words and her note are still there.
            c.execute("UPDATE tasks SET own=?1", ["k".repeat(43)])
                .unwrap();
            door.set(json!({"moved": "k".repeat(43)}));
        }
        drop(c);
        let _app = app.again(data.path(), &door, &mut him);
        let now = him.until(&task, "ready").await;
        if there {
            assert_eq!(
                (&now["why"], &now["result"]),
                (&Value::Null, &json!("A coat."))
            );
        } else {
            assert_eq!(
                (&now["why"], &now["result"]),
                (&json!("no_words"), &Value::Null)
            );
        }
    }
}

/// How many wait for him is in every look at her, also for a page that has never asked for the list.
#[tokio::test]
async fn how_many_wait_for_him_is_known_without_the_list() {
    let (data, door, app, mut him) = begin().await;
    let count = |s: Said| s.json()["tasks_need_him"].clone();
    assert_eq!(count(him.get("/status").await), 0);
    door.set(json!({"says": [{"text": ASKS}]}));
    let asks = him.add("Plan the shelf").await;
    him.until(&asks, "needs_you").await;
    let command = him.add("#command Clear the folder").await;
    him.until(&command, "needs_you").await;
    let _app = app.again(data.path(), &door, &mut him);
    // The command is known again once her door was asked.
    for _ in 0..100 {
        if count(him.get("/status").await) == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let state = him.get("/status").await.json();
    assert_eq!(
        (&state["tasks_need_him"], &state["approval"]["task"]),
        (&json!(2), &command["task"])
    );
}

/// She can't be reached: what is known isn't given out on an old unlock, and nothing is called over.
#[tokio::test]
async fn out_of_reach_nobody_can_say_and_an_old_unlock_shows_nothing() {
    let (_data, door, _app, him) = begin().await;
    door.set(json!({"says": [{"text": ASKS}]}));
    let task = him.add("Plan the shelf").await;
    him.until(&task, "needs_you").await;
    door.set(json!({"fail": "away"}));
    assert_eq!(code(&him.get("/tasks").await), (503, "away".into()));
    door.set(json!({"fail": null}));
    assert_eq!(him.tasks().await.len(), 1);
    // He locks her in this very browser, or the hours are over: at once nothing is shown any more, one look earlier or not.
    let kept = him.cookie.clone();
    him.post("/unlock", json!({"step": "lock"})).await;
    let gone = Him {
        at: him.at,
        cookie: kept,
    };
    for path in [
        "/tasks",
        &format!("/task?task={}", task["task"].as_str().unwrap()),
    ] {
        assert_eq!(code(&gone.get(path).await), (423, "locked".into()));
    }
    let more = act("done", json!({"task": task["task"]}));
    assert_eq!(
        code(&gone.post("/task", more).await),
        (423, "locked".into())
    );
}

// ── Stop ──

#[tokio::test]
async fn a_stop_counts_when_her_door_says_so_and_not_before() {
    let (_data, door, _app, him) = begin().await;
    let task = him.add("#tillstop Run it").await;
    him.until(&task, "working").await;
    // It can't be told: nothing says that it stops, now or later.
    door.set(json!({"fail": "door_failed"}));
    let said = him.press("stop", &task).await;
    assert_eq!(code(&said), (503, "door_failed".into()));
    door.set(json!({"fail": null}));
    let now = him.task(&task).await;
    assert_eq!(
        (&now["state"], &now["stopping"]),
        (&json!("working"), &json!(false))
    );
    assert_eq!(him.press("stop", &task).await.status, 200);
    him.until(&task, "stopped").await;

    // In the very moment in which he adds it, before she has said that she has it, and in every moment around that.
    for ms in [0, 0, 5, 15, 25, 35, 45, 60, 80] {
        let task = him.add("#tillstop Run it once more").await;
        tokio::time::sleep(Duration::from_millis(ms)).await;
        assert_eq!(him.press("stop", &task).await.status, 200);
        him.until(&task, "stopped").await;
    }

    // Locked, he can still stop, and hears nothing of the task.
    let task = him.add(&format!("#tillstop {MARKER}")).await;
    him.until(&task, "working").await;
    let locked = Him::new(him.at);
    let said = locked.press("stop", &task).await;
    assert_eq!((said.status, said.json()), (200, json!({"stopping": true})));
    him.until(&task, "stopped").await;
    let said = sent(&door, "stop");
    assert!(said
        .iter()
        .all(|s| s.get("pass").is_none() && s["own"].is_string()));

    // A question that waits is stopped here: she is at nothing.
    door.set(json!({"says": [{"text": ASKS}]}));
    let task = him.add("Plan the shelf").await;
    let asks = him.until(&task, "needs_you").await;
    assert_eq!(him.just("stop", &asks).await["state"], "stopped");
}

/// He answers her question and presses Stop in the same moment, in every order: she doesn't go on.
#[tokio::test]
async fn a_stop_beside_his_answer_wins() {
    let (_data, door, _app, him) = begin().await;
    for (answers, stops) in [(0, 0), (0, 0), (0, 1), (0, 3), (0, 8), (0, 20), (0, 60), (2, 0), (10, 0)] {
        door.set(json!({"says": [{"text": ASKS}]}));
        let task = him.add("Plan the shelf").await;
        let asks = him.until(&task, "needs_you").await;
        let after = |ms: u64| tokio::time::sleep(Duration::from_millis(ms));
        let answer = async {
            after(answers).await;
            him.answer(&asks, json!({"text": "#tillstop The short one"})).await.status
        };
        let stop = async {
            after(stops).await;
            him.press("stop", &task).await.status
        };
        let (answered, stopped) = tokio::join!(answer, stop);
        assert_eq!(stopped, 200, "{answers} {stops}");
        assert!(matches!(answered, 200 | 409), "{answers} {stops}: {answered}");
        him.until(&task, "stopped").await;
        // And so it stays.
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(him.task(&task).await["state"], "stopped", "{answers} {stops}");
    }
}

impl Him {
    /// The task, once that stands beside its state. He looks at her meanwhile.
    async fn until_so(&self, task: &Value, state: &str, why: Value) -> Value {
        for _ in 0..400 {
            assert_eq!(self.get("/status").await.status, 200);
            let now = self.task(task).await;
            if now["state"] == state && now["why"] == why {
                return now;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("never {state} {why}: {:?}", self.tasks().await);
    }
}

/// A Stop ends her turn, and not the helper she had sent out: that is said as long as her door says so, nothing is
/// claimed while nobody can say, and it holds up no other task.
#[tokio::test]
async fn a_stop_ends_her_turn_and_says_that_a_helper_goes_on() {
    let (data, door, app, mut him) = begin().await;
    door.set(json!({"helpers": 1}));
    let task = him.add("#tillstop Run it").await;
    him.until(&task, "working").await;
    him.just("stop", &task).await;
    let now = him.until_so(&task, "stopped", json!("helpers")).await;
    assert_eq!((&now["can"]["stop"], &now["can"]["reply"]), (&json!(false), &json!(true)));
    let other = him.add("#tillstop Another").await;
    him.until(&other, "working").await;
    // Nobody can say: neither that one is at it nor that none is. Then it is known again.
    door.set(json!({"noAnswer": true}));
    him.until_so(&task, "stopped", Value::Null).await;
    door.set(json!({"noAnswer": false}));
    him.until_so(&task, "stopped", json!("helpers")).await;
    // After a restart it is said only once her door has been asked.
    let _app = app.again(data.path(), &door, &mut him);
    assert_eq!(him.task(&task).await["why"], Value::Null);
    him.until_so(&task, "stopped", json!("helpers")).await;
    door.set(json!({"helpers": 0}));
    him.until_so(&task, "stopped", Value::Null).await;
    // The same after a Stop while she waited for his answer.
    him.just("stop", &other).await;
    him.until(&other, "stopped").await;
    door.set(json!({"helpers": 2, "says": [{"text": ASKS}]}));
    let asks = him.add("Plan the shelf").await;
    him.until(&asks, "needs_you").await;
    him.just("stop", &asks).await;
    him.until_so(&asks, "stopped", json!("helpers")).await;
}

/// Done ends it for him: nothing about a helper stays beside it, nobody would ever take that back.
#[tokio::test]
async fn done_after_such_a_stop_says_nothing_of_a_helper() {
    let (_data, door, _app, him) = begin().await;
    door.set(json!({"helpers": 1}));
    let task = him.add("#tillstop Run it").await;
    him.until(&task, "working").await;
    him.just("stop", &task).await;
    him.until_so(&task, "stopped", json!("helpers")).await;
    let done = him.just("done", &task).await;
    assert_eq!((&done["state"], &done["why"]), (&json!("done"), &Value::Null));
    assert_eq!(him.tasks().await[0]["why"], Value::Null);
}

/// Another task can't be read, so nobody gets to ask about the helper any more. Her page asks for the tasks only when the
/// number has changed: it hears all the same that nobody can say. This one waits as long as the app does.
#[tokio::test]
async fn a_helper_nobody_can_ask_about_is_taken_off_her_page() {
    let (data, door, _app, him) = begin().await;
    let other = him.add("Pack the coat").await;
    him.until(&other, "ready").await;
    door.set(json!({"helpers": 1}));
    let task = him.add("#tillstop Run it").await;
    him.until(&task, "working").await;
    him.just("stop", &task).await;
    him.until_so(&task, "stopped", json!("helpers")).await;
    door.set(json!({"noTalk": true}));
    let c = Connection::open(data.path().join(FILE)).unwrap();
    let lost = "UPDATE tasks SET state='checking' WHERE state='ready'";
    assert_eq!(c.execute(lost, []).unwrap(), 1);
    let mut number = him.get("/status").await.json()["tasks"].clone();
    let mut shown = him.task(&task).await;
    assert_eq!(shown["why"], "helpers");
    for _ in 0..240 {
        let now = him.get("/status").await;
        assert_eq!(now.status, 200);
        let now = now.json()["tasks"].clone();
        if now != number {
            (number, shown) = (now, him.task(&task).await);
        }
        if shown["why"] == Value::Null {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert_eq!((&shown["state"], &shown["why"]), (&json!("stopped"), &Value::Null));
    assert_eq!(him.task(&other).await["state"], "checking", "it still can't be read");
}

/// Nobody knew the run, and her door says that she is done and only a helper goes on: nothing goes out to be stopped, and
/// he doesn't hear that something was.
#[tokio::test]
async fn a_stop_that_finds_only_a_helper_stops_nothing() {
    let (data, door, _app, him) = begin().await;
    door.set(json!({"helpers": 1}));
    let task = him.add("Pack the coat").await;
    him.until_so(&task, "working", json!("helpers")).await;
    let c = Connection::open(data.path().join(FILE)).unwrap();
    c.execute("UPDATE turns SET run=NULL", []).unwrap();
    c.execute("UPDATE tasks SET state='checking',why=NULL", []).unwrap();
    let said = him.press("stop", &task).await;
    assert_eq!(code(&said), (409, "moved_on".into()));
    assert_eq!(sent(&door, "stop").len(), 0);
    let now = him.task(&task).await;
    assert_eq!((&now["state"], &now["why"]), (&json!("working"), &json!("helpers")));
}

/// The app went before it had written down which run it is. A Stop then asks her door for it and counts at once; without
/// his unlock nobody can ask, and he hears that it didn't get through.
#[tokio::test]
async fn a_stop_counts_though_the_run_was_never_written_down() {
    let (data, door, app, mut him) = begin().await;
    let task = him.add("#tillstop Run it").await;
    him.until(&task, "working").await;
    let c = Connection::open(data.path().join(FILE)).unwrap();
    let forget = "UPDATE turns SET run=NULL";
    c.execute(forget, []).unwrap();
    let _app = app.again(data.path(), &door, &mut him);
    let locked = Him::new(him.at);
    assert_eq!(code(&locked.press("stop", &task).await).1, "lost");
    assert_eq!(him.task(&task).await["stopping"], false);
    c.execute(forget, []).unwrap();
    assert_eq!(him.press("stop", &task).await.status, 200);
    him.until(&task, "stopped").await;
}

/// He allowed a command and stops her right after it: she stops, and it is known since when it may have run. Only then.
#[tokio::test]
async fn a_stop_after_an_allow_wins_and_the_time_of_the_allow_stays() {
    let (data, door, app, mut him) = begin().await;
    let from = noevia_server::identity::now_ms();
    let task = him.add("#command #holds Clear the folder").await;
    him.until(&task, "needs_you").await;
    assert_eq!(him.task(&task).await["allowed"], Value::Null);
    let card = him.card().await;
    // An "Allow" that her door refuses hasn't run anything.
    let mut wrong = question(&card, "once");
    wrong["task"] = task["task"].clone();
    wrong["step"] = json!("begin");
    let begun = him.post("/approval", wrong.clone()).await.json();
    wrong["step"] = json!("answer");
    wrong["challenge_id"] = begun["challenge_id"].clone();
    wrong["credential"] = door.touch(&begun);
    wrong["generation"] = json!(8);
    assert!(him.post("/approval", wrong).await.status >= 400);
    assert_eq!(him.task(&task).await["allowed"], Value::Null);
    let said = allow(&him, &door, &card, Some(&task["task"])).await;
    assert_eq!(said.status, 200, "{}", said.text);
    him.just("stop", &task).await;
    let now = him.until(&task, "stopped").await;
    let at = now["allowed"].as_i64().unwrap();
    assert!(from <= at && at <= noevia_server::identity::now_ms());
    let app = app.again(data.path(), &door, &mut him);
    assert_eq!(him.task(&task).await["allowed"], at);
    // His next message in it starts anew: what is stopped then is another run.
    him.does("reply", json!({"task": task["task"], "text": "#tillstop Go on"})).await;
    him.until(&task, "working").await;
    him.just("stop", &task).await;
    assert_eq!(him.until(&task, "stopped").await["allowed"], Value::Null);
    // A "Deny" is none.
    let other = him.add("#command #holds Clear the other").await;
    him.until(&other, "needs_you").await;
    let mut deny = question(&him.card().await, "deny");
    deny["task"] = other["task"].clone();
    assert_eq!(him.post("/approval", deny).await.status, 200);
    assert_eq!(him.until(&other, "ready").await["allowed"], Value::Null);
    drop(app);
}

/// Her door passed the Allow on and heard nothing: it says `away`, and nobody knows. The time stays, also when another
/// device of his, which had begun before that, answers now and hears that the question is over.
#[tokio::test]
async fn an_allow_nobody_can_answer_for_keeps_its_time() {
    let (_data, door, _app, him) = begin().await;
    let task = him.add("#command #holds Clear the folder").await;
    him.until(&task, "needs_you").await;
    let card = him.card().await;
    let mut both = Vec::new();
    for _ in 0..2 {
        let mut ask = question(&card, "once");
        ask["step"] = json!("begin");
        ask["task"] = task["task"].clone();
        let begun = him.post("/approval", ask.clone()).await;
        assert_eq!(begun.status, 200, "{}", begun.text);
        ask["step"] = json!("answer");
        ask["challenge_id"] = begun.json()["challenge_id"].clone();
        ask["credential"] = door.touch(&begun.json());
        both.push(ask);
    }
    door.set(json!({"yesLost": true}));
    let said = him.post("/approval", both[0].clone()).await;
    assert_eq!(code(&said).1, "away");
    let at = him.task(&task).await["allowed"].clone();
    assert!(at.is_i64());
    door.set(json!({"yesLost": false}));
    let late = him.post("/approval", both[1].clone()).await;
    assert_eq!(code(&late), (409, "approval_over".into()));
    let answers = sent(&door, "approval");
    let answers = answers.iter().filter(|a| a["step"] == "answer").count();
    assert_eq!(answers, 2, "both answers were at her door");
    assert_eq!(him.task(&task).await["allowed"], at);
    him.until(&task, "working").await;
    him.just("stop", &task).await;
    assert_eq!(him.until(&task, "stopped").await["allowed"], at);
}

/// After a restart: how the one she has stands comes before what she said in others, and doesn't wait for it.
#[tokio::test]
async fn what_she_said_before_holds_up_no_task_that_is_with_her() {
    let (data, door, app, mut him) = begin().await;
    let first = him.add("Pack the coat").await;
    him.until(&first, "ready").await;
    let task = him.add("#tillstop Run it").await;
    him.until(&task, "working").await;
    door.set(json!({"noTalk": true}));
    let _app = app.again(data.path(), &door, &mut him);
    assert_eq!(him.task(&task).await["state"], "checking");
    him.until(&task, "working").await;
    him.just("stop", &task).await;
    him.until(&task, "stopped").await;
}

/// The file of an app from before that: everything in it is there.
#[tokio::test]
async fn a_file_without_the_time_of_an_allow_goes_on() {
    let (data, door, app, mut him) = begin().await;
    let task = him.add("Plan the shelf").await;
    let was = him.until(&task, "ready").await;
    let c = Connection::open(data.path().join(FILE)).unwrap();
    c.execute_batch("ALTER TABLE turns DROP COLUMN allowed").unwrap();
    let _app = app.again(data.path(), &door, &mut him);
    let now = him.task(&task).await;
    assert_eq!((&now["state"], &now["title"], &now["allowed"]), (&was["state"], &was["title"], &Value::Null));
    let number: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
    assert_eq!(number, 1, "an app from before this still takes the file");
}

/// His Stop has looked, and no run was known. Before it is written down that he wants it, her first word comes, and whoever
/// reads it sees no Stop either. Between two looks it isn't lost: the file is held until both wait for it, one behind the
/// other.
#[tokio::test]
async fn a_stop_between_two_looks_is_not_lost() {
    let (data, door, _app, him) = begin().await;
    let him_locked = Him::new(him.at);
    let c = Connection::open(data.path().join(FILE)).unwrap();
    c.busy_timeout(Duration::from_secs(5)).unwrap();
    door.set(json!({"yesMs": 700}));
    for round in 0..5 {
        let task = him.add("#tillstop Run it").await;
        c.execute_batch("BEGIN EXCLUSIVE").unwrap();
        // The first to ask waits for the file, and all others wait for the first.
        let first = him.get("/status");
        let stop = async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            him_locked.press("stop", &task).await.status
        };
        let free = async {
            tokio::time::sleep(Duration::from_millis(1400)).await;
            c.execute_batch("COMMIT").unwrap();
        };
        let (_, stopped, ()) = tokio::join!(first, stop, free);
        assert_eq!(stopped, 200, "{round}");
        him.until(&task, "stopped").await;
    }
}

/// He stops a task and goes on with it at once. What her door still has to say of that Stop comes seconds later, and by then
/// another run is at it: that one works, can be stopped, and nothing says that it is stopping.
#[tokio::test]
async fn what_the_door_says_late_of_a_stop_is_not_about_his_next_message() {
    let (_data, door, _app, him) = begin().await;
    door.set(json!({"helpsMs": 5_000}));
    let task = him.add("#tillstop Run it").await;
    him.until(&task, "working").await;
    let goes_on = async {
        him.until(&task, "stopped").await;
        him.just("retry", &task).await;
        him.until(&task, "working").await;
        for _ in 0..70 {
            let now = him.task(&task).await;
            assert_eq!((&now["state"], &now["stopping"]), (&json!("working"), &json!(false)));
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    let (said, ()) = tokio::join!(him.press("stop", &task), goes_on);
    assert_eq!(said.status, 200);
    let since = std::time::Instant::now();
    assert_eq!(him.press("stop", &task).await.status, 200);
    assert!(since.elapsed() < Duration::from_secs(4));
    him.until(&task, "stopped").await;
    assert_eq!(sent(&door, "stop").len(), 2);
}

/// She reached her step limit, and her last line says "not now": that puts nothing off, and it isn't lost either, also when
/// the answer is read from her talk again.
#[tokio::test]
async fn a_not_now_that_puts_nothing_off_stays_a_part_of_her_answer() {
    let (data, door, app, mut him) = begin().await;
    door.set(json!({"says": [{"text": "TASK-NOT-NOW: LINEword later."}]}));
    let task = him.add("#fail-limit Check the roof").await;
    let now = him.until(&task, "ready").await;
    assert_eq!((&now["why"], &now["put_off"]), (&json!("limit"), &Value::Null));
    let result = json!("TASK-NOT-NOW: LINEword later.");
    assert_eq!(now["result"], result);
    let _app = app.again(data.path(), &door, &mut him);
    let mut again = Value::Null;
    for _ in 0..100 {
        him.get("/status").await;
        again = him.task(&task).await;
        if !again["result"].is_null() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!((&again["result"], &again["state"]), (&result, &json!("ready")));
}

/// What his Stop did to her helpers comes seconds later, and he doesn't wait for it. Only a clear 0 says that none works any more.
#[tokio::test]
async fn how_many_helpers_a_stop_ended_is_said_when_her_door_says_it() {
    let (_data, door, _app, him) = begin().await;
    for (line, says) in [
        (json!({"ended": 2, "left": 0}), json!({"ended": 2, "left": 0})),
        (json!({"ended": 0, "left": 0}), json!({"ended": 0, "left": 0})),
        (json!({"ended": 1, "left": 2}), json!({"ended": 1, "left": 2})),
        (json!({"ended": 1, "left": null}), json!({"ended": 1, "left": null})),
        (json!({"ended": 1, "left": "0"}), json!({"ended": 1, "left": null})),
        (json!({"ended": 1}), json!({"ended": 1, "left": null})),
        (json!({"line": false}), json!({"ended": null, "left": null})),
    ] {
        let left = line["left"].as_u64().unwrap_or(0);
        let mut counts = json!({"ms": 2500});
        counts.as_object_mut().unwrap().extend(line.as_object().unwrap().clone());
        door.set(json!({"ownHas": ["begun", "stop_helpers"], "counts": counts, "helpers": left}));
        let task = him.add("#tillstop Run it").await;
        him.until(&task, "working").await;
        let since = std::time::Instant::now();
        him.just("stop", &task).await;
        assert!(since.elapsed() < Duration::from_millis(2400), "{line}: he waits for it");
        assert_eq!(him.until(&task, "stopped").await["helpers"], Value::Null, "{line}: nobody knows yet");
        let mut now = Value::Null;
        for _ in 0..100 {
            now = him.task(&task).await;
            if !now["helpers"].is_null() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!((&now["helpers"], &now["state"]), (&says, &json!("stopped")), "{line}");
        assert_eq!(now["can"]["stop"], false, "{line}: there is nothing he could stop");
        if says["left"] == 0 {
            assert_eq!(now["why"], Value::Null, "{line}");
        }
        let stop = sent(&door, "stop").pop().unwrap();
        assert!(stop["helpers"] == true && stop["pass"].is_string(), "{line}");
        him.just("done", &task).await;
    }
}

/// One still works: that is said as long as her door says so. When it names none any more, nobody can say, and never "none".
#[tokio::test]
async fn a_helper_that_is_left_is_never_counted_down_to_none() {
    let (_data, door, _app, him) = begin().await;
    door.set(json!({"ownHas": ["stop_helpers"], "counts": {"ended": 0, "left": 2}, "helpers": 2}));
    let task = him.add("#tillstop Run it").await;
    him.until(&task, "working").await;
    him.just("stop", &task).await;
    him.until_so(&task, "stopped", json!("helpers")).await;
    assert_eq!(him.task(&task).await["helpers"], json!({"ended": 0, "left": 2}));
    door.set(json!({"helpers": 0}));
    him.until_so(&task, "stopped", Value::Null).await;
    assert_eq!(him.task(&task).await["helpers"], json!({"ended": 0, "left": null}));
}

/// A door that doesn't say it can count isn't asked, and nobody without an unlock asks either. One that refuses the question
/// after all has stopped nothing: the Stop goes out again without it, and counts.
#[tokio::test]
async fn a_stop_never_fails_because_of_the_count() {
    let (_data, door, _app, him) = begin().await;
    let locked = Him::new(him.at);
    for (set, by, stops) in [
        (json!({}), &him, 1),
        (json!({"ownHas": ["begun", "helps"]}), &him, 1),
        (json!({"ownHas": ["stop_helpers"]}), &locked, 1),
        (json!({"ownHas": ["stop_helpers"], "falsely": "forgets"}), &him, 2),
    ] {
        door.set(set.clone());
        let before = sent(&door, "stop").len();
        let task = him.add("#tillstop Run it").await;
        him.until(&task, "working").await;
        assert_eq!(by.press("stop", &task).await.status, 200, "{set}");
        assert_eq!(him.until(&task, "stopped").await["helpers"], Value::Null, "{set}");
        let mut all = sent(&door, "stop").split_off(before);
        assert_eq!(all.len(), stops, "{set}");
        let last = all.pop().unwrap();
        assert!(last.get("helpers").is_none() && last.get("pass").is_none(), "{set}");
        door.set(json!({"falsely": null}));
        him.just("done", &task).await;
    }
}

/// What kind of step she is at, for a picture, and nothing else of it: no title, no words, nothing on the disk, and of the Diary
/// not even the kind. It is gone with the step.
#[tokio::test]
async fn of_a_step_only_its_kind_is_said_and_only_while_she_is_at_it() {
    let (data, door, _app, him) = begin().await;
    for (kind, says) in [
        ("searching", json!("searching")),
        ("drawing", json!("drawing")),
        ("diary", Value::Null),
        ("juggling", Value::Null),
    ] {
        door.set(json!({"says": [{"steps": [[kind, "TITLEword", "DETAILword"]], "ms": 1200, "text": "Done."}]}));
        let task = him.add("Plan the shelf").await;
        assert_eq!(task["step"], Value::Null, "{kind}: she hasn't begun");
        // As the page does: it asks for the task only when the number has changed.
        let (mut seen, mut number, mut now) = (Value::Null, Value::Null, task.clone());
        for _ in 0..200 {
            let news = him.get("/status").await.json()["tasks"].clone();
            if news != number {
                (number, now) = (news, him.task(&task).await);
            }
            for not in ["TITLEword", "DETAILword"] {
                assert!(!now.to_string().contains(not), "{kind}: {not}");
            }
            if now["state"] == "ready" {
                break;
            }
            if !now["step"].is_null() {
                assert_eq!(now["state"], "working", "{kind}");
                seen = now["step"].clone();
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(seen, says, "{kind}");
        assert_eq!(him.until(&task, "ready").await["step"], Value::Null, "{kind}: it is over");
        him.just("done", &task).await;
    }
    let disk = on_disk(data.path());
    for not in ["TITLEword", "DETAILword", "searching", "drawing"] {
        assert!(!disk.contains(not), "{not}");
    }
}

/// He has gone on when the count comes: it is about the message before, and nothing of it stands beside the new one.
#[tokio::test]
async fn a_count_that_comes_late_is_not_about_his_next_message() {
    let (_data, door, _app, him) = begin().await;
    door.set(json!({"ownHas": ["stop_helpers"], "counts": {"ms": 3000, "ended": 1, "left": 1}}));
    let task = him.add("#tillstop Run it").await;
    him.until(&task, "working").await;
    him.just("stop", &task).await;
    him.until(&task, "stopped").await;
    him.just("retry", &task).await;
    him.until(&task, "working").await;
    for _ in 0..40 {
        let now = him.task(&task).await;
        let is = (&now["state"], &now["stopping"], &now["helpers"], &now["why"]);
        assert_eq!(is, (&json!("working"), &json!(false), &Value::Null, &Value::Null));
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    door.set(json!({"counts": {"ended": 0, "left": 0}}));
    him.just("stop", &task).await;
    him.until(&task, "stopped").await;
}

/// Stopped again, and only then comes the count of the Stop before: it takes nothing back of what is known by now.
#[tokio::test]
async fn an_old_count_hides_no_helper_after_the_next_stop() {
    let (_data, door, _app, him) = begin().await;
    door.set(json!({"ownHas": ["stop_helpers"], "counts": {"ms": 4000, "ended": 3, "left": 0}, "helpers": 1}));
    let task = him.add("#tillstop Run it").await;
    him.until(&task, "working").await;
    him.just("stop", &task).await;
    let first = std::time::Instant::now();
    him.until(&task, "stopped").await;
    him.just("retry", &task).await;
    him.until(&task, "working").await;
    door.set(json!({"counts": {"ended": 0, "left": 1}}));
    him.just("stop", &task).await;
    him.until_so(&task, "stopped", json!("helpers")).await;
    // The count comes on a line of its own, maybe a moment after her answer.
    while him.task(&task).await["helpers"].is_null() && first.elapsed() < Duration::from_millis(3800) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(first.elapsed() < Duration::from_millis(3800), "the old one has come already: nothing is proven");
    while first.elapsed() < Duration::from_millis(5000) {
        let now = him.task(&task).await;
        assert_eq!((&now["helpers"], &now["why"]), (&json!({"ended": 0, "left": 1}), &json!("helpers")));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Without that first word nothing was taken: he hears that it didn't get through, and nothing says that it stops.
#[tokio::test]
async fn a_stop_the_door_has_not_taken_leaves_the_task_as_it_was() {
    let (_data, door, _app, him) = begin().await;
    let task = him.add("#tillstop Run it").await;
    him.until(&task, "working").await;
    for odd in ["ends", "breaks"] {
        door.set(json!({"falsely": odd}));
        assert_eq!(him.press("stop", &task).await.status, 503, "{odd}");
        door.set(json!({"falsely": null}));
        let now = him.task(&task).await;
        assert_eq!((&now["state"], &now["stopping"]), (&json!("working"), &json!(false)), "{odd}");
    }
    him.just("stop", &task).await;
    him.until(&task, "stopped").await;
}

/// He presses Stop while her door hasn't said yet that she has it: nobody knows the run then. With her first word she is
/// stopped, once, and not before.
#[tokio::test]
async fn a_stop_before_her_first_word_goes_out_with_it() {
    let (data, door, _app, him) = begin().await;
    door.set(json!({"yesMs": 900}));
    let task = him.add("#tillstop Run it").await;
    assert_eq!(him.press("stop", &task).await.status, 200);
    let c = Connection::open(data.path().join(FILE)).unwrap();
    let run = "SELECT run FROM turns";
    let known: Option<String> = c.query_row(run, [], |r| r.get(0)).unwrap();
    assert_eq!((known, sent(&door, "stop").len()), (None, 0), "she hasn't said a word");
    let now = him.task(&task).await;
    assert_eq!((&now["state"], &now["stopping"]), (&json!("waiting"), &json!(true)));
    him.until(&task, "stopped").await;
    assert_eq!(sent(&door, "stop").len(), 1);
}

// ── A: at rest ──

#[tokio::test]
async fn a1_only_what_he_named_is_written_down() {
    let (data, door, _app, him) = begin().await;
    let end = "ENDword";
    let long = format!("{}{end}\n\n{ASKS}", "é".repeat(600));
    door.set(json!({"says": [{"steps": [["terminal", "Running", "STEPword"]], "text": long}]}));
    let task = him.add("Plan the shelf").await;
    let asks = him.until(&task, "needs_you").await;
    assert_eq!(asks["result"].as_str().unwrap().chars().count(), 500);
    assert_eq!(asks["cut"], true);
    let disk = on_disk(data.path());
    assert!(disk.contains("Plan the shelf"));
    let pass = him.cookie.split("noevia_novie_pass=").nth(1).unwrap();
    for not in [
        end,
        "STEPword",
        "Cold or warm weather?",
        "Warm",
        "two ways",
        "[Noevia task",
        pass,
        pass.split('.').nth(1).unwrap(),
    ] {
        assert!(!disk.contains(not), "{not}");
    }
    let mode = std::fs::metadata(data.path().join(FILE)).unwrap();
    assert_eq!(mode.permissions().mode() & 0o777, 0o600);
    // The columns are the list he made.
    let c = Connection::open(data.path().join(FILE)).unwrap();
    let mut names = Vec::new();
    for table in ["tasks", "turns", "writes"] {
        let mut q = c.prepare(&format!("PRAGMA table_info({table})")).unwrap();
        let all = q.query_map([], |r| r.get::<_, String>(1)).unwrap();
        names.push(all.map(Result::unwrap).collect::<Vec<_>>().join(" "));
    }
    assert_eq!(
        names,
        [
            "id user_id own request state why question choices result cut touched stopping since created_at updated_at",
            "task_id n message_id run words at allowed",
            "id task_id at"
        ]
    );
}

/// A3. A copy of the folder is a backup of it: another server on that copy has the same tasks, and goes on with them.
#[tokio::test]
async fn a3_a_copy_of_the_data_folder_brings_every_task_back() {
    let (data, door, app, mut him) = begin().await;
    door.set(json!({"says": [{"text": "A coat."}, {"text": ASKS}, {"text": "And a hat."}]}));
    let done = him.add("Pack the coat").await;
    him.until(&done, "ready").await;
    let done = him.just("done", &done).await;
    let open = him.add("Pack the rest").await;
    let asks = him.until(&open, "needs_you").await;
    let copy = tempfile::tempdir().unwrap();
    for file in std::fs::read_dir(data.path()).unwrap() {
        let file = file.unwrap();
        if file.file_type().unwrap().is_file() {
            std::fs::copy(file.path(), copy.path().join(file.file_name())).unwrap();
        }
    }
    let mode = std::fs::metadata(copy.path().join(FILE)).unwrap();
    assert_eq!(mode.permissions().mode() & 0o777, 0o600);
    // What came later is not in the copy.
    him.just("stop", &asks).await;
    let _app = app.again(copy.path(), &door, &mut him);
    let all = him.tasks().await;
    assert_eq!(all.len(), 2);
    // What was said is in no copy of the folder: that they are there is known, and the rest comes from her talk.
    let (mut then, mut done) = (asks, done);
    for t in [&mut then, &mut done] {
        for said in ["question", "result"] {
            t[said] = Value::Null;
        }
        t["choices"] = json!([]);
    }
    for only_whole in ["talk", "older"] {
        then.as_object_mut().unwrap().remove(only_whole);
    }
    assert!(all.contains(&done) && all.contains(&then), "{all:?}");
    him.answer(&then, json!({"text": "Warm"})).await;
    assert_eq!(him.until(&open, "ready").await["result"], "And a hat.");
}

/// A4. The account is deleted by another administrator: at once nothing of its tasks is left, in the file or beside it,
/// and somebody else's stay.
#[tokio::test]
async fn a4_a_deleted_account_takes_its_tasks_with_it() {
    let (data, _door, _app, him) = begin().await;
    let task = him.add(&format!("{MARKER} please")).await;
    him.until(&task, "ready").await;
    let c = Connection::open(data.path().join(FILE)).unwrap();
    c.execute(
        "INSERT INTO tasks(id,user_id,own,request,state,since,created_at,updated_at) VALUES('t2',?1,'k2','OTHERword','done',1,1,1)",
        [C],
    )
    .unwrap();
    drop(c);
    assert!(on_disk(data.path()).contains(MARKER));
    let boss = Him {
        at: him.at,
        cookie: OTHER_ADMIN.into(),
    };
    let path = format!("/api/admin/users/{A}");
    let db = Connection::open(data.path().join("cowork.db")).unwrap();
    let name: String = db
        .query_row("SELECT username FROM users WHERE id=?1", [A], |r| r.get(0))
        .unwrap();
    let typed = json!({"username": name}).to_string();
    let said = call(him.at, "DELETE", &path, &boss.headers(), &typed).await;
    assert_eq!(said.status, 200, "{}", said.text);
    let disk = on_disk(data.path());
    assert!(!disk.contains(MARKER) && disk.contains("OTHERword"));
    let c = Connection::open(data.path().join(FILE)).unwrap();
    for table in ["turns", "writes"] {
        let left: i64 = c
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0, "{table}");
    }
}

// ── B: the Diary ──

/// Her door says that the Diary was touched, says nothing, or says something unreadable: his first words, the state, the
/// runs and the times stay, and nothing else. He still sees her question, from memory, until a restart.
#[tokio::test]
async fn b_whatever_her_door_says_only_his_words_and_the_state_are_kept() {
    for (how, words) in [
        // Her door says that the Diary wasn't touched. It can't know what her memory brings along.
        (json!({}), ""),
        (json!({"diary": false}), ""),
        (json!({}), "#diary-unseen"),
        (json!({}), "#diary"),
        (json!({"diary": "missing"}), ""),
        (json!({"diary": "yes"}), ""),
        (json!({"diary": 0}), ""),
    ] {
        let (data, door, app, mut him) = begin().await;
        door.set(how.clone());
        door.set(
            json!({"says": [{"text": ASKS}, {"text": "SECRETword, as you wrote on Monday."}]}),
        );
        let name = format!("{how} {words}");
        let task = him.add(&format!("{words} Make a list")).await;
        let asks = him.until(&task, "needs_you").await;
        assert_eq!(
            (&asks["question"], &asks["choices"][1], &asks["kept"]),
            (
                &json!("Cold or warm weather?"),
                &json!("Warm"),
                &json!(false)
            ),
            "{name}"
        );
        him.answer(&asks, json!({"choice": 1})).await;
        let ready = him.until(&task, "ready").await;
        assert!(ready["result"].as_str().unwrap().contains("SECRETword"));
        let more = json!({"task": task["task"], "text": "ANSWERword"});
        him.does("reply", more).await;
        him.until(&task, "ready").await;
        let disk = on_disk(data.path());
        assert!(disk.contains("Make a list"));
        for not in [
            "Cold or",
            "Warm",
            "two ways",
            "SECRETword",
            "ANSWERword",
            "All good",
        ] {
            assert!(!disk.contains(not), "{name}: {not}");
        }
        // After a restart it says what is true: how it stands, and that her words are in the talk of the task.
        let _app = app.again(data.path(), &door, &mut him);
        let now = him.task(&task).await;
        assert_eq!(
            (&now["state"], &now["result"], &now["kept"]),
            (&json!("ready"), &Value::Null, &json!(false)),
            "{name}"
        );
        assert!(now["talk"].to_string().contains("SECRETword"), "{name}");
    }
}

/// The real program with its real log, a whole task long: of all that was said only his request is on the disk, beside
/// the state, the runs, the times and the time of his Allow, and nothing at all is in the log.
#[tokio::test]
async fn b_only_his_request_is_on_the_disk_and_nothing_in_the_log() {
    let data = tempfile::tempdir().unwrap();
    accounts(data.path());
    let door = Door::open();
    let logs = tempfile::tempdir().unwrap();
    let log = |name: &str| std::fs::File::create(logs.path().join(name)).unwrap();
    let port = test_ports::free_port();
    let mut env = with_tasks(data.path(), &door);
    env.insert("UI_PORT", port.to_string());
    env.insert("UI_HOST", "127.0.0.1".into());
    let app = Command::new(env!("CARGO_BIN_EXE_noevia-server"))
        .env_clear()
        .envs(&env)
        .stdin(Stdio::null())
        .stdout(log("out"))
        .stderr(log("err"))
        .spawn()
        .unwrap();
    let app = Program(app);
    let at = SocketAddr::from(([127, 0, 0, 1], port));
    for _ in 0..200 {
        if TcpStream::connect(at).await.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let mut him = Him::new(at);
    him.unlock(&door).await;
    let pass = him.cookie.rsplit('.').next().unwrap().to_owned();
    let asks = "BEFOREword\n\nTASK-QUESTION: QUESTIONword?\n- CHOICEword\n- OTHERword";
    door.set(json!({"diary": false, "says": [
        {"steps": [["terminal", "Running", "STEPword"]], "text": asks}, {"text": "RESULTword"}]}));
    let task = him.add("REQUESTword").await;
    let asked = him.until(&task, "needs_you").await;
    assert_eq!(asked["choices"][0], "CHOICEword");
    him.answer(&asked, json!({"choice": 0})).await;
    assert_eq!(him.until(&task, "ready").await["result"], "RESULTword");
    let more = json!({"task": task["task"], "text": "ANSWERword #command"});
    him.does("reply", more).await;
    him.until(&task, "needs_you").await;
    let said = allow(&him, &door, &him.card().await, Some(&task["task"])).await;
    assert_eq!(said.status, 200, "{}", said.text);
    assert!(him.until(&task, "ready").await["allowed"].is_i64());
    tokio::time::sleep(Duration::from_millis(500)).await;
    drop(app);

    let read = |name: &str| std::fs::read_to_string(logs.path().join(name)).unwrap();
    let logged = read("err") + &read("out");
    assert!(logged.contains("[novie-tab] task"), "{logged}");
    for word in [
        "BEFOREword",
        "QUESTIONword",
        "CHOICEword",
        "OTHERword",
        "STEPword",
        "RESULTword",
        "ANSWERword",
        "made-up-folder",
        "The folder is gone",
        pass.as_str(),
    ] {
        assert!(!logged.contains(word), "{word} is in the log");
        let found = files_with(data.path().to_path_buf(), word);
        assert_eq!(found, Vec::<PathBuf>::new(), "{word}");
    }
    assert!(!logged.contains("REQUESTword"));
    let found = files_with(data.path().to_path_buf(), "REQUESTword");
    assert_eq!(found, vec![data.path().join(FILE)]);
    // Column by column: whatever has something in it is one of these.
    let c = Connection::open(data.path().join(FILE)).unwrap();
    for (table, may) in [
        ("tasks", "id user_id own request state why cut touched stopping since created_at updated_at"),
        ("turns", "task_id n message_id run at allowed"),
        ("writes", "id task_id at"),
    ] {
        let mut q = c.prepare(&format!("PRAGMA table_info({table})")).unwrap();
        let names = q.query_map([], |r| r.get::<_, String>(1)).unwrap();
        for name in names.map(Result::unwrap) {
            let count = format!("SELECT count({name}) FROM {table}");
            let filled: i64 = c.query_row(&count, [], |r| r.get(0)).unwrap();
            assert!(filled == 0 || may.split(' ').any(|m| m == name), "{table}.{name}");
        }
    }
}

/// What an app from before this rule had written down goes with the first start of this one.
#[tokio::test]
async fn b_what_was_written_down_before_goes() {
    let (data, door, app, mut him) = begin().await;
    let task = him.add("Make a list").await;
    him.until(&task, "ready").await;
    let c = Connection::open(data.path().join(FILE)).unwrap();
    c.execute_batch("UPDATE tasks SET touched=0,question='QUESTIONword',choices='[\"CHOICEword\"]',result='First list.'; UPDATE turns SET words='ANSWERword'")
        .unwrap();
    drop(c);
    assert!(on_disk(data.path()).contains("ANSWERword"));
    let _app = app.again(data.path(), &door, &mut him);
    assert_eq!(him.task(&task).await["kept"], false);
    let disk = on_disk(data.path());
    for not in ["QUESTIONword", "CHOICEword", "First list.", "ANSWERword"] {
        assert!(!disk.contains(not), "{not}");
    }
    assert!(disk.contains("Make a list"));
}

/// The app starts anew: her question with its choices and her answer aren't in the file, so they are read from her talk
/// with the first look at her. His press on a choice counts as before.
#[tokio::test]
async fn b_after_a_restart_her_question_and_her_answer_are_there_again() {
    let (data, door, app, mut him) = begin().await;
    door.set(json!({"says": [{"text": "A coat."}, {"text": ASKS}, {"text": "And a hat."}]}));
    let first = him.add("Pack the coat").await;
    him.until(&first, "ready").await;
    let task = him.add("Pack the rest").await;
    let asks = him.until(&task, "needs_you").await;
    assert!(!on_disk(data.path()).contains("Cold or warm"));
    let app = app.again(data.path(), &door, &mut him);
    // Before the first look: that she asks is known, and what, not yet.
    let bare = him.task(&task).await;
    assert_eq!((&bare["state"], &bare["question"]), (&json!("needs_you"), &Value::Null));
    assert!(bare["talk"].to_string().contains("Cold or warm"));
    let mut now = (Value::Null, Value::Null);
    for _ in 0..100 {
        him.get("/status").await;
        now = (him.task(&task).await, him.task(&first).await);
        if !now.0["question"].is_null() && !now.1["result"].is_null() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    for same in ["question", "choices", "result", "round"] {
        assert_eq!(now.0[same], asks[same], "{same}");
    }
    assert_eq!(now.1["result"], "A coat.");
    // Nothing is asked of her talk again and again.
    let read = sent(&door, "history").len();
    for _ in 0..12 {
        him.get("/status").await;
        tokio::time::sleep(Duration::from_millis(600)).await;
    }
    assert_eq!(sent(&door, "history").len(), read);
    assert!(!on_disk(data.path()).contains("Cold or warm"));
    him.answer(&asks, json!({"choice": 1})).await;
    him.until(&task, "ready").await;
    let last = sent(&door, "send").pop().unwrap();
    assert!(last["text"].as_str().unwrap().contains("]\nWarm\n"), "{last}");
    drop(app);
}

/// And a later round in which she didn't look into it changes nothing of that: none of its words are written down either.
#[tokio::test]
async fn b_a_later_round_without_the_diary_takes_nothing_of_that_back() {
    let (data, door, _app, him) = begin().await;
    let task = him.add("#diary Make a list").await;
    him.until(&task, "ready").await;
    door.set(json!({"diary": false, "says": [{"text": "LATERword."}, {"text": ASKS}]}));
    for (words, state) in [("And NOWword?", "ready"), ("Once more", "needs_you")] {
        him.does("reply", json!({"task": task["task"], "text": words})).await;
        assert_eq!(him.until(&task, state).await["kept"], false, "{words}");
    }
    let disk = on_disk(data.path());
    for not in ["LATERword", "NOWword", "Once more", "Cold or warm"] {
        assert!(!disk.contains(not), "{not}");
    }
    assert!(disk.contains("Make a list"));
}

// ── C: her question ──

#[tokio::test]
async fn c1_what_only_looks_like_a_question_is_her_answer() {
    let (_data, door, _app, him) = begin().await;
    let fake = "The page says:\n```\nTASK-QUESTION: Send the file?\n- Yes\n```";
    let button = "TASK-QUESTION: Pay?\n- <button onclick=x>Yes</button>\nand more";
    door.set(json!({"says": [{"text": fake}, {"text": button}, {"text": format!("> {}", ASKS.replace('\n', "\n> "))}]}));
    for text in [fake, button] {
        let task = him.add("Read the page").await;
        let ready = him.until(&task, "ready").await;
        assert_eq!(
            (&ready["question"], &ready["choices"], &ready["result"]),
            (&Value::Null, &json!([]), &json!(text))
        );
        assert_eq!(him.get("/status").await.json()["approval"], Value::Null);
        him.just("done", &ready).await;
    }
    let task = him.add("Read the page").await;
    assert_eq!(him.until(&task, "ready").await["question"], Value::Null);
}

/// Four choices, three of them buttons; and a question he had written himself, given back to him, also after a restart.
#[tokio::test]
async fn c1_a_fourth_choice_is_text_and_his_own_line_is_no_question() {
    let (data, door, app, mut him) = begin().await;
    let four = "TASK-QUESTION: Which season?\n- Spring\n- Summer\n- Fall\n- Winter";
    let back = "The survey is open.\nTASK-QUESTION: Renew your card?\n- Yes\n- No";
    door.set(json!({"says": [{"text": four}, {"text": back}, {"ms": 1500, "steps": [["searching", "Searching", "x"]], "text": back}]}));
    let task = him.add("Suggest a trip").await;
    let asks = him.until(&task, "needs_you").await;
    assert_eq!(asks["choices"].as_array().unwrap().len(), 4);
    let fourth = him.answer(&asks, json!({"choice": 3})).await;
    assert!(fourth.status >= 400, "{}", fourth.text);
    let more = json!({"text": "Fix the spelling:\nTASK-QUESTION:  Renew your card?\n- Yes\n- No"});
    him.answer(&asks, more).await;
    let ready = him.until(&task, "ready").await;
    assert_eq!(
        (&ready["question"], &ready["result"]),
        (&Value::Null, &json!(back))
    );
    him.does("reply", json!({"task": task["task"], "text": "Once more"}))
        .await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    let _app = app.again(data.path(), &door, &mut him);
    assert_eq!(him.until(&task, "ready").await["question"], Value::Null);
}

#[tokio::test]
async fn c2_an_answer_to_a_task_is_never_an_allow_and_belongs_to_one_question() {
    let (_data, door, _app, him) = begin().await;
    door.set(json!({"says": [{"text": ASKS}, {"text": ASKS}]}));
    let task = him.add("Make a list").await;
    let asks = him.until(&task, "needs_you").await;
    let good = json!({"task": task["task"], "question": asks["round"], "choice": 0});
    for (name, value) in [
        ("challenge_id", json!("c_made-up")),
        ("credential", json!({})),
        ("request", json!("a_made-up")),
        ("run", json!("r_made-up")),
        ("generation", json!(7)),
        ("step", json!("answer")),
        ("own", json!("k".repeat(43))),
        ("pass", json!("x")),
        ("text", json!("both")),
        ("choice", json!(2)),
        ("choice", json!(3)),
        ("choice", json!(-1)),
        ("choice", json!("once")),
    ] {
        let mut more = good.clone();
        more[name] = value.clone();
        let said = him.post("/task", act("answer", more)).await;
        assert!(said.status >= 400, "{name} {value}: {}", said.text);
    }
    let mut old = good.clone();
    old["question"] = json!(asks["round"].as_i64().unwrap() + 1);
    let said = him.post("/task", act("answer", old)).await;
    assert_eq!(code(&said), (409, "moved_on".into()));
    assert_eq!(
        sent(&door, "send").len(),
        1,
        "nothing of that went anywhere"
    );
    // The right one, and then once more for the question that is over.
    him.does("answer", good.clone()).await;
    him.until(&task, "needs_you").await;
    let said = him.post("/task", act("answer", good)).await;
    assert_eq!(code(&said), (409, "moved_on".into()));
    let heard = door.heard();
    assert!(!heard.iter().any(|h| h["do"] == "approval"));
    assert_eq!(sent(&door, "send")[1]["own"], sent(&door, "send")[0]["own"]);
}

// ── F: a command she wants to run inside a task ──

impl Him {
    /// The card, once her page has it.
    async fn card(&self) -> Value {
        for _ in 0..200 {
            let card = self.get("/status").await.json()["approval"].clone();
            if !card.is_null() {
                return card;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("she asks nothing: {:?}", self.tasks().await);
    }
}

/// An "Allow once" with a touch of its own, for this card and in the talk that is named.
async fn allow(him: &Him, door: &Door, card: &Value, task: Option<&Value>) -> Said {
    let mut ask = question(card, "once");
    ask["step"] = json!("begin");
    if let Some(task) = task {
        ask["task"] = task.clone();
    }
    let begun = him.post("/approval", ask.clone()).await;
    if begun.status != 200 {
        return begun;
    }
    let begun = begun.json();
    ask["step"] = json!("answer");
    ask["challenge_id"] = begun["challenge_id"].clone();
    ask["credential"] = door.touch(&begun);
    him.post("/approval", ask).await
}

#[tokio::test]
async fn f_a_command_in_a_task_is_asked_and_answered_in_that_talk_alone() {
    let (data, door, _app, him) = begin().await;
    let task = him.add("#command Clear the folder").await;
    let asks = him.until(&task, "needs_you").await;
    assert_eq!(
        (&asks["why"], &asks["question"], &asks["choices"]),
        (&json!("approval"), &Value::Null, &json!([]))
    );
    let card = him.card().await;
    assert_eq!(card["task"], task["task"]);
    // It is no question of the task: an answer of his can't be given to it, and none is an "Allow".
    for how in [json!({"choice": 0}), json!({"text": "yes, allow it"})] {
        let said = him.answer(&asks, how).await;
        assert_eq!(code(&said), (409, "moved_on".into()));
    }
    // Without the task it would be one of his open talk, and with another task one of that: her door isn't even asked.
    let before = sent(&door, "approval").len();
    for wrong in [None, Some(json!(uuid())), Some(json!("")), Some(json!(7))] {
        let said = allow(&him, &door, &card, wrong.as_ref()).await;
        assert!(said.status >= 400, "{wrong:?}: {}", said.text);
        let mut deny = question(&card, "deny");
        if let Some(wrong) = &wrong {
            deny["task"] = wrong.clone();
        }
        assert!(him.post("/approval", deny).await.status >= 400, "{wrong:?}");
    }
    assert_eq!(sent(&door, "approval").len(), before);
    assert_eq!(him.task(&task).await["state"], "needs_you");
    // The command is in memory only.
    assert!(!on_disk(data.path()).contains("made-up-folder"));
    let said = allow(&him, &door, &card, Some(&task["task"])).await;
    assert_eq!((said.status, said.json()), (200, json!({"choice": "once"})));
    let told = sent(&door, "approval");
    let own = &sent(&door, "send")[0]["own"];
    assert!(told.len() == 2 && told.iter().all(|t| &t["own"] == own));
    let ready = him.until(&task, "ready").await;
    assert_eq!(
        ready["result"],
        "I want to clear out a folder. Done. The folder is gone."
    );
    assert_eq!(him.get("/status").await.json()["approval"], Value::Null);
    // The same answer once more, for the next command of the same task: another run, another number.
    him.does(
        "reply",
        json!({"task": task["task"], "text": "#command And the other one"}),
    )
    .await;
    him.until(&task, "needs_you").await;
    let mut old = question(&card, "deny");
    old["task"] = task["task"].clone();
    assert!(him.post("/approval", old).await.status >= 400);
    let mut deny = question(&him.card().await, "deny");
    deny["task"] = task["task"].clone();
    assert_eq!(him.post("/approval", deny).await.status, 200);
    him.until(&task, "ready").await;
}

/// The other way round: what she asks in his open talk can't be answered through a task.
#[tokio::test]
async fn f_a_command_in_his_open_talk_cant_be_answered_through_a_task() {
    let (_data, door, _app, him) = begin().await;
    let task = him.add("Plan the shelf").await;
    him.until(&task, "ready").await;
    let (card, _rest) = him.say_until("#command", "approval").await;
    assert_eq!(him.card().await.get("task"), None);
    assert!(him.tasks().await.iter().all(|t| t["state"] == "ready"));
    let before = sent(&door, "approval").len();
    let said = allow(&him, &door, &card, Some(&task["task"])).await;
    assert_eq!(code(&said), (409, "not_found".into()));
    let mut deny = question(&card, "deny");
    deny["task"] = task["task"].clone();
    assert_eq!(
        code(&him.post("/approval", deny).await),
        (409, "not_found".into())
    );
    assert_eq!(sent(&door, "approval").len(), before);
    // And a door that is asked in the wrong talk refuses by itself.
    let said = allow(&him, &door, &card, None).await;
    assert_eq!((said.status, said.json()), (200, json!({"choice": "once"})));
}

/// After a restart the card comes from her door, for the same task, and his answer still counts.
#[tokio::test]
async fn f_after_a_restart_the_question_is_still_that_tasks() {
    let (data, door, app, mut him) = begin().await;
    let task = him.add("#command Clear the folder").await;
    him.until(&task, "needs_you").await;
    let _app = app.again(data.path(), &door, &mut him);
    let card = him.card().await;
    assert_eq!(card["task"], task["task"]);
    let said = allow(&him, &door, &card, Some(&task["task"])).await;
    assert_eq!(said.status, 200, "{}", said.text);
    assert_eq!(him.until(&task, "ready").await["why"], Value::Null);
}

// ── Against her real door ──

/// Her door's own `play.py` with a made-up Novie who does what his words say: asks, runs a command, takes her time, looks into the Diary.
const PLAYS: &str = r#"
import signal, sys, time
sys.path.insert(0, sys.argv[1] + "/integrations/agents-door/tests")
sys.argv = ["play.py", sys.argv[2]]
import play
class Mine(play.Hermes):
    @property
    def play(self): return self.does
    @play.setter
    def play(self, _): pass
    # Every chat has lines of its own, as with the real one. Without an id of its own the made-up one would show those of his open talk.
    def serve(self, http, method, url, body):
        if method == "POST" and url.path == "/api/sessions" and not body.get("id"):
            self.made = getattr(self, "made", 0) + 1
            body = {**body, "id": "chat-own-%d" % self.made}
        return super().serve(http, method, url, body)
    def row(self, chat, role, content, **more):
        more.pop("display_kind", None)
        if chat in self.talks:
            self.numbers += 1
            self.talks[chat].append({"id": self.numbers, "role": role, "content": content, "timestamp": time.time(), **more})
    def does(self, say, run):
        words = str(self.calls("/chat/stream")[int(run["id"].split("_")[1]) - 1]["body"]["message"]).split("[Noevia: ")[0]
        text = "Made-up result: a coat and a hat."
        if "ask me" in words:
            text = "I can do that two ways.\n\nTASK-QUESTION: Cold or warm weather?\n- Cold\n- Warm"
        if "diary" in words:
            say("tool.started", tool_name="noevia_diary_read_day", args={})
        if "command" in words:
            say("approval.request", request_id="q" + run["id"], execution_generation=7, command="ls made-up", choices=["once", "deny"])
            run["answered"].wait(60)
        if "slow" in words:
            for _ in range(300):
                if run["stop"].is_set(): break
                say("assistant.delta", delta=". ")
                time.sleep(0.02)
        gone = run["stop"].is_set()
        self.finish(say, text, **({"interrupted": True, "completed": False} if gone else {}))
play.Hermes = Mine
# Her heartbeat, as far as a Stop needs it: it says who lives, takes what the door asks, and ends them only after a while.
import json, os, pathlib, threading
def beats():
    import helping
    her = pathlib.Path(sys.argv[1]) / "her/plugin-data/novie-heartbeat"
    if not hasattr(helping, "ASK"): return
    while not her.is_dir(): time.sleep(0.05)
    (her / helping.FILE).write_text(json.dumps({"pid": os.getpid(), "born": helping._born(os.getpid()), "ends": True, "helpers": []}))
    while True:
        time.sleep(0.05)
        try: asked = json.loads((her / helping.ASK).read_text())
        except (OSError, ValueError): continue
        (her / helping.ASK).unlink()
        time.sleep(3)
        with open(her / "ended-by-stop", "a") as out: out.write(json.dumps(asked["chats"]) + "\n")
        (her / "answer.new").write_text(json.dumps({"id": asked["id"], "ended": 1, "left": 0}))
        os.replace(her / "answer.new", her / helping.ANSWER)
threading.Thread(target=beats, daemon=True).start()
signal.pthread_sigmask(signal.SIG_BLOCK, {signal.SIGINT, signal.SIGTERM})
play.main()
"#;

/// Our server against her real door code: `NOEVIA_HER_DOOR` is a checkout of it. Not part of an ordinary run: `-- --ignored`.
#[tokio::test]
#[ignore = "needs a checkout of her door: NOEVIA_HER_DOOR"]
async fn her_real_door_and_this_server_understand_each_other() {
    let root = std::env::var("NOEVIA_HER_DOOR").expect("NOEVIA_HER_DOOR");
    let place = tempfile::tempdir().unwrap();
    let mut play = Command::new("python3")
        .args(["-c", PLAYS, &root])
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
    std::thread::spawn(move || said.for_each(drop));

    let data = tempfile::tempdir().unwrap();
    accounts(data.path());
    let door = Door::open();
    let ssh = format!(
        "#!/bin/sh\nPYTHONPATH='{}' PATH=/usr/bin:/bin:/usr/local/bin exec {command}\n",
        std::env::var("PYTHONPATH").unwrap_or_default()
    );
    write(&door.dir.path().join("bin/ssh"), &ssh, 0o700);
    let app = Running::start(data.path(), &door);
    let token = ADMIN.split(';').next().and_then(|c| c.split_once('='));
    let seal = hex(&format!("novie-tab\0{}", hex(token.unwrap().1)));
    let mut him = Him {
        at: app.at,
        cookie: format!("{ADMIN}; noevia_novie_pass={}.{pass}", &seal[..16]),
    };
    let state = him.get("/status").await.json();
    assert!(
        state["unlocked"] == true && state["tasks"].is_i64(),
        "{state}"
    );

    // His checks 1 and 3 to 5: added, she asks, he answers, it is ready.
    let task = him.add("Make a packing list, ask me first").await;
    let asks = him.until(&task, "needs_you").await;
    assert_eq!(
        (&asks["question"], &asks["choices"], &asks["kept"]),
        (
            &json!("Cold or warm weather?"),
            &json!(["Cold", "Warm"]),
            &json!(false)
        )
    );
    him.answer(&asks, json!({"choice": 0})).await;
    let ready = him.until(&task, "ready").await;
    assert_eq!(ready["result"], "Made-up result: a coat and a hat.");
    let talk = ready["talk"].as_array().unwrap();
    let his: Vec<&Value> = talk.iter().filter(|l| l["who"] == "him").collect();
    assert_eq!(his.len(), 2, "{talk:?}");
    assert!(his[1]["text"] == "Cold" && his[1]["along"].is_array());
    assert!(him.get("/history").await.json()["messages"]
        .to_string()
        .find("packing")
        .is_none());

    // A command in a task: known in every look at her, answered in that talk alone.
    let asking = him.add("Run the command").await;
    him.until(&asking, "needs_you").await;
    let card = him.card().await;
    assert_eq!(card["task"], asking["task"]);
    let mut deny = question(&card, "deny");
    for wrong in [None, Some(&task["task"])] {
        if let Some(wrong) = wrong {
            deny["task"] = wrong.clone();
        }
        let said = him.post("/approval", deny.clone()).await;
        assert_eq!(code(&said), (409, "not_found".into()));
    }
    deny["task"] = asking["task"].clone();
    assert_eq!(him.post("/approval", deny).await.status, 200);
    him.until(&asking, "ready").await;

    // Check 7: our server goes in the middle. It asks her door, and sends nothing.
    let slow = him.add("Be slow about the shelf").await;
    him.until(&slow, "working").await;
    let app = app.again(data.path(), &door, &mut him);
    assert_eq!(him.task(&slow).await["state"], "checking");
    let after_all = him.until(&slow, "ready").await;
    assert_eq!(after_all["result"], "Made-up result: a coat and a hat.");
    let lines = after_all["talk"].as_array().unwrap();
    assert_eq!(lines.iter().filter(|l| l["who"] == "him").count(), 1);

    // Stop, also without an unlock.
    let slow = him.add("Be slow about the roof").await;
    him.until(&slow, "working").await;
    let since = std::time::Instant::now();
    let said = Him::new(him.at).press("stop", &slow).await;
    assert_eq!((said.status, said.json()), (200, json!({"stopping": true})));
    // A door that ends her helpers, too, does it after that, when nobody here listens any more: an older one has no such thing.
    let ends = std::fs::read_to_string(Path::new(&root).join("integrations/agents-door/door/helping.py"));
    if ends.is_ok_and(|text| text.contains("def end(")) {
        let ended = place.path().join("p/her/plugin-data/novie-heartbeat/ended-by-stop");
        assert!(since.elapsed() < Duration::from_millis(2_500) && !ended.exists(), "answered before they have ended");
        for _ in 0..200 {
            if ended.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let chats = std::fs::read_to_string(&ended).unwrap();
        assert!(chats.lines().count() == 1 && chats.contains("chat-own-"), "{chats}");
        println!("her real door: the helpers of that talk were ended after our server had gone");
    }
    him.until(&slow, "stopped").await;
    // A door that can count them says what became of them, and with his unlock it is asked.
    let door_can = std::fs::read_to_string(Path::new(&root).join("integrations/agents-door/door/service.py"));
    if door_can.is_ok_and(|text| text.contains("stop_helpers")) {
        let slow = him.add("Be slow about the fence").await;
        him.until(&slow, "working").await;
        let since = std::time::Instant::now();
        him.just("stop", &slow).await;
        assert!(since.elapsed() < Duration::from_millis(2_500), "he waits for the count");
        let mut now = him.until(&slow, "stopped").await;
        for _ in 0..200 {
            if !now["helpers"].is_null() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
            now = him.task(&slow).await;
        }
        assert_eq!(now["helpers"], json!({"ended": 1, "left": 0}));
        println!("her real door: how many helpers the Stop ended came after it");
    }

    // The Diary: whatever her door says, no task counts as untouched.
    let touched = him.add("Look into the diary").await;
    assert_eq!(him.until(&touched, "ready").await["kept"], false);
    let clean = him.add("Plan the shelf").await;
    assert_eq!(him.until(&clean, "ready").await["kept"], false);
    // Check 8: an ordinary message makes no task.
    let before = him.tasks().await.len();
    him.say("morning").await;
    assert_eq!(him.tasks().await.len(), before);
    println!(
        "her real door: asked, answered, a command, a restart, a stop, the Diary: all as agreed"
    );
    let _ = play.kill();
    let _ = play.wait();
    drop(app);
}

#[tokio::test]
async fn a_task_put_off_by_her_keeps_words_only_in_memory_and_does_not_block() {
    let (data, door, app, mut him) = begin().await;
    let reason = "PUTOFFsecret9182 wait until Friday";
    door.set(json!({"says": [{"text": format!("Checked it.\n\nTASK-NOT-NOW: {reason}")}, {"text": "Second task done."}]}));
    let first = him.add("Check the roof").await;
    let put_off = him.until(&first, "put_off").await;
    assert_eq!(put_off["put_off"], reason);
    assert_eq!(put_off["result"], "Checked it.");
    assert_eq!(put_off["can"]["reply"], true);
    assert_eq!(put_off["can"]["done"], true);
    assert_eq!(put_off["can"]["retry"], true);
    assert_eq!(put_off["can"]["stop"], false);
    assert_eq!(him.get("/tasks").await.json()["needs_you"], 0);
    assert_eq!(him.get("/status").await.json()["tasks_need_him"], 0, "nor in the menu");
    // Her words never touch the disk.
    assert!(!on_disk(data.path()).contains(reason));
    // Does not block another task.
    let second = him.add("Second task").await;
    him.until(&second, "ready").await;
    // After a restart her words are read again from her talk into memory.
    let app = app.again(data.path(), &door, &mut him);
    let after = him.until(&first, "put_off").await;
    let mut restored = after;
    for _ in 0..80 {
        if restored["put_off"] == reason {
            break;
        }
        him.get("/status").await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        restored = him.task(&first).await;
    }
    assert_eq!(restored["put_off"], reason);
    assert!(!on_disk(data.path()).contains(reason));
    // Reply once, she puts it off, and Ask again (retry) repeats the second words, not the first.
    let follow_up = "Then only the roof";
    door.set(json!({"says": [{"text": format!("Still busy.\n\nTASK-NOT-NOW: {reason}")}, {"text": "Roof checked."}]}));
    him.does("reply", json!({"task": first["task"], "text": follow_up})).await;
    let second_put_off = him.until(&first, "put_off").await;
    assert_eq!(second_put_off["can"]["retry"], true);
    let sent_before = sent(&door, "send").len();
    him.just("retry", &second_put_off).await;
    let ready = him.until(&first, "ready").await;
    assert_eq!(ready["result"], "Roof checked.");
    let retried = sent(&door, "send")[sent_before]["text"].as_str().unwrap().to_owned();
    assert!(retried.contains(follow_up) && !retried.contains("Check the roof"), "{retried}");
    // After a restart on a later round, his later words are gone so can.retry is false.
    door.set(json!({"says": [{"text": format!("Busy again.\n\nTASK-NOT-NOW: {reason}")}]}));
    him.does("reply", json!({"task": first["task"], "text": follow_up})).await;
    him.until(&first, "put_off").await;
    let app = app.again(data.path(), &door, &mut him);
    assert_eq!(him.until(&first, "put_off").await["can"]["retry"], false);
    // Both blocks in one answer is a plain answer.
    let both = "TASK-QUESTION: Wait?\n- Yes\nTASK-NOT-NOW: Later";
    door.set(json!({"says": [{"text": both}]}));
    him.does("reply", json!({"task": first["task"], "text": "Check the roof"})).await;
    let plain = him.until(&first, "ready").await;
    assert_eq!(plain["question"], Value::Null);
    assert_eq!(plain["put_off"], Value::Null);
    // Done is done, also with one she has put off: her words don't stand beside it any more.
    door.set(json!({"says": [{"text": format!("Not today.\n\nTASK-NOT-NOW: {reason}")}]}));
    him.does("reply", json!({"task": first["task"], "text": "And now?"})).await;
    assert_eq!(him.until(&first, "put_off").await["put_off"], reason);
    let done = him.just("done", &first).await;
    assert_eq!((&done["state"], &done["put_off"], &done["why"]), (&json!("done"), &Value::Null, &Value::Null));
    drop(app);
}

/// A file she gave him in a task leads to that task. The key of its talk at her door stays on the server.
#[tokio::test]
async fn a_file_from_a_task_is_named_by_the_task_and_never_by_its_key() {
    let (_data, door, _app, him) = begin().await;
    let task = him.add("#files for the balcony").await;
    him.until(&task, "ready").await;
    let own = sent(&door, "send").last().unwrap()["own"].clone();
    let all = him.get("/made-all").await;
    let list = all.json()["list"].as_array().unwrap().clone();
    assert_eq!(list.len(), 5, "{}", all.text);
    for one in &list {
        assert_eq!(one["task"], task["task"]);
    }
    assert!(!all.text.contains(own.as_str().unwrap()));
}
