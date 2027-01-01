//! The parts that need no running app: the settings, what `ssh` is told, and what is accepted from the door and from a
//! page. The rest is in tests/suite_2/novie_tab.rs, against the made-up door.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::door::{ssh_arguments, Code, Event, Lines, Options, Purpose, MAX_NOTE_NAMES};
use super::*;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;

const EXAMPLES: &str = include_str!("../../../../contracts/novie-door/examples.v1.json");
const RIGHT_KEY: &str = "-----BEGIN OPENSSH PRIVATE KEY-----\nmade up\n";
const RIGHT_HOST: &str =
    "novie-door ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMadeUpMadeUpMadeUpMadeUpMadeUpMadeUp00\n";

fn file(dir: &Path, name: &str, text: &str, mode: u32) -> String {
    let p = dir.join(name);
    std::fs::write(&p, text).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
    p.display().to_string()
}

fn good(dir: &Path) -> HashMap<&'static str, String> {
    HashMap::from([
        (ENABLE_ENV, "1".into()),
        (ACCOUNT_ENV, "account-1".into()),
        (DOOR_ENV, "novie@127.0.0.1:22".into()),
        (KEY_FILE_ENV, file(dir, "key", RIGHT_KEY, 0o400)),
        (HOST_KEY_FILE_ENV, file(dir, "host", RIGHT_HOST, 0o444)),
    ])
}

fn read(env: &HashMap<&str, String>) -> Result<Option<Settings>, String> {
    Settings::read(|k| env.get(k).cloned())
}

#[test]
fn off_by_default_and_complete_or_not_at_all() {
    let dir = tempfile::tempdir().unwrap();
    let env = good(dir.path());
    let s = read(&env).unwrap().unwrap();
    assert!(s.is_for("account-1") && !s.is_for("account-2") && !s.is_for(""));
    assert_eq!(format!("{s:?}"), "novie_tab::Settings(..)");
    assert_eq!(s.silence, Duration::from_secs(45));
    assert!(read(&HashMap::new()).unwrap().is_none());
    for off in ["", "0", " "] {
        let mut env = env.clone();
        env.insert(ENABLE_ENV, off.into());
        assert!(read(&env).unwrap().is_none());
    }
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(dir.path().join("key"), &link).unwrap();
    let missing = dir.path().join("missing").display().to_string();
    let bad = [
        (ENABLE_ENV, "true".to_owned()),
        (ACCOUNT_ENV, String::new()),
        (DOOR_ENV, String::new()),
        (DOOR_ENV, "127.0.0.1:22".into()),
        (DOOR_ENV, "novie@localhost:22".into()),
        (DOOR_ENV, "novie@1.1.1.1:22".into()),
        (DOOR_ENV, "novie@127.0.0.1:0".into()),
        (DOOR_ENV, "novie@127.0.0.1".into()),
        (DOOR_ENV, "-oProxyCommand=x@127.0.0.1:22".into()),
        (DOOR_ENV, "a b@127.0.0.1:22".into()),
        (DOOR_ENV, "@127.0.0.1:22".into()),
        (KEY_FILE_ENV, String::new()),
        (KEY_FILE_ENV, "relative".into()),
        (KEY_FILE_ENV, missing.clone()),
        (KEY_FILE_ENV, dir.path().display().to_string()),
        (KEY_FILE_ENV, link.display().to_string()),
        (KEY_FILE_ENV, file(dir.path(), "group", RIGHT_KEY, 0o440)),
        (KEY_FILE_ENV, file(dir.path(), "all", RIGHT_KEY, 0o404)),
        (
            KEY_FILE_ENV,
            file(dir.path(), "other", "-----BEGIN SECRET", 0o400),
        ),
        (
            KEY_FILE_ENV,
            file(dir.path(), "public", "ssh-ed25519 SECRET", 0o400),
        ),
        (KEY_FILE_ENV, file(dir.path(), "a b", RIGHT_KEY, 0o400)),
        (KEY_FILE_ENV, file(dir.path(), "a%h", RIGHT_KEY, 0o400)),
        (HOST_KEY_FILE_ENV, String::new()),
        (HOST_KEY_FILE_ENV, missing),
        (
            HOST_KEY_FILE_ENV,
            file(dir.path(), "loose", RIGHT_HOST, 0o464),
        ),
        (
            HOST_KEY_FILE_ENV,
            file(
                dir.path(),
                "two",
                &format!("{RIGHT_HOST}{RIGHT_HOST}"),
                0o444,
            ),
        ),
        (
            HOST_KEY_FILE_ENV,
            file(
                dir.path(),
                "any",
                &RIGHT_HOST.replace("novie-door", "*"),
                0o444,
            ),
        ),
        (
            HOST_KEY_FILE_ENV,
            file(dir.path(), "ca", "@cert-authority * ssh-ed25519 A", 0o444),
        ),
        (SILENCE_ENV, "45001".into()),
        (SILENCE_ENV, "99".into()),
    ];
    for (name, value) in bad {
        let mut env = env.clone();
        env.insert(name, value.clone());
        let why = read(&env).unwrap_err();
        assert!(
            why.starts_with(&format!("{name}:")),
            "{name}={value}: {why}"
        );
        assert!(!why.contains("SECRET"), "{why}");
    }
}

/// The whole of what `ssh` is told. A change here is a change of what the app's key is used for.
#[test]
fn ssh_gets_no_command_no_forwarding_and_one_host_key() {
    let dir = tempfile::tempdir().unwrap();
    let env = good(dir.path());
    let s = read(&env).unwrap().unwrap();
    let args = ssh_arguments(&s);
    let want = format!(
        "-F none -T -a -x -o BatchMode=yes -o IdentitiesOnly=yes -o IdentityAgent=none \
         -o PreferredAuthentications=publickey -o StrictHostKeyChecking=yes -o HostKeyAlias=novie-door \
         -o UserKnownHostsFile={} -o GlobalKnownHostsFile=/dev/null -o HostKeyAlgorithms=ssh-ed25519 \
         -o UpdateHostKeys=no -o ClearAllForwardings=yes -o PermitLocalCommand=no -o ControlMaster=no \
         -o ControlPath=none -o ConnectTimeout=5 -o ServerAliveInterval=15 -o ServerAliveCountMax=2 \
         -o LogLevel=QUIET -i {} -l novie -p 22 -- 127.0.0.1",
        env[HOST_KEY_FILE_ENV], env[KEY_FILE_ENV]
    );
    assert_eq!(args.join(" "), want);
    // Nothing of a message is ever an argument, where other processes could read it.
    assert_eq!(args.last().map(String::as_str), Some("127.0.0.1"));
}

fn speaking(dir: &Path) -> HashMap<&'static str, String> {
    let mut env = good(dir);
    env.extend([
        (hear::ENABLE_ENV, "1".into()),
        (hear::AT_ENV, "novie-hear@127.0.0.1:22".into()),
        (hear::KEY_FILE_ENV, file(dir, "ear", RIGHT_KEY, 0o400)),
        (
            hear::HOST_KEY_FILE_ENV,
            file(
                dir,
                "ear-host",
                &RIGHT_HOST.replace("novie-door", "novie-hear"),
                0o444,
            ),
        ),
    ]);
    env
}

#[test]
fn speaking_is_off_by_default_and_has_a_key_and_an_account_of_its_own() {
    let plain = tempfile::tempdir().unwrap();
    assert!(!read(&good(plain.path())).unwrap().unwrap().hears());
    let dir = tempfile::tempdir().unwrap();
    let env = speaking(dir.path());
    assert!(read(&env).unwrap().unwrap().hears());
    for off in ["", "0", " "] {
        let mut env = env.clone();
        env.insert(hear::ENABLE_ENV, off.into());
        assert!(!read(&env).unwrap().unwrap().hears());
    }
    for (name, wrong) in [
        (hear::ENABLE_ENV, "yes".to_owned()),
        (hear::AT_ENV, String::new()),
        (hear::AT_ENV, "novie-hear@listener.example:22".into()),
        (hear::AT_ENV, "novie-hear@8.8.8.8:22".into()),
        // Her door's account, her door's key, her door's name for the host.
        (hear::AT_ENV, env[DOOR_ENV].clone()),
        (hear::KEY_FILE_ENV, env[KEY_FILE_ENV].clone()),
        (hear::KEY_FILE_ENV, String::new()),
        (hear::HOST_KEY_FILE_ENV, env[HOST_KEY_FILE_ENV].clone()),
        (hear::WAIT_ENV, "60001".into()),
        (hear::ARRIVES_ENV, "130001".into()),
    ] {
        let mut env = env.clone();
        env.insert(name, wrong.clone());
        let why = read(&env).unwrap_err();
        assert!(why.starts_with(name), "{name}={wrong}: {why}");
        assert!(!why.contains("BEGIN"), "{why}");
    }
    // Without her tab there is no box to speak into.
    let mut env = env;
    env.insert(ENABLE_ENV, "0".into());
    assert!(read(&env).unwrap().is_none());
}

#[test]
fn the_line_to_the_listening_service_is_as_narrow_as_hers() {
    let dir = tempfile::tempdir().unwrap();
    let env = speaking(dir.path());
    let s = read(&env).unwrap().unwrap();
    let hers = ssh_arguments(&s).join(" ");
    let ear = s.hear.as_ref().unwrap().arguments().join(" ");
    let same = ear
        .replace(&env[hear::HOST_KEY_FILE_ENV], &env[HOST_KEY_FILE_ENV])
        .replace(&env[hear::KEY_FILE_ENV], &env[KEY_FILE_ENV])
        .replace("HostKeyAlias=novie-hear", "HostKeyAlias=novie-door")
        .replace("-l novie-hear ", "-l novie ");
    assert_eq!(same, hers);
}

fn lines(id: &str, text: &str) -> Lines<&'static [u8]> {
    Lines::new(
        Box::leak(text.to_owned().into_boxed_str()).as_bytes(),
        id.to_owned(),
    )
}

async fn all(id: &str, text: &str) -> (Vec<Event>, Option<&'static str>) {
    let (mut lines, mut got) = (lines(id, text), Vec::new());
    loop {
        match lines.next(Duration::from_millis(200)).await {
            Ok(event) => {
                let last = event.is_last();
                got.push(event);
                if last {
                    return (got, None);
                }
            }
            Err(why) => return (got, Some(why.word())),
        }
    }
}

/// Every example line of the agreed format is understood, and what a page is told of it loses nothing it needs.
#[tokio::test]
async fn the_examples_of_the_format_are_understood() {
    let file: Value = serde_json::from_str(EXAMPLES).unwrap();
    assert_eq!(file["version"], json!(1));
    for exchange in file["exchanges"].as_array().unwrap() {
        let name = &exchange["name"];
        let id = exchange["request"]["id"].as_str().unwrap();
        let mut fields = exchange["request"].clone();
        let what: &'static str = match fields["do"].as_str().unwrap() {
            "unlock" => "unlock",
            "send" => "send",
            "stop" => "stop",
            "approval" => "approval",
            "history" => "history",
            "seen" => "seen",
            "notes" => "notes",
            "note" => "note",
            "drop" => "drop",
            "file" => "file",
            "picture" => "picture",
            "chats" => "chats",
            "new_chat" => "new_chat",
            "open_chat" => "open_chat",
            "choices" => "choices",
            "choose" => "choose",
            "made" => "made",
            "add_key" => "add_key",
            "log" => "log",
            "password" => "password",
            "sessions" => "sessions",
            "things" => "things",
            "thing" => "thing",
            "thing-set" => "thing-set",
            "thing-back" => "thing-back",
            other => {
                assert_eq!(other, "status");
                "status"
            }
        };
        for own in ["v", "id", "do"] {
            fields.as_object_mut().unwrap().remove(own);
        }
        assert_eq!(
            Ask::with_id(id.into(), what, fields).body(),
            exchange["request"],
            "{name}"
        );
        let answer = exchange["answer"].as_array().unwrap();
        let text: String = answer.iter().map(|l| format!("{l}\n")).collect();
        let (events, broken) = all(id, &text).await;
        assert_eq!((events.len(), broken), (answer.len(), None), "{name}");
        if what == "send" {
            for (event, line) in events.iter().zip(answer) {
                let mut line = line.clone();
                for own in ["v", "id", "n"] {
                    line.as_object_mut().unwrap().remove(own);
                }
                assert_eq!(event.for_page().unwrap(), line);
            }
        }
    }
    let more = file["also_in_a_send"].as_array().unwrap();
    let id = more[0]["id"].as_str().unwrap();
    for line in more {
        let alone = json!({"n": 0});
        let mut whole = line.clone();
        whole["n"] = alone["n"].clone();
        let (events, _) = all(id, &format!("{whole}\n")).await;
        let mut want = line.clone();
        for own in ["v", "id", "n"] {
            want.as_object_mut().unwrap().remove(own);
        }
        assert_eq!(events[0].for_page().unwrap(), want);
    }
    // Every reason there is; an answer without one is an older door's, and nothing of it is lost.
    let page = |line: &Value| {
        let text = format!("{line}\n");
        async move { all(id, &text).await.0[0].for_page().unwrap() }
    };
    let mut reasons = Vec::new();
    for line in file["why_a_reply_failed"].as_array().unwrap() {
        let told = page(line).await;
        assert_eq!(told["code"], line["code"]);
        reasons.push(told["code"].as_str().unwrap().to_owned());
    }
    assert_eq!(
        reasons,
        ["kept", "away", "model", "limit", "too_long", "door", "failed"]
    );
    for (line, code) in file["from_an_older_door"]
        .as_array()
        .unwrap()
        .iter()
        .zip([Value::Null, json!("failed")])
    {
        let mut want = line.clone();
        for own in ["v", "id", "n"] {
            want.as_object_mut().unwrap().remove(own);
        }
        want["code"] = code;
        want["steps"] = Value::Null;
        want["seconds"] = Value::Null;
        want["shown"] = json!([]);
        assert_eq!(page(line).await, want);
    }
    let mut words = Vec::new();
    for line in file["errors"].as_array().unwrap() {
        let (events, _) = all(id, &format!("{line}\n")).await;
        let Event::Error {
            code, retry_after, ..
        } = &events[0]
        else {
            unreachable!("{line}")
        };
        assert_eq!(json!(code.word()), line["code"]);
        assert_eq!(json!(retry_after), line["retry_after"]);
        assert_eq!(events[0].for_page().unwrap()["left"], line["left"]);
        assert_eq!(events[0].for_page().unwrap()["run"], line["run"]);
        assert_eq!(events[0].for_page().unwrap()["why"], line["why"]);
        words.push(code.word());
    }
    assert_eq!(words.len(), 29);
}

/// The worked values of the format, and nothing but the five known fields.
#[test]
fn his_passkey_never_signs_the_doors_own_bytes() {
    let file: Value = serde_json::from_str(EXAMPLES).unwrap();
    let options = |challenge: &str| -> Options {
        serde_json::from_value(json!({"challenge": challenge, "rpId": "app.example", "userVerification": "required",
            "allowCredentials": [{"type": "public-key", "id": "k", "transports": ["usb"]}], "timeout": 120_000,
            "extensions": {"appid": "https://elsewhere.invalid"}, "hints": ["MARKER"]}))
        .unwrap()
    };
    let rows = file["what_his_passkey_signs"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    for (row, (name, pressed)) in rows.iter().zip([
        ("unlock", Purpose::Unlock),
        ("once", Purpose::Once),
        ("add-key", Purpose::AddKey),
    ]) {
        assert_eq!(row["for"], name);
        let door = row["door"].as_str().unwrap();
        assert_eq!(
            options(door).for_browser(pressed, "app.example").unwrap(),
            json!({"challenge": row["browser"], "rpId": "app.example", "userVerification": "required",
                "allowCredentials": [{"type": "public-key", "id": "k"}], "timeout": 120_000})
        );
    }
    let b64 = |n: usize| URL_SAFE_NO_PAD.encode(vec![7u8; n]);
    assert!(options(&b64(32))
        .for_browser(Purpose::Once, "app.example")
        .is_some());
    for own in ["elsewhere.example", "example", "APP.example", ""] {
        assert!(options(&b64(32)).for_browser(Purpose::Once, own).is_none());
    }
    let padded = format!("{}=", b64(32));
    for wrong in ["", "made up!", &b64(31), &b64(33), &b64(64), &padded] {
        let refused = options(wrong)
            .for_browser(Purpose::Unlock, "app.example")
            .is_none();
        assert!(refused, "{wrong}");
    }
}

/// What the door is not supposed to send reaches nobody, and a line that is not this answer's ends it.
#[tokio::test]
async fn only_whole_lines_of_this_answer_in_order() {
    let l = |n: u64, rest: &str| format!("{{\"v\":1,\"id\":\"me\",\"n\":{n},{rest}}}\n");
    let end = |n| l(n, "\"event\":\"end\"");
    let text = l(0, "\"event\":\"text\",\"add\":\"Hm.\"");

    let (events, broken) = all(
        "me",
        &[
            l(
                0,
                "\"event\":\"text\",\"add\":\"Hm.\",\"messages\":[\"MARKER\"]",
            ),
            l(1, "\"event\":\"session_meta\",\"text\":\"MARKER\""),
            l(
                2,
                "\"event\":\"tool\",\"name\":\"t\",\"state\":\"started\",\"args\":\"MARKER\"",
            ),
            end(3),
        ]
        .concat(),
    )
    .await;
    let told: Vec<Value> = events.iter().filter_map(Event::for_page).collect();
    assert_eq!(broken, None);
    assert_eq!(
        told,
        [
            json!({"event": "text", "add": "Hm."}),
            json!({"event": "tool", "name": "t", "state": "started"}),
            json!({"event": "end"})
        ]
    );

    // Anything that is not part of an answer in progress has no form for the page, the pass least of all.
    for quiet in [
        "\"event\":\"unlocked\",\"pass\":\"p_made-up-pass-made-up\",\"until\":\"2026-12-24T14:00:00Z\"",
        "\"event\":\"state\",\"unlocked\":true",
        "\"event\":\"message\",\"message\":\"m\",\"at\":\"2026-12-24T14:00:00Z\",\"who\":\"him\",\"text\":\"MARKER\",\"cut\":false,\"pictures\":0",
    ] {
        let (events, _) = all("me", &l(0, quiet)).await;
        assert!(events[0].for_page().is_none(), "{quiet}");
    }

    for (name, answer, why) in [
        ("breaks off", text.clone(), "lost"),
        ("breaks off in a line", format!("{text}{{\"v\":1"), "lost"),
        ("nothing at all", String::new(), "lost"),
        (
            "a newer format",
            text.replace("\"v\":1", "\"v\":2"),
            "update",
        ),
        ("somebody else's", text.replace("me", "you"), "door_failed"),
        (
            "a line is missing",
            format!("{text}{}", end(2)),
            "door_failed",
        ),
        ("not JSON", "Hello\n".into(), "door_failed"),
        (
            "a wrong type",
            l(0, "\"event\":\"text\",\"add\":7"),
            "door_failed",
        ),
        (
            "an id that is no id",
            l(0, "\"event\":\"accepted\",\"run\":\"../x\""),
            "door_failed",
        ),
        (
            "a third choice",
            l(
                0,
                "\"event\":\"answered\",\"request\":\"a\",\"choice\":\"always\"",
            ),
            "door_failed",
        ),
    ] {
        assert_eq!(all("me", &answer).await.1, Some(why), "{name}");
    }
    // A code from a later version is a door that failed, not a line that broke.
    let (events, _) = all("me", &l(0, "\"event\":\"error\",\"code\":\"moonstruck\"")).await;
    assert!(matches!(
        events[0],
        Event::Error {
            code: Code::DoorFailed,
            ..
        }
    ));

    let endless = [b"{".as_slice(), &vec![b' '; 5 * 1024 * 1024]].concat();
    let mut far_too_long = Lines::new(&*Box::leak(endless.into_boxed_slice()), "me".into());
    let why = far_too_long.next(Duration::from_secs(5)).await;
    assert!(matches!(why, Err(Refusal::Odd)));
}

/// What she does is a passing line of foreign words: a closed list of fields, one short line each, nothing invisible.
/// It is never worth her answer, so one that is wrong is left out and the answer goes on.
#[tokio::test]
async fn a_step_is_a_short_plain_line_or_nothing() {
    let good = json!({"v": 1, "id": "me", "n": 0, "event": "step", "step": "s_1", "kind": "terminal", "title": "Running a command",
        "detail": "ls photos", "since": 1_798_120_800_000u64, "state": "started"});
    let with = |field: &str, value: Value| {
        let mut v = good.clone();
        v[field] = value;
        v
    };
    let told = |line: Value| async move {
        let end = json!({"v": 1, "id": "me", "n": 1, "event": "end"});
        let (events, broken) = all("me", &format!("{line}\n{end}\n")).await;
        assert_eq!(broken, None, "{line}");
        let mut told: Vec<Value> = events.iter().filter_map(Event::for_page).collect();
        assert_eq!(told.pop().unwrap()["event"], "end", "{line}");
        told.pop()
    };
    let mut extra = good.clone();
    for (name, value) in [
        ("output", json!("MARKER")),
        ("args", json!({"command": "MARKER"})),
        ("preview", json!("MARKER")),
    ] {
        extra[name] = value;
    }
    assert_eq!(
        told(extra).await.unwrap(),
        json!({"event": "step", "step": "s_1", "kind": "terminal", "title": "Running a command", "detail": "ls photos",
            "since": 1_798_120_800_000u64, "state": "started"})
    );
    // A kind of a later version still says what it is.
    let later = told(with("kind", json!("juggling"))).await.unwrap();
    assert_eq!(
        (&later["kind"], &later["title"]),
        (&json!("tool"), &json!("Running a command"))
    );
    for (field, most) in [("title", 40), ("detail", 60)] {
        let exact = "ü".repeat(most);
        let kept = told(with(field, json!(exact))).await.unwrap();
        assert_eq!(kept[field], json!(exact));
        let long = told(with(field, json!("ü".repeat(5000)))).await.unwrap();
        assert_eq!(long[field], json!(format!("{}…", "ü".repeat(most - 1))));
        let foul = "a\u{202e}b\nc\u{0}d\u{2028}e\u{200b}f\u{e0041}\u{feff}g\u{2066}";
        let plain = told(with(field, json!(foul))).await.unwrap();
        assert_eq!(plain[field], json!("ab c d efg"), "{field}");
    }
    assert_eq!(
        told(with("detail", Value::Null)).await.unwrap()["detail"],
        Value::Null
    );
    for (field, value) in [
        ("step", json!("../x")),
        ("step", json!(null)),
        ("kind", json!(7)),
        ("title", json!(["a"])),
        ("title", json!(null)),
        ("detail", json!({"MARKER": 1})),
        ("since", json!(-1)),
        ("since", json!("now")),
        ("state", json!("paused")),
    ] {
        let line = with(field, value);
        assert!(told(line.clone()).await.is_none(), "{line}");
    }
}

/// The extras of a reply are extras: whatever stands in them, her answer arrives.
#[tokio::test]
async fn no_reason_and_no_number_costs_her_answer() {
    let reply = |result: &str, more: Value| {
        let mut v = json!({"v": 1, "id": "me", "n": 0, "event": "reply", "run": "r_1", "result": result, "text": "Hm.", "cut": false, "pictures": 0});
        for (k, value) in more.as_object().unwrap() {
            v[k] = value.clone();
        }
        async move { all("me", &format!("{v}\n")).await.0[0].for_page().unwrap() }
    };
    for unknown in [json!("moonstruck"), json!(7), json!(null), json!({"a": 1})] {
        let told = reply("failed", json!({"code": unknown})).await;
        assert_eq!(
            (&told["code"], &told["text"]),
            (&json!("failed"), &json!("Hm."))
        );
    }
    let told = reply(
        "completed",
        json!({"code": "kept", "steps": -1, "seconds": "long"}),
    )
    .await;
    assert_eq!(
        (
            &told["code"],
            &told["steps"],
            &told["seconds"],
            &told["text"]
        ),
        (&Value::Null, &Value::Null, &Value::Null, &json!("Hm."))
    );
    let told = reply("stopped", json!({"steps": 3, "seconds": 61})).await;
    assert_eq!((&told["steps"], &told["seconds"]), (&json!(3), &json!(61)));
}

#[tokio::test]
async fn silence_is_a_broken_line() {
    let (_open, quiet) = tokio::io::duplex(64);
    let mut lines = Lines::new(tokio::io::BufReader::new(quiet), "me".into());
    let since = Instant::now();
    let why = lines.next(Duration::from_millis(100)).await;
    assert!(matches!(why, Err(Refusal::Lost)));
    assert!(since.elapsed() >= Duration::from_millis(100));
}

/// A page can say this and no more: each field of the wider API is an error, not something left out quietly.
#[test]
fn a_page_can_say_nothing_else() {
    fn refused<T: serde::de::DeserializeOwned>(v: &Value) -> bool {
        serde_json::from_value::<T>(v.clone()).is_err()
    }
    let message = json!({"message_id": "x", "text": "hello"});
    assert!(!refused::<Send>(&message));
    let touch = json!({"id": "a", "rawId": "a", "type": "public-key", "response":
        {"clientDataJSON": "a", "authenticatorData": "a", "signature": "a", "userHandle": null}, "clientExtensionResults": {}});
    let answer = json!({"step": "answer", "challenge_id": "c_1", "credential": touch});
    assert!(!refused::<Unlock>(&answer) && !refused::<Unlock>(&json!({"step": "begin"})));
    let deny =
        json!({"step": "answer", "run": "r", "request": "a", "generation": 7, "choice": "deny"});
    assert!(!refused::<Approval>(&deny));
    for (name, value) in [
        ("model", json!("other")),
        ("provider", json!("other")),
        ("model_options", json!({})),
        ("system_message", json!("be someone else")),
        ("session_id", json!("another chat")),
        ("resolve_all", json!(true)),
        ("pass", json!("p_made-up-pass-made-up")),
        ("v", json!(1)),
        ("do", json!("status")),
    ] {
        let with = |v: &Value| {
            let mut v = v.clone();
            v[name] = value.clone();
            v
        };
        assert!(refused::<Send>(&with(&message)), "send {name}");
        assert!(refused::<Stop>(&with(&json!({"run": "r"}))), "stop {name}");
        assert!(refused::<Approval>(&with(&deny)), "approval {name}");
        for step in [
            json!({"step": "begin"}),
            json!({"step": "lock"}),
            answer.clone(),
        ] {
            assert!(refused::<Unlock>(&with(&step)), "unlock {name}");
        }
        let mut inside = answer.clone();
        inside["credential"][name] = value.clone();
        assert!(refused::<Unlock>(&inside), "credential {name}");
        let mut inside = answer.clone();
        inside["credential"]["response"][name] = value.clone();
        assert!(refused::<Unlock>(&inside), "response {name}");
    }
    for choice in ["always", "session", "ONCE", ""] {
        let mut v = deny.clone();
        v["choice"] = json!(choice);
        assert!(refused::<Approval>(&v), "{choice}");
    }
    for run in ["", "a/b", "r 1", &"r".repeat(65)] {
        assert!(refused::<Stop>(&json!({"run": run})), "{run}");
    }
}

/// The same for "Add this device". A page that names a public key itself is refused, and so is anything but six digits.
#[test]
fn a_page_can_not_name_a_key_or_guess_in_another_shape() {
    let reads = |v: &Value| serde_json::from_value::<key::Step>(v.clone()).is_ok();
    let made = json!({"id": "a", "rawId": "a", "type": "public-key",
        "response": {"clientDataJSON": "a", "attestationObject": "a"}});
    let ask = json!({"step": "ask", "token": "t", "credential": made, "name": "PC"});
    let touch = json!({"id": "a", "rawId": "a", "type": "public-key",
        "response": {"clientDataJSON": "a", "authenticatorData": "a", "signature": "a"}});
    let begin = json!({"step": "begin", "ask": "k_1", "number": "482913"});
    let answer =
        json!({"step": "answer", "ask": "k_1", "challenge_id": "c_1", "credential": touch});
    let all = [
        json!({"step": "can"}),
        json!({"step": "make"}),
        ask.clone(),
        json!({"step": "wait", "ask": "k_1"}),
        json!({"step": "drop", "ask": "k_1"}),
        begin.clone(),
        answer.clone(),
        json!({"step": "refuse", "ask": "k_1"}),
        json!({"step": "noted", "ask": "k_1"}),
    ];
    for good in &all {
        assert!(reads(good), "{good}");
        for name in [
            "key",
            "public",
            "public_key",
            "pass",
            "do",
            "id",
            "talk",
            "user",
        ] {
            let mut more = good.clone();
            more[name] = json!("x");
            assert!(!reads(&more), "{name} in {good}");
        }
    }
    for name in [
        "publicKey",
        "publicKeyAlgorithm",
        "authenticatorData",
        "transports",
    ] {
        let mut more = ask.clone();
        more["credential"]["response"][name] = json!("x");
        assert!(!reads(&more), "{name}");
    }
    let mut long = ask;
    long["credential"]["response"]["attestationObject"] = json!("a".repeat(8193));
    assert!(!reads(&long));
    for number in [
        json!("48291"),
        json!("4829133"),
        json!("482 913"),
        json!("48291a"),
        json!("٤٨٢٩١٣"),
        json!(482_913),
        Value::Null,
    ] {
        let mut wrong = begin.clone();
        wrong["number"] = number.clone();
        assert!(!reads(&wrong), "{number}");
    }
    let mut without = begin;
    without.as_object_mut().unwrap().remove("number");
    assert!(!reads(&without));
}

/// Her keys as a page gets them: never a number, a key or its id, and a name is one plain line.
#[test]
fn her_keys_are_told_without_the_number() {
    let told = |keys: Value| {
        let line = json!({"event": "state", "unlocked": true, "keys": keys});
        let Event::State { keys, .. } = serde_json::from_value(line).unwrap() else {
            unreachable!()
        };
        json!(keys)
    };
    let hand = json!({"ask": null, "name": null, "at": null, "noted": true});
    let good = json!({"most": 8, "asking": {"ask": "k_1", "name": "Windows PC", "since": "2026-12-31T15:00:00Z", "until": "2026-12-31T15:05:00Z"},
        "list": [{"ask": "k_2", "name": null, "at": "2026-12-30T15:01:12Z", "noted": false}, hand]});
    assert_eq!(told(good.clone()), good);
    let mut more = good.clone();
    more["number"] = json!("482913");
    more["asking"]["number"] = json!("482913");
    more["asking"]["key"] = json!({"id": "x", "public": "y"});
    more["list"][0]["id"] = json!("MARKER");
    assert_eq!(told(more), good);
    let mut turned = good.clone();
    turned["asking"]["name"] = json!(format!("PC\u{202e}\n{}", "x".repeat(60)));
    let name = told(turned)["asking"]["name"].as_str().unwrap().to_owned();
    assert!(
        name.starts_with("PC x") && name.chars().count() == 40,
        "{name}"
    );
    // A request that can't be read is none; the list of what opens her still counts.
    let mut odd = good.clone();
    odd["asking"] = json!({"ask": "not an id!"});
    assert_eq!(told(odd)["list"], good["list"]);
    for none in [Value::Null, json!("x"), json!({"most": 8})] {
        assert_eq!(told(none), Value::Null);
    }
}

/// What she is up to: closed lists and her own words as one plain line. What her door shouldn't have said goes no further.
/// "There is none" and "nobody can say" are two answers, and what can't be read is the second one.
#[test]
fn what_she_began_is_there_or_none_or_nobody_can_say() {
    let began = |more: Value| {
        let mut line = json!({"event": "state", "unlocked": true});
        for (k, v) in more.as_object().unwrap() {
            line[k] = v.clone();
        }
        let Event::State { began, chat, .. } = serde_json::from_value(line).unwrap() else {
            unreachable!()
        };
        (began.map(|b| json!(b)), json!(chat))
    };
    let good = json!({"message": "m_1", "at": "2026-12-28T10:12:07Z", "mark": "1798452727123", "seen": false});
    assert_eq!(began(json!({})), (None, Value::Null));
    assert_eq!(
        began(json!({"began": null})),
        (Some(Value::Null), Value::Null)
    );
    let mut more = good.clone();
    more["text"] = json!("MARKER");
    assert_eq!(
        began(json!({"began": more, "chat": "t_1"})),
        (Some(good.clone()), json!("t_1"))
    );
    for (field, bad) in [
        ("mark", json!("179845272712")),
        ("mark", json!("17984527271234")),
        ("mark", json!("179845272712x")),
        ("mark", json!(1798452727123u64)),
        ("message", json!("a b")),
        ("at", json!("yesterday")),
        ("seen", json!("no")),
    ] {
        let mut odd = good.clone();
        odd[field] = bad;
        assert_eq!(
            began(json!({"began": odd, "chat": "a/b"})),
            (None, Value::Null),
            "{field}"
        );
    }
}

#[test]
fn what_she_is_doing_says_only_what_belongs_to_it() {
    let doing = |v: Value| {
        let Event::State { doing, .. } =
            serde_json::from_value(json!({"event": "state", "unlocked": true, "doing": v}))
                .unwrap()
        else {
            unreachable!()
        };
        json!(doing.map(|d| d.told()))
    };
    let all = |kind: &str| json!({"kind": kind, "words": "Sorting\nyour photos", "done": 214, "of": 380, "since": 7, "step": "looking", "where": "t3", "thread": "Photos", "what": "MARKER"});
    let line = |kind: &str, over: Value| {
        let mut v = json!({"kind": kind, "words": null, "done": null, "of": null, "since": null, "step": null, "where": null, "thread": null});
        for (k, x) in over.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    };
    assert_eq!(
        doing(all("elsewhere")),
        line(
            "elsewhere",
            json!({"words": "Sorting your photos", "done": 214, "of": 380, "since": 7, "step": "looking", "where": "t3", "thread": "Photos"})
        )
    );
    assert_eq!(
        doing(all("own")),
        line(
            "own",
            json!({"words": "Sorting your photos", "done": 214, "of": 380, "since": 7, "step": "looking"})
        ),
        "no place and no thread for something of her own"
    );
    assert_eq!(
        doing(all("here")),
        line("here", json!({"since": 7, "step": "looking"})),
        "of an answer to him only since when, and the step"
    );
    for step in [
        json!("diary"),
        json!("moonwalking"),
        json!("<b>x</b>"),
        json!(7),
        json!(null),
    ] {
        assert_eq!(
            doing(json!({"kind": "here", "since": 7, "step": step})),
            line("here", json!({"since": 7})),
            "{step}"
        );
    }
    assert_eq!(doing(all("night")), line("night", json!({})));
    // Her Diary is no step, and neither is a word from a newer door. The rest still counts; so it does when a field can't be read.
    for step in ["diary", "moonwalking"] {
        let said = json!({"kind": "elsewhere", "since": 7, "step": step, "where": "the moon", "done": "many", "words": "  "});
        assert_eq!(
            doing(said),
            line("elsewhere", json!({"since": 7})),
            "{step}"
        );
    }
    // The same for something of her own: a step she allows, never her Diary.
    assert_eq!(
        doing(json!({"kind": "own", "step": "drawing"})),
        line("own", json!({"step": "drawing"}))
    );
    assert_eq!(
        doing(json!({"kind": "own", "step": "diary", "words": "Drawing"})),
        line("own", json!({"words": "Drawing"}))
    );
    for none in [json!(null), json!({"kind": "own_time"}), json!("own")] {
        assert_eq!(doing(none.clone()), Value::Null, "{none}");
    }
}

/// Shared notebook entries: closed kind list (unknown -> null), lengths enforced, extra fields dropped, UTF-8 safe cut.
#[test]
fn notes_closed_list_unknown_kind_and_lengths() {
    use super::door::{clean_ids, truncate_utf8, NoteSummary, MAX_NOTE_LINKS, MAX_NOTE_TEXT_BYTES};
    let links: Vec<String> = (0..120).map(|i| format!("n{i}")).collect();
    let mut dup_links = links.clone();
    dup_links.insert(0, "n0".into());
    dup_links.insert(1, "bad id!".into());
    let summary: NoteSummary = serde_json::from_value(json!({
        "id": "5f0c2a9b71de",
        "title": format!("A\u{202e}\n{}", "ü".repeat(150)),
        "kind": "diary",
        "line": format!("   \u{200b}{}", "x".repeat(200)),
        "changed": "2026-12-20T17:03:00Z",
        "links": dup_links,
        "replaced_by": "0b7d4e1f22aa",
        "secret": "MARKER"
    }))
    .unwrap();
    let cleaned = json!(summary.clean());
    assert_eq!(cleaned["kind"], Value::Null);
    assert_eq!(cleaned["title"].as_str().unwrap().chars().count(), 120);
    assert!(!cleaned["title"].as_str().unwrap().contains('\u{202e}'));
    assert!(!cleaned["title"].as_str().unwrap().contains('\n'));
    assert_eq!(cleaned["line"].as_str().unwrap().chars().count(), 160);
    assert_eq!(cleaned["links"].as_array().unwrap().len(), MAX_NOTE_LINKS);
    assert_eq!(cleaned["links"][0], json!("n0"));
    assert!(cleaned.get("secret").is_none());

    // Whitespace-only line becomes null; non-string kind becomes null; valid kind stays.
    let blank: NoteSummary = serde_json::from_value(json!({
        "id": "0b7d4e1f22aa",
        "title": "Balcony",
        "kind": 42,
        "line": "  \u{200b}\n ",
        "changed": "2026-08-01T08:00:00Z",
        "links": [],
        "replaced_by": null
    }))
    .unwrap();
    let blank = json!(blank.clean());
    assert_eq!(blank["kind"], Value::Null);
    assert_eq!(blank["line"], Value::Null);

    let known: NoteSummary = serde_json::from_value(json!({
        "id": "1a2b3c4d5e6f",
        "title": "Herbs",
        "kind": "project",
        "line": "Basil",
        "changed": "2026-12-12T11:30:00Z"
    }))
    .unwrap();
    assert_eq!(json!(known.clean())["kind"], json!("project"));

    // UTF-8 safe truncation at 64 KiB.
    let multi = "ä".repeat(MAX_NOTE_TEXT_BYTES);
    let (cut_text, was_cut) = truncate_utf8(multi, MAX_NOTE_TEXT_BYTES);
    assert!(was_cut);
    assert!(cut_text.len() <= MAX_NOTE_TEXT_BYTES);
    let (same_text, not_cut) = truncate_utf8("hello".into(), MAX_NOTE_TEXT_BYTES);
    assert!(!not_cut && same_text == "hello");

    // clean_ids deduplicates and enforces cap.
    let ids = ["a", "b", "a", "c", "d", "e", "f"]
        .into_iter()
        .map(|s| Id::try_from(s.to_owned()).unwrap())
        .collect();
    assert_eq!(clean_ids(ids, 4).len(), 4);
}

/// `laid` in `status`: missing -> omitted, null -> null, valid -> kept (capped at 5), malformed -> omitted.
#[test]
fn laid_in_status_and_history_is_closed() {
    let state = |more: Value| {
        let mut line = json!({"event": "state", "unlocked": true});
        for (k, v) in more.as_object().unwrap() {
            line[k] = v.clone();
        }
        let Event::State { laid, .. } = serde_json::from_value(line).unwrap() else {
            unreachable!()
        };
        laid.map(|l| json!(l))
    };
    assert_eq!(state(json!({})), None);
    assert_eq!(state(json!({"laid": null})), Some(Value::Null));
    let good = json!({"ids": ["5f0c2a9b71de", "0b7d4e1f22aa"], "at": "2026-12-31T09:12:07Z"});
    assert_eq!(state(json!({"laid": good})), Some(good.clone()));
    let too_many = json!({
        "ids": ["n1", "n2", "n3", "n4", "n5", "n6", "n7"],
        "at": "2026-12-31T09:12:07Z"
    });
    assert_eq!(
        state(json!({"laid": too_many})).unwrap()["ids"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
    for bad in [
        json!({"ids": [], "at": "2026-12-31T09:12:07Z"}),
        json!({"ids": ["bad id"], "at": "2026-12-31T09:12:07Z"}),
        json!({"ids": ["5f0c2a9b71de"], "at": "yesterday"}),
        json!("5f0c2a9b71de"),
    ] {
        assert_eq!(state(json!({"laid": bad})), None);
    }

    // Event::Notes and Event::Note never pass through `for_page`.
    let notes_ev: Event = serde_json::from_value(json!({
        "event": "notes", "mark": "n_1", "same": true
    }))
    .unwrap();
    assert!(notes_ev.for_page().is_none());
    let note_ev: Event = serde_json::from_value(json!({
        "event": "note", "note": "5f0c2a9b71de", "title": "Lemon tree", "text": "hi", "cut": false
    }))
    .unwrap();
    assert!(note_ev.for_page().is_none());

    // `laid` in history is kept for his main talk (`own: None`) and omitted for task talks (`own: Some(_)`).
    let make_history = || -> Vec<Event> {
        vec![
            serde_json::from_value(json!({
                "event": "message",
                "message": "m_1",
                "at": "2026-12-31T09:12:07Z",
                "who": "him",
                "text": "hi",
                "cut": false,
                "pictures": 0,
                "laid": ["5f0c2a9b71de"]
            }))
            .unwrap(),
            serde_json::from_value(json!({
                "event": "message",
                "message": "m_2",
                "at": "2026-12-31T09:12:08Z",
                "who": "novie",
                "text": "hello",
                "cut": false,
                "pictures": 0,
                "laid": ["5f0c2a9b71de"]
            }))
            .unwrap(),
            serde_json::from_value(json!({"event": "page", "older": null})).unwrap(),
        ]
    };
    let (main_msgs, _) = history_messages(make_history(), None).map_err(|r| r.word()).unwrap();
    assert_eq!(main_msgs[0].get("laid"), Some(&json!(["5f0c2a9b71de"])));
    assert_eq!(main_msgs[1].get("laid"), None);
    let (own_msgs, _) = history_messages(make_history(), Some("task-own-key")).map_err(|r| r.word()).unwrap();
    assert_eq!(own_msgs[0].get("laid"), None);
    assert_eq!(own_msgs[1].get("laid"), None);

    // Event::Notes.reason: absent and null -> None; known -> Some; unknown non-null -> Err (fails closed to Refusal::Odd).
    let reason_of = |line: Value| {
        serde_json::from_value::<Event>(line).map(|ev| match ev {
            Event::Notes { reason, .. } => reason,
            _ => unreachable!(),
        })
    };
    assert!(matches!(
        reason_of(json!({"event": "notes", "mark": "n_1", "same": true})),
        Ok(None)
    ));
    assert!(matches!(
        reason_of(json!({"event": "notes", "mark": null, "notes": [], "left_out": 0, "reason": null})),
        Ok(None)
    ));
    assert!(matches!(
        reason_of(json!({"event": "notes", "mark": null, "notes": [], "left_out": 0, "reason": "no_notebook"})),
        Ok(Some(door::NoteReason::NoNotebook))
    ));
    assert!(matches!(
        reason_of(json!({"event": "notes", "mark": null, "notes": [], "left_out": 0, "reason": "unreadable"})),
        Ok(Some(door::NoteReason::Unreadable))
    ));
    assert!(reason_of(json!({"event": "notes", "mark": null, "notes": [], "left_out": 0, "reason": "future_reason"})).is_err());
    assert!(reason_of(json!({"event": "notes", "mark": null, "notes": [], "left_out": 0, "reason": 42})).is_err());
}

/// One damaged note inside `notes` is dropped and counted in `dropped` instead of emptying the list.
#[test]
fn damaged_notes_are_skipped_and_counted_and_note_names_are_closed() {
    let ev: Event = serde_json::from_value(json!({
        "event": "notes",
        "mark": "n_mix",
        "left_out": 2,
        "notes": [
            {
                "id": "5f0c2a9b71de",
                "title": "Lemon tree",
                "kind": "thing",
                "line": "Blue pot",
                "changed": "2026-12-20T17:03:00Z",
                "links": [],
                "replaced_by": null
            },
            { "id": "bad id!", "title": "Bad", "changed": "2026-12-20T17:03:00Z" },
            { "id": "no_title", "changed": "2026-12-20T17:03:00Z" },
            { "id": "bad_time", "title": "Bad time", "changed": "not-a-date" },
            42
        ]
    }))
    .unwrap();
    let Event::Notes {
        notes, left_out, ..
    } = ev
    else {
        unreachable!()
    };
    assert_eq!(notes.items.len(), 1);
    assert_eq!(json!(notes.items[0].title), json!("Lemon tree"));
    assert_eq!(notes.dropped, 4);
    assert_eq!(left_out.saturating_add(notes.dropped), 6);

    // Closed `names` map on `note`: drops empty, >120 chars, invisible/control, bad id, caps at 100.
    let mut bad_names = serde_json::Map::new();
    let long_key = "x".repeat(121);
    bad_names.insert("Balcony".into(), json!("0b7d4e1f22aa"));
    bad_names.insert("".into(), json!("0b7d4e1f22aa"));
    bad_names.insert(long_key.clone(), json!("0b7d4e1f22aa"));
    bad_names.insert("Bad\u{202e}name".into(), json!("0b7d4e1f22aa"));
    bad_names.insert("Ctrl\nname".into(), json!("0b7d4e1f22aa"));
    bad_names.insert("BadId".into(), json!("not an id"));
    for i in 0..10 {
        bad_names.insert(format!("Note {i}"), json!(format!("id_{i}")));
    }
    let Event::Note {
        names: filtered, ..
    } = serde_json::from_value(json!({
        "event": "note",
        "note": "5f0c2a9b71de",
        "title": "Lemon tree",
        "text": "See [[Balcony]].",
        "cut": false,
        "names": bad_names
    }))
    .unwrap()
    else {
        unreachable!()
    };
    assert_eq!(filtered.len(), 11);
    assert_eq!(
        filtered.get("Balcony").map(|v| json!(v)),
        Some(json!("0b7d4e1f22aa"))
    );
    assert!(!filtered.contains_key(""));
    assert!(!filtered.contains_key(&long_key));
    assert!(!filtered.contains_key("Bad\u{202e}name"));
    assert!(!filtered.contains_key("Ctrl\nname"));
    assert!(!filtered.contains_key("BadId"));

    // Cap at MAX_NOTE_NAMES (100).
    let mut many_names = serde_json::Map::new();
    for i in 0..105 {
        many_names.insert(format!("Note {i:03}"), json!(format!("id_{i}")));
    }
    let Event::Note { names, .. } = serde_json::from_value(json!({
        "event": "note",
        "note": "5f0c2a9b71de",
        "title": "Lemon tree",
        "text": "See [[Balcony]].",
        "cut": false,
        "names": many_names
    }))
    .unwrap() else {
        unreachable!()
    };
    assert_eq!(names.len(), MAX_NOTE_NAMES);

    // Older door without `names` yields empty map.
    let Event::Note { names: empty, .. } = serde_json::from_value(json!({
        "event": "note",
        "note": "5f0c2a9b71de",
        "title": "Lemon tree",
        "text": "See [[Balcony]].",
        "cut": false
    }))
    .unwrap() else {
        unreachable!()
    };
    assert!(empty.is_empty());
}

/// Ordinary lines allow exactly 4 MiB (+ `\n`) and refuse 4 MiB + 1; `notes` gets envelope headroom and refuses 1 over.
#[tokio::test]
async fn line_limits_allow_exact_boundary_and_extra_headroom_for_notes_only() {
    let base = 4 * 1024 * 1024;
    let notes_max = base + 64 * 1024;

    let make_text_line = |total_no_nl: usize| {
        let prefix = r#"{"v":1,"id":"me","n":0,"event":"text","add":""#;
        let suffix = r#""}"#;
        let pad = total_no_nl - prefix.len() - suffix.len();
        format!("{prefix}{}{suffix}\n", "a".repeat(pad))
    };
    let make_notes_line = |total_no_nl: usize| {
        let prefix = r#"{"v":1,"id":"me","n":0,"event":"notes","mark":"n_1","notes":[],"left_out":0,"reason":null,"pad":""#;
        let suffix = r#""}"#;
        let pad = total_no_nl - prefix.len() - suffix.len();
        format!("{prefix}{}{suffix}\n", "a".repeat(pad))
    };

    // Ordinary line: exactly 4 MiB + \n passes; 4 MiB + 1 + \n is refused.
    let exact = make_text_line(base);
    assert_eq!(exact.len(), base + 1);
    let mut lines = Lines::new(exact.as_bytes(), "me".into());
    assert!(matches!(
        lines.next(std::time::Duration::from_secs(5)).await,
        Ok(Event::Text { .. })
    ));

    let over = make_text_line(base + 1);
    assert_eq!(over.len(), base + 2);
    let mut lines = Lines::new(over.as_bytes(), "me".into());
    assert!(matches!(
        lines.next(std::time::Duration::from_secs(5)).await,
        Err(door::Refusal::Odd)
    ));

    // A 4 MiB + 100 byte `notes` line passes with the notes limit (and fails with the ordinary limit).
    let big_notes = make_notes_line(base + 100);
    let mut lines = Lines::new(big_notes.as_bytes(), "me".into());
    assert!(matches!(
        lines.next(std::time::Duration::from_secs(5)).await,
        Err(door::Refusal::Odd)
    ));
    let mut lines = Lines::with_limit(big_notes.as_bytes(), "me".into(), notes_max);
    assert!(matches!(
        lines.next(std::time::Duration::from_secs(5)).await,
        Ok(Event::Notes { .. })
    ));

    // Notes line: exactly notes_max + \n passes; notes_max + 1 + \n is refused.
    let notes_exact = make_notes_line(notes_max);
    assert_eq!(notes_exact.len(), notes_max + 1);
    let mut lines = Lines::with_limit(notes_exact.as_bytes(), "me".into(), notes_max);
    assert!(matches!(
        lines.next(std::time::Duration::from_secs(5)).await,
        Ok(Event::Notes { .. })
    ));

    let notes_over = make_notes_line(notes_max + 1);
    assert_eq!(notes_over.len(), notes_max + 2);
    let mut lines = Lines::with_limit(notes_over.as_bytes(), "me".into(), notes_max);
    assert!(matches!(
        lines.next(std::time::Duration::from_secs(5)).await,
        Err(door::Refusal::Odd)
    ));
}

#[test]
fn a_picture_is_what_its_first_bytes_say() {
    let of = |b: &[u8]| Picture::of(b).map(Picture::word);
    assert_eq!(of(b"\x89PNG\r\n\x1a\n...."), Some("image/png"));
    assert_eq!(of(b"\xff\xd8\xff\xe0"), Some("image/jpeg"));
    assert_eq!(of(b"GIF89a"), Some("image/gif"));
    assert_eq!(of(b"RIFF\x01\x02\x03\x04WEBPVP8 "), Some("image/webp"));
    for none in [
        b"".as_slice(),
        b"<svg onload=x>",
        b"RIFF\x01\x02\x03\x04WAVE",
        b"<html>GIF89a",
        b"\0\0\0\x18ftypheic",
        b"%PDF-1.7",
    ] {
        assert_eq!(of(none), None);
    }
}

/// By the bytes alone: a page and a drawing of hers are words here, whatever they are called.
#[test]
fn a_file_of_hers_leaves_with_one_of_our_own_types() {
    for (bytes, kind) in [
        (b"\x89PNG\r\n\x1a\n....".as_slice(), "image/png"),
        (b"\xff\xd8\xff\xe0", "image/jpeg"),
        (b"GIF89a", "image/gif"),
        (b"RIFF\x01\x02\x03\x04WEBPVP8 ", "image/webp"),
        (b"%PDF-1.7", "application/pdf"),
        (
            b"<!doctype html><script>1</script>",
            "text/plain; charset=utf-8",
        ),
        (b"<svg onload=x>", "text/plain; charset=utf-8"),
        (b"<html>GIF89a", "text/plain; charset=utf-8"),
        (b"", "text/plain; charset=utf-8"),
        (b"<html>\0", "application/octet-stream"),
        (b"<html>\xff\xfe", "application/octet-stream"),
        (b"MZ\x90\0", "application/octet-stream"),
    ] {
        assert_eq!(made::served_as(bytes), kind, "{bytes:?}");
    }
}

#[test]
fn the_name_of_a_file_of_hers_hides_nothing_and_leads_nowhere() {
    let of = |said: &str| String::from(made::FileName::from(said.to_owned()));
    let long = "ä".repeat(300);
    for (said, name) in [
        ("plan.md", "plan.md"),
        ("Pläne für März.md", "Pläne für März.md"),
        ("/etc/passwd", "passwd"),
        ("..\\..\\lemon.exe", "lemon.exe"),
        ("photo\u{202e}gpj.exe", "photogpj.exe"),
        ("a\u{2066}b\u{200b}\u{2028}c\r\nX: 1", "abcX: 1"),
        ("a....b", "a.b"),
        ("", "file"),
        ("  ", "file"),
        ("..", "file"),
        ("x/", "file"),
    ] {
        assert_eq!(of(said), name, "{said:?}");
    }
    let cut = of(&format!("{long}.markdown"));
    assert_eq!(cut.chars().count(), 200);
    assert!(cut.ends_with("ä.markdown"));
    assert_eq!(of(&long).chars().count(), 200);
}

/// What the page is told of a message: known fields only, at most ten, each once; one that can't be read costs only itself.
#[tokio::test]
async fn the_files_under_a_message_are_read_one_by_one() {
    let made = |list: Value| async move {
        let line = json!({"v": 1, "id": "me", "n": 0, "event": "reply", "run": "r_1", "result": "completed", "text": "Hm.", "cut": false, "pictures": 0, "made": list});
        let (events, broken) = all("me", &format!("{line}\n")).await;
        assert_eq!(broken, Some("lost"));
        let told = events[0].for_page().unwrap();
        assert_eq!(told["text"], "Hm.");
        told.get("made").cloned()
    };
    let good = json!({"made": "a_1", "name": "plan.md", "type": "text/markdown", "size": 7});
    let odd = json!({"made": "a_2", "name": "../x\u{202e}y", "type": "text/x-new", "size": 7, "path": "made/x"});
    let told = made(json!([good, good, odd, {"made": "../a", "name": "x", "type": "text/plain", "size": 1}, {"made": "a_3"}, 7])).await;
    assert_eq!(
        told.unwrap(),
        json!([good, {"made": "a_2", "name": "xy", "type": "application/octet-stream", "size": 7}])
    );
    let many: Vec<Value> = (0..12)
        .map(|n| json!({"made": format!("a_{n}"), "name": "x", "type": "text/plain", "size": 1}))
        .collect();
    assert_eq!(
        made(json!(many)).await.unwrap().as_array().unwrap().len(),
        10
    );
    for none in [json!([]), json!(null), json!("x"), json!([1])] {
        assert_eq!(made(none).await, None);
    }
}

#[test]
fn turned_down_strips_body_cookie_and_file_header() {
    let mut req = Request::builder()
        .method(Method::POST)
        .uri("/api/novie-tab/file")
        .header(header::CONTENT_LENGTH, "5")
        .header(header::TRANSFER_ENCODING, "chunked")
        .header(
            FILE_HEADER,
            "name=secret-tax.pdf&size=5&sha256=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        )
        .header(header::COOKIE, format!("{COOKIE}=abc.def; other=1"))
        .body(Body::from("hello"))
        .unwrap();
    turned_down(&mut req);
    assert!(req.headers().get(FILE_HEADER).is_none());
    assert!(req.headers().get(header::CONTENT_LENGTH).is_none());
    assert!(req.headers().get(header::TRANSFER_ENCODING).is_none());
    let cookies: Vec<&str> = req
        .headers()
        .get_all(header::COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap())
        .collect();
    assert_eq!(cookies, vec!["other=1"]);
}

#[tokio::test]
async fn empty_trailer_and_drip_frames_hit_file_deadlines() {
    use axum::http::HeaderMap;
    use futures_util::stream;
    use http_body::Frame;

    // 1. Repeated empty DATA frames never reset `between`.
    let mut empty_body = Body::from_stream(stream::unfold((), |()| async {
        tokio::time::sleep(Duration::from_millis(15)).await;
        Some((Ok::<_, std::io::Error>(Bytes::new()), ()))
    }));
    let started = Instant::now();
    let why = next_data(
        &mut empty_body,
        Duration::from_millis(80),
        Instant::now() + Duration::from_millis(500),
    )
    .await
    .unwrap_err();
    assert_eq!(why.word(), "unfinished");
    assert!(started.elapsed() < Duration::from_millis(300));

    // 2. Repeated non-DATA trailer frames never reset `between`.
    let trailer_stream = stream::unfold((), |()| async {
        tokio::time::sleep(Duration::from_millis(15)).await;
        Some((
            Ok::<_, std::io::Error>(Frame::trailers(HeaderMap::new())),
            (),
        ))
    });
    let mut trailer_body = Body::new(http_body_util::StreamBody::new(trailer_stream));
    let started = Instant::now();
    let why = next_data(
        &mut trailer_body,
        Duration::from_millis(80),
        Instant::now() + Duration::from_millis(500),
    )
    .await
    .unwrap_err();
    assert_eq!(why.word(), "unfinished");
    assert!(started.elapsed() < Duration::from_millis(300));

    // 3. 1-byte DATA frames faster than `between` still hit the overall `deadline`.
    let mut drip_body = Body::from_stream(stream::unfold((), |()| async {
        tokio::time::sleep(Duration::from_millis(30)).await;
        Some((Ok::<_, std::io::Error>(Bytes::from_static(b"x")), ()))
    }));
    let deadline = Instant::now() + Duration::from_millis(120);
    let started = Instant::now();
    let mut got = 0usize;
    let err = loop {
        match next_data(&mut drip_body, Duration::from_millis(80), deadline).await {
            Ok(b) => got += b.len(),
            Err(e) => break e,
        }
    };
    assert_eq!(err.word(), "unfinished");
    assert!(got >= 1);
    assert!(started.elapsed() < Duration::from_millis(350));

    // 4. Stalled/lost transfers skip the second drain.
    assert!(!should_drain(&Err(Refusal::code(Code::Unfinished))));
    assert!(!should_drain(&Err(Refusal::Lost)));
    assert!(should_drain(&Err(Refusal::code(Code::TooLarge))));
}

#[test]
fn a_file_is_named_once_and_whole() {
    let sha = "a".repeat(64);
    let said = |name: &str, size: &str, sha: &str| format!("name={name}&size={size}&sha256={sha}");
    let good = Named::of(&said("a%20b.pdf", "7", &sha)).unwrap();
    assert_eq!((good.name.as_str(), good.size), ("a b.pdf", 7));
    let long = "a".repeat(256);
    for bad in [
        String::new(),
        said("", "7", &sha),
        said("   ", "7", &sha),
        said(".", "7", &sha),
        said("..", "7", &sha),
        said("a..b.pdf", "7", &sha),
        said("..%2F..%2Fetc%2Fpasswd", "7", &sha),
        said("a%2Fb.pdf", "7", &sha),
        said("a%5Cb.pdf", "7", &sha),
        said("a%E2%80%AEfdp.exe", "7", &sha),
        said("a%E2%81%A6b%E2%81%A9", "7", &sha),
        said("a%E2%80%8Bb", "7", &sha),
        said("a%E2%80%A8b", "7", &sha),
        said("a%E2%80%A9b", "7", &sha),
        said(&long, "7", &sha),
        said("a%00", "7", &sha),
        said("a%0A", "7", &sha),
        said("a", "0", &sha),
        said("a", "-1", &sha),
        said("a", "x", &sha),
        said("a", "7", "abc"),
        said("a", "7", &"A".repeat(64)),
        format!("{}&name=b", said("a", "7", &sha)),
        format!("{}&other=1", said("a", "7", &sha)),
    ] {
        assert!(Named::of(&bad).is_none(), "{bad}");
    }
}

/// A talk of his Diary, or one that can't be read, is not in the list; the others are.
#[test]
fn a_diary_talk_is_never_in_the_list() {
    let one = |chat: &str| json!({"chat": chat, "began": null, "last": "2026-12-24T23:55:00Z"});
    let with = |field: &str, value: Value| {
        let mut talk = one("t_diary");
        talk[field] = value;
        talk
    };
    let list = json!([
        one("t_1"),
        with("talk", json!("diary")),
        with("day", json!("2026-12-26")),
        with("last", json!("yesterday")),
        with("chat", json!("no id!")),
        {"chat": "t_2", "began": "2026-12-23T10:00:00Z", "last": "2026-12-23T10:05:00Z", "title": "MARKER"}
    ]);
    let said = json!({"event": "chats", "now": "t_1", "list": list, "more": false});
    let Event::Chats { list, .. } = serde_json::from_value(said).unwrap() else {
        unreachable!()
    };
    assert_eq!(
        json!(list),
        json!([one("t_1"), {"chat": "t_2", "began": "2026-12-23T10:00:00Z", "last": "2026-12-23T10:05:00Z"}])
    );
}

/// Choices that aren't the format are left out whole, and the model never comes along.
#[test]
fn a_choice_that_cannot_be_read_is_not_shown() {
    let read = |v: Value| {
        let Event::Choices { thinking } = serde_json::from_value(v).unwrap() else {
            unreachable!()
        };
        json!(thinking)
    };
    let model = json!({"now": "MARKER", "name": "MARKER", "list": [], "holds": "everywhere"});
    let good = json!({"now": "low", "list": ["off", "low"], "holds": "talk", "rereads": true});
    let mut more = good.clone();
    more["why"] = json!("MARKER");
    assert_eq!(
        read(
            json!({"event": "choices", "model": model, "thinking": more, "permissions": {"now": "MARKER"}})
        ),
        good
    );
    for (field, bad) in [
        ("now", json!("a level")),
        ("now", json!("x".repeat(21))),
        ("list", json!(["off", ""])),
        ("list", json!(["off", "<b>"])),
        ("holds", json!("sometimes")),
        ("rereads", json!("yes")),
    ] {
        let mut thinking = good.clone();
        thinking[field] = bad;
        let said = read(json!({"event": "choices", "model": model, "thinking": thinking}));
        assert_eq!(said, Value::Null, "{field}");
    }
    assert_eq!(read(json!({"event": "choices"})), Value::Null);
}

/// What goes on by itself ends by itself: with its answer, or after its time when her door hangs, and gives its place back.
#[tokio::test]
async fn what_goes_on_by_itself_is_bounded_in_time_and_number() {
    let places = Arc::new(Semaphore::new(2));
    let ask = || Request::new(Body::from("{}"));
    let quick = |_| async { Response::new(Body::empty()) };
    let hangs = |_| std::future::pending::<Response<Body>>();
    let (soon, most) = (Duration::from_secs(5), Duration::from_millis(80));
    let all = || Arc::clone(&places);
    let said = goes_on_for(soon, most, all(), true, ask(), quick).await;
    assert_eq!(said.status(), StatusCode::OK);
    assert_eq!(places.available_permits(), 2);
    // Two that hang have both places.
    for _ in 0..2 {
        crate::egress::spawn_in_context(goes_on_for(soon, most, all(), true, ask(), hangs));
    }
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(places.available_permits(), 0);
    // A third waits until one is free.
    let said = goes_on_for(soon, most, all(), true, ask(), quick).await;
    assert_eq!(said.status(), StatusCode::OK);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(places.available_permits(), 2, "nothing is left behind");
    let said = goes_on_for(soon, most, all(), true, ask(), hangs).await;
    assert_eq!(said.status(), StatusCode::SERVICE_UNAVAILABLE);
}

/// A stranger's request takes no place and is not read here.
#[tokio::test]
async fn a_stranger_takes_no_place() {
    let places = Arc::new(Semaphore::new(0));
    let never = futures_util::stream::pending::<Result<Bytes, std::io::Error>>();
    let req = Request::new(Body::from_stream(never));
    let quick = |_| async { Response::new(Body::empty()) };
    let (soon, most) = (Duration::from_secs(5), Duration::from_secs(5));
    let said = goes_on_for(soon, most, places, false, req, quick);
    let said = tokio::time::timeout(Duration::from_secs(1), said).await;
    assert_eq!(said.unwrap().status(), StatusCode::OK);
}

/// Who announces a request and never sends it takes no place, and is let go.
#[tokio::test]
async fn a_sender_who_dawdles_takes_nobodys_place() {
    let places = Arc::new(Semaphore::new(1));
    let never = futures_util::stream::pending::<Result<Bytes, std::io::Error>>();
    let slow = Request::new(Body::from_stream(never));
    let quick = |_| async { Response::new(Body::empty()) };
    let (soon, most) = (Duration::from_millis(120), Duration::from_secs(5));
    let one = crate::egress::spawn_in_context(goes_on_for(
        soon,
        most,
        Arc::clone(&places),
        true,
        slow,
        quick,
    ));
    tokio::time::sleep(Duration::from_millis(40)).await;
    assert_eq!(places.available_permits(), 1);
    assert_eq!(one.await.unwrap().status(), StatusCode::BAD_REQUEST);
}

/// No more of a request is read here than a write can be long, whoever sends it.
#[tokio::test]
async fn a_write_that_is_too_long_is_not_read() {
    let places = Arc::new(Semaphore::new(1));
    let (soon, most) = (Duration::from_secs(5), Duration::from_secs(5));
    for (long, status) in [
        (WRITE, StatusCode::OK),
        (WRITE + 1, StatusCode::PAYLOAD_TOO_LARGE),
    ] {
        let said = |req: Request<Body>| async move {
            let got = crate::account_routes::read_body(req.into_body(), BODY).await;
            assert_eq!(got.map(|b| b.bytes.len()), Ok(WRITE));
            Response::new(Body::empty())
        };
        let req = Request::new(Body::from(vec![b'x'; long]));
        let answer = goes_on_for(soon, most, Arc::clone(&places), true, req, said).await;
        assert_eq!(answer.status(), status, "{long}");
    }
}
