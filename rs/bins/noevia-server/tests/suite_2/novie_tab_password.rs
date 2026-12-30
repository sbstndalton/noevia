//! A password for her page and what is open there (novie_tab/password.rs), against the made-up door. Every password here is made up.
use super::*;

const WORD: &str = "green kettles sing at \"noon\" \\o/ \u{fc}ber";
/// What he signs in to Noevia with, in this test.
const NOEVIAS: &str = "made-up Noevia sign-in 77";
/// Its hash as the app keeps it.
const HASH: &str = "$argon2id$v=19$m=19456,t=2,p=1$bm9ldmlhZGVjb3lzYWx0$HpGGBXernV1IZWuISFFzRIOSFejjC8nzM4pegShZ7tw";

/// Another browser of his: signed in, not unlocked.
fn stranger(at: SocketAddr) -> Him {
    Him {
        at,
        cookie: ADMIN.replace("cowork_session=", "cowork_session=second-session; was="),
    }
}

fn open(word: &str) -> Value {
    json!({"step": "open", "password": word, "device": "d_madeUpDevice0000000001", "name": "Firefox, Windows"})
}

fn set(word: &str) -> Value {
    json!({"step": "set", "password": word})
}

/// Opens her on another browser with the password.
async fn opened(at: SocketAddr) -> Him {
    let mut new = stranger(at);
    let said = new.post("/password", open(WORD)).await;
    assert_eq!(said.status, 200, "{}", said.text);
    let first = said.cookies()[0].split(';').next().unwrap().to_owned();
    new.cookie = format!("{}; {first}", new.cookie);
    new
}

fn heard(door: &Door, step: &str) -> Vec<Value> {
    let all = door.heard();
    all.into_iter()
        .filter(|h| h["do"] == "password" && h["step"] == step)
        .collect()
}

/// His account signs in with [`NOEVIAS`].
fn noevias(data: &Path) {
    let db = Connection::open(data.join("cowork.db")).unwrap();
    db.execute("UPDATE users SET password_hash=?1 WHERE id=?2", (HASH, A))
        .unwrap();
}

#[tokio::test]
async fn set_with_a_passkey_it_opens_her_elsewhere_for_four_hours() {
    let (_data, door, him) = tab().await;
    let state = him.get("/status").await.json();
    assert_eq!(
        (&state["password"], &state["with"], &state["signins"]),
        (&json!({"set": false}), &json!("passkey"), &json!(0))
    );
    let new = stranger(him.at);
    assert_eq!(
        new.post("/password", json!({"step": "can"})).await.json(),
        json!({"can": true})
    );
    assert_eq!(
        him.post("/password", set(WORD)).await.json(),
        json!({"set": true})
    );
    assert_eq!(heard(&door, "set")[0]["password"], WORD, "letter by letter");

    let said = new.post("/password", open(WORD)).await;
    assert_eq!(said.status, 200, "{}", said.text);
    assert_eq!(said.json()["with"], "password");
    assert_eq!(said.json().as_object().unwrap().len(), 2, "{}", said.text);
    assert_eq!(said.cookies().len(), 2);
    for cookie in said.cookies() {
        let parts: Vec<&str> = cookie.split("; ").collect();
        let age: u32 = parts[2].strip_prefix("Max-Age=").unwrap().parse().unwrap();
        assert!((14_300..=14_400).contains(&age), "{age}");
        assert_eq!(parts[3..], ["HttpOnly", "Secure", "SameSite=Strict"]);
    }
    let told = heard(&door, "open").pop().unwrap();
    assert_eq!(told["password"], WORD);
    assert_eq!(told["name"], "Firefox, Windows");
    // It didn't come through the tunnel: nobody knows from where, so nothing is said.
    assert!(told.get("from").is_none(), "{told}");

    let there = opened(him.at).await;
    let state = there.get("/status").await.json();
    assert_eq!(
        (&state["with"], &state["signins"]),
        (&json!("password"), &json!(1))
    );
    assert_eq!(
        him.post("/password", json!({"step": "remove"}))
            .await
            .json(),
        json!({"set": false})
    );
    assert_eq!(
        there.get("/status").await.json(),
        json!({"unlocked": false})
    );
}

/// A wrong one and none at all look the same, and a pause is told as the door tells it.
#[tokio::test]
async fn wrong_says_no_more_than_that_and_pauses_are_the_doors() {
    let (_data, door, him) = tab().await;
    let new = stranger(him.at);
    let none = new.post("/password", open("not this one at all")).await;
    door.set(json!({"password": WORD, "misses": 0}));
    let wrong = new.post("/password", open("not this one at all")).await;
    assert_eq!(code(&none), (403, "wrong".into()));
    assert_eq!((none.status, &none.text), (wrong.status, &wrong.text));
    for word in ["no", "nor this"] {
        assert_eq!(code(&new.post("/password", open(word)).await).1, "wrong");
    }
    door.set(json!({"misses": 5, "pausedMs": 0}));
    let said = new.post("/password", open("nor this")).await;
    assert_eq!(code(&said), (403, "wrong".into()));
    assert_eq!(said.json()["retry_after"], 240);
    let said = new.post("/password", open(WORD)).await;
    assert_eq!(code(&said), (429, "too_many".into()));
    assert!((239..=240).contains(&said.json()["retry_after"].as_u64().unwrap()));
    // Shut until a passkey has opened her: the door names no time, and none is made up here.
    door.set(json!({"misses": 50, "pausedMs": 0}));
    let said = new.post("/password", open(WORD)).await;
    assert_eq!(
        said.json(),
        json!({"event": "error", "code": "too_many", "retry_after": null})
    );
}

#[tokio::test]
async fn only_a_passkey_sets_it_and_a_password_does_less() {
    let (data, door, him) = tab().await;
    noevias(data.path());
    door.set(json!({"password": WORD}));
    let there = opened(him.at).await;
    let locked = stranger(him.at);
    for body in [set("another one, long enough"), json!({"step": "remove"})] {
        let said = there.post("/password", body.clone()).await;
        assert_eq!(code(&said), (403, "need_passkey".into()), "{body}");
        let said = locked.post("/password", body.clone()).await;
        assert_eq!(code(&said), (423, "locked".into()), "{body}");
    }
    // Nor does it learn whether something is his Noevia password: that isn't looked at.
    let said = there.post("/password", set(NOEVIAS)).await;
    assert_eq!(code(&said), (403, "need_passkey".into()));
    // An unlock that is made up, by somebody who has only his session.
    let mut forged = stranger(him.at);
    let real = there.cookie.split("noevia_novie_pass=").nth(1).unwrap();
    let seal = real.split('.').next().unwrap();
    forged.cookie = format!(
        "{}; noevia_novie_pass={seal}.p_madeUpMadeUpMadeUp",
        forged.cookie
    );
    let said = forged.post("/password", set(NOEVIAS)).await;
    assert_eq!(code(&said), (423, "locked".into()));
    assert!(heard(&door, "set").is_empty());

    let noted = json!({"step": "noted", "ask": "k_1"});
    assert_eq!(
        code(&there.post("/key", noted).await),
        (403, "need_passkey".into())
    );
    for step in ["seen", "not_me"] {
        let mut body = json!({"step": step});
        if step == "not_me" {
            let list = there
                .post("/sessions", json!({"step": "list"}))
                .await
                .json();
            body["session"] = list["list"][0]["session"].clone();
        }
        let said = there.post("/sessions", body).await;
        assert_eq!(code(&said), (403, "need_passkey".into()), "{step}");
    }
}

/// "Allow once" with the password: only while the door says that a tap is enough, and then as on any other page.
#[tokio::test]
async fn allow_by_a_tap_is_the_same_with_the_password() {
    let (_data, door, him) = tab().await;
    door.set(json!({"password": WORD}));
    let there = opened(him.at).await;
    let (card, _rest) = there.say_until("#command", "approval").await;
    let once = question(&card, "once");
    let mut begin = once.clone();
    begin["step"] = json!("begin");
    for body in [&once, &begin] {
        let said = there.post("/approval", body.clone()).await;
        assert_eq!(code(&said), (403, "need_passkey".into()), "{body}");
    }
    door.set(json!({"byTap": true}));
    let state = there.get("/status").await.json();
    assert_eq!(
        (&state["with"], &state["once_touch"]),
        (&json!("password"), &json!(false))
    );
    let said = there.post("/approval", begin).await;
    assert_eq!(code(&said), (403, "need_passkey".into()), "no touch of his");
    // Whoever has only his session has neither.
    let said = stranger(him.at).post("/approval", once.clone()).await;
    assert_eq!(code(&said), (423, "locked".into()));
    let said = there.post("/approval", once.clone()).await;
    assert_eq!(said.json(), json!({"choice": "once"}), "{}", said.text);
    let again = there.post("/approval", once).await;
    assert!(is_over(&again), "{} {}", again.status, again.text);
    // The rest needs a passkey as before.
    let said = there
        .post("/password", set("another one, long enough"))
        .await;
    assert_eq!(code(&said), (403, "need_passkey".into()));
}

/// Typed for one question, the password allows that one, on a page that it has opened and on any other.
#[tokio::test]
async fn typed_for_one_question_the_password_allows_that_one() {
    let (_data, door, him) = tab().await;
    door.set(json!({"password": WORD, "does": []}));
    let there = opened(him.at).await;
    let answers = || {
        let heard = door.heard().into_iter();
        heard.filter(|h| h["do"] == "approval").collect::<Vec<_>>()
    };
    for page in [&there, &him] {
        let (card, _rest) = page.say_until("#command", "approval").await;
        let bare = question(&card, "once");
        let mut once = bare.clone();
        once["password"] = json!(WORD);
        // Nothing but a whole yes takes one, and never together with a touch.
        let before = answers().len();
        for (key, other) in [
            ("step", json!("begin")),
            ("choice", json!("deny")),
            ("choice", json!("always")),
            ("challenge_id", json!("c_1")),
            ("password", json!("")),
            ("password", json!(7)),
        ] {
            let mut odd = once.clone();
            odd[key] = other;
            let said = page.post("/approval", odd).await;
            assert_eq!(code(&said), (400, "bad_request".into()), "{key}");
        }
        assert_eq!(answers().len(), before, "none of them got to the door");
        let mut wrong = once.clone();
        wrong["password"] = json!("not this one at all");
        let said = page.post("/approval", wrong).await;
        assert_eq!(code(&said), (403, "wrong".into()));
        assert!(!said.text.contains("not this"), "{}", said.text);

        let said = page.post("/approval", once.clone()).await;
        assert_eq!(said.json(), json!({"choice": "once"}), "{}", said.text);
        let told = answers().pop().unwrap();
        assert_eq!(told["password"], WORD, "letter by letter");
        assert!(told.get("challenge_id").is_none() && told.get("credential").is_none());
        let again = page.post("/approval", once).await;
        assert!(is_over(&again), "{} {}", again.status, again.text);
        // It was for that question. The next one asks for it again.
        let (next, _rest) = page.say_until("#command", "approval").await;
        let said = page.post("/approval", question(&next, "once")).await;
        assert_eq!(code(&said), (403, "need_passkey".into()));
        let said = page.post("/approval", question(&next, "deny")).await;
        assert_eq!(said.json(), json!({"choice": "deny"}));
    }
    // Who isn't in has no question to allow, and an older door knows nothing of this.
    let (card, _rest) = him.say_until("#command", "approval").await;
    let mut once = question(&card, "once");
    once["password"] = json!(WORD);
    let said = stranger(him.at).post("/approval", once.clone()).await;
    assert_eq!(code(&said), (423, "locked".into()));
    door.set(json!({"does": null}));
    let said = him.post("/approval", once).await;
    assert_eq!(code(&said), (400, "bad_request".into()));
}

/// The door can't know it, so this server looks, as often as a sign-in may be tried and no more.
#[tokio::test]
async fn his_noevia_password_is_refused_and_nobody_can_guess_it_here() {
    let (data, door, him) = tab().await;
    noevias(data.path());
    for word in [NOEVIAS.to_owned(), format!(" {NOEVIAS} ")] {
        let said = him.post("/password", set(&word)).await;
        assert_eq!(
            (said.status, said.json()),
            (
                422,
                json!({"event": "error", "code": "weak", "retry_after": null, "why": "noevia"})
            )
        );
        assert!(!said.text.contains("77"));
    }
    assert!(heard(&door, "set").is_empty(), "the door was told");
    for n in 0..3 {
        let said = him
            .post("/password", set(&format!("a good one, number {n}")))
            .await;
        assert_eq!(said.json(), json!({"set": true}));
    }
    // A good one in between gives no new tries.
    let said = him.post("/password", set(NOEVIAS)).await;
    assert_eq!(code(&said), (429, "too_many".into()));
    assert!((800..=900).contains(&said.json()["retry_after"].as_u64().unwrap()));
    let said = him.post("/password", set("yet another good one")).await;
    assert_eq!(code(&said), (429, "too_many".into()));
    assert_eq!(heard(&door, "set").len(), 3);
    // The other half of the door isn't slowed by it.
    assert_eq!(
        him.post("/password", json!({"step": "remove"}))
            .await
            .status,
        200
    );
}

#[tokio::test]
async fn too_weak_is_said_by_the_door_with_its_reason() {
    let (_data, _door, him) = tab().await;
    for (word, why) in [
        ("kurz", "short"),
        (&"long ".repeat(50), "long"),
        ("novienovienovie", "common"),
    ] {
        let said = him.post("/password", set(word)).await;
        assert_eq!(code(&said), (422, "weak".into()));
        assert_eq!(said.json()["why"], why);
        assert!(!said.text.contains(word));
    }
}

#[tokio::test]
async fn he_sees_what_is_open_and_closes_it_at_the_door() {
    let (_data, door, him) = tab().await;
    door.set(json!({"password": WORD}));
    let there = opened(him.at).await;
    let list = him.post("/sessions", json!({"step": "list"})).await.json();
    let list = list["list"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(
        (
            &list[0]["with"],
            &list[0]["here"],
            &list[0]["new"],
            &list[0]["name"]
        ),
        (
            &json!("password"),
            &json!(false),
            &json!(true),
            &json!("Firefox, Windows")
        )
    );
    assert_eq!(list[1]["here"], true);
    let theirs = list[0]["session"].clone();
    let read = him.post("/sessions", json!({"step": "seen"})).await.json();
    assert_eq!(read["list"][0]["new"], false);

    // A session of the password doesn't close one of the passkey.
    let body = json!({"step": "close", "session": list[1]["session"]});
    assert_eq!(
        code(&there.post("/sessions", body).await),
        (403, "need_passkey".into())
    );
    let left = him
        .post("/sessions", json!({"step": "close", "session": theirs}))
        .await
        .json();
    assert_eq!(left["list"].as_array().unwrap().len(), 1);
    assert_eq!(
        there.get("/status").await.json(),
        json!({"unlocked": false})
    );
    let again = json!({"step": "close", "session": theirs});
    assert_eq!(
        code(&him.post("/sessions", again).await),
        (409, "not_found".into())
    );

    // "That wasn't me" ends it and takes the password away.
    let there = opened(him.at).await;
    let list = him.post("/sessions", json!({"step": "list"})).await.json();
    let body = json!({"step": "not_me", "session": list["list"][0]["session"]});
    let left = him.post("/sessions", body).await.json();
    assert_eq!(left["list"].as_array().unwrap().len(), 1);
    assert_eq!(
        there.get("/status").await.json(),
        json!({"unlocked": false})
    );
    assert_eq!(
        him.get("/status").await.json()["password"],
        json!({"set": false})
    );
    let left = him.post("/sessions", json!({"step": "close_all"})).await;
    assert_eq!(left.json(), json!({"list": []}));
    assert_eq!(him.get("/status").await.json(), json!({"unlocked": false}));
}

/// "That was me" for one of two: by its name, where the door can take names. Today's can't, and then it counts for all.
#[tokio::test]
async fn known_is_said_for_the_ones_that_are_named() {
    let (_data, door, him) = tab().await;
    door.set(json!({"password": WORD}));
    for device in ["d_madeUpDevice0000000001", "d_madeUpDevice0000000002"] {
        let mut body = open(WORD);
        body["device"] = json!(device);
        assert_eq!(stranger(him.at).post("/password", body).await.status, 200);
    }
    let news = |list: &Value| -> Vec<Value> {
        let all = list["list"].as_array().unwrap().iter();
        all.filter(|s| s["new"] == true)
            .map(|s| s["session"].clone())
            .collect()
    };
    let both = news(&him.post("/sessions", json!({"step": "list"})).await.json());
    assert_eq!(both.len(), 2);
    let one = json!({"step": "seen", "sessions": [both[0]]});
    let state = him.get("/status").await.json();
    assert_eq!(state["password"], json!({"set": true}), "no word of names");
    let said = him.post("/sessions", one.clone()).await;
    assert_eq!(code(&said), (400, "bad_request".into()), "said for nobody");
    door.set(json!({"seenNames": true}));
    let state = him.get("/status").await.json();
    assert_eq!(state["password"], json!({"set": true, "seen_names": true}));
    let left = him.post("/sessions", one).await.json();
    assert_eq!(news(&left), [both[1].clone()]);
    for names in [json!([]), json!(["no id!"]), json!("s_1"), Value::Null] {
        let said = him
            .post("/sessions", json!({"step": "seen", "sessions": names}))
            .await;
        assert_eq!(code(&said), (400, "bad_request".into()));
    }
    let left = him.post("/sessions", json!({"step": "seen"})).await.json();
    assert!(news(&left).is_empty());
}

/// A door that keeps every opening: what became of each is told until he has answered, also of one that is over; and a
/// session of the password may take the password away, never set one.
#[tokio::test]
async fn every_opening_is_told_with_how_it_ended_and_what_he_said() {
    let (_data, door, him) = tab().await;
    door.set(json!({"password": WORD, "seenNames": true}));
    let list = json!({"step": "list"});
    let first = opened(him.at).await;
    first.post("/unlock", json!({"step": "lock"})).await;
    let second = opened(him.at).await;
    let all = him.post("/sessions", list.clone()).await.json();
    assert_eq!(all["openings_dropped"], 0);
    let openings = all["openings"].as_array().unwrap();
    assert_eq!(openings.len(), 2, "newest first");
    let of = |o: &Value| (o["how"].clone(), o["said"].clone(), o["new"].clone());
    assert_eq!(
        of(&openings[0]),
        (Value::Null, Value::Null, json!(false)),
        "open, and the device is known by now"
    );
    assert_eq!(
        of(&openings[1]),
        (json!("locked"), Value::Null, json!(true))
    );
    assert_eq!(openings[1]["name"], "Firefox, Windows");
    assert!(openings[1]["ended"].is_string() && openings[1].get("until").is_none());

    // The door may count them, too; without that, no word of it.
    let state = him.get("/status").await.json();
    assert!(state["password"].get("opened").is_none(), "{state}");
    door.set(json!({"countsOpened": true}));
    let state = him.get("/status").await.json();
    assert_eq!(
        state["password"]["opened"], 2,
        "also the one from a device it knew"
    );

    // A bare `seen` answers for none of them, a name for one.
    let bare = him.post("/sessions", json!({"step": "seen"})).await.json();
    assert_eq!(bare["openings"][1]["said"], Value::Null);
    let one = json!({"step": "seen", "sessions": [openings[1]["session"]]});
    let said = him.post("/sessions", one).await.json();
    assert_eq!(
        (&said["openings"][0]["said"], &said["openings"][1]["said"]),
        (&Value::Null, &json!("me"))
    );
    // The password sees them and answers for none.
    let seen = second.post("/sessions", list.clone()).await.json();
    assert_eq!(seen["openings"].as_array().unwrap().len(), 2);
    let said = second
        .post(
            "/sessions",
            json!({"step": "seen", "sessions": [openings[0]["session"]]}),
        )
        .await;
    assert_eq!(code(&said), (403, "need_passkey".into()));
    assert_eq!(
        code(
            &second
                .post("/password", set("another one, long enough"))
                .await
        ),
        (403, "need_passkey".into())
    );
    let removed = second.post("/password", json!({"step": "remove"})).await;
    assert_eq!(removed.json(), json!({"set": false}));
    assert_eq!(
        second.get("/status").await.json(),
        json!({"unlocked": false})
    );
    // "That wasn't me" for one that is over already.
    let not = json!({"step": "not_me", "session": openings[0]["session"]});
    let said = him.post("/sessions", not).await.json();
    assert_eq!(
        of(&said["openings"][0]),
        (json!("password"), json!("not_me"), json!(false))
    );

    // A way it ended that this version doesn't know is still an end; one that can't be read hides nothing in silence.
    let line = json!({"session": "s_1", "opened": "2026-12-29T00:00:00Z", "ended": "2026-12-29T00:01:00Z", "how": "moonstruck", "said": null, "name": "PC\u{202e}", "from": null, "new": true, "device": "MARKER"});
    door.set(json!({"falsely": {"sessions": {"openings": [line]}}}));
    let told = him.post("/sessions", list.clone()).await;
    assert_eq!(told.json()["openings"][0]["how"], "over");
    assert_eq!(told.json()["openings"][0]["name"], "PC");
    assert!(!told.text.contains("MARKER"));
    door.set(json!({"falsely": {"sessions": {"openings": [{"session": "s_1"}]}}}));
    let said = him.post("/sessions", list.clone()).await;
    assert_eq!(code(&said), (503, "door_failed".into()));
    // What had no room is a number of its own, also when no opening is left to show; and one that is no number hides nothing.
    for (dropped, want) in [
        (json!(12), Some(12)),
        (json!("12"), None),
        (json!(-1), None),
    ] {
        door.set(json!({"falsely": {"sessions": {"openings": [], "openings_dropped": dropped}}}));
        let said = him.post("/sessions", list.clone()).await;
        match want {
            Some(n) => assert_eq!(said.json()["openings_dropped"], n),
            None => assert_eq!(code(&said), (503, "door_failed".into())),
        }
    }
    // Without that number nobody knows whether some are missing, and without the openings it says that some are.
    for half in [
        json!({"openings_dropped": null}),
        json!({"openings": null, "openings_dropped": 3}),
    ] {
        door.set(json!({"falsely": {"sessions": half}}));
        let said = him.post("/sessions", list.clone()).await;
        assert_eq!(code(&said), (503, "door_failed".into()), "{half}");
    }
    // An older door has none of it.
    door.set(json!({"falsely": null, "seenNames": false}));
    let all = him.post("/sessions", list).await.json();
    assert_eq!(all.as_object().unwrap().len(), 1, "{all}");
    door.set(json!({"password": WORD}));
    let third = opened(him.at).await;
    let said = third.post("/password", json!({"step": "remove"})).await;
    assert_eq!(code(&said), (403, "need_passkey".into()));
}

/// Where her door takes the password in the passkey's stead: said with an unlock and without one, never whether one is set.
#[tokio::test]
async fn what_the_door_takes_a_typed_password_for() {
    let (_data, door, him) = tab().await;
    let new = stranger(him.at);
    let ask = json!({"step": "does"});
    // An older door doesn't know the question.
    assert_eq!(
        new.post("/password", ask.clone()).await.json(),
        json!({"does": null})
    );
    door.set(json!({"does": []}));
    assert_eq!(
        new.post("/password", ask.clone()).await.json(),
        json!({"does": []}),
        "a new door that can do nothing of it just now"
    );
    door.set(json!({"does": null}));
    assert!(him.get("/status").await.json()["password"]
        .get("does")
        .is_none());
    // A word this version doesn't know is left out, and hides none of the others.
    door.set(json!({"does": ["diary", "moonwalk", "sessions", 7]}));
    let mut said = vec![];
    for password in [Value::Null, json!(WORD)] {
        door.set(json!({"password": password}));
        said.push(new.post("/password", ask.clone()).await.text);
    }
    assert_eq!(said[0], r#"{"does":["diary","sessions"]}"#);
    assert_eq!(said[0], said[1], "whether one is set is not said");
    let state = him.get("/status").await.json();
    assert_eq!(
        state["password"],
        json!({"set": true, "does": ["diary", "sessions"], "recovery": false})
    );
    // Asked with anything beside it, it reaches no door.
    let before = door.heard().len();
    let odd = json!({"step": "does", "password": WORD});
    assert_eq!(new.post("/password", odd).await.status, 400);
    assert_eq!(door.heard().len(), before);
}

/// Row 6: from a page that the password has opened, a new one needs the one of now, typed again; and that page closes with it.
#[tokio::test]
async fn changing_it_without_a_passkey_needs_the_old_one() {
    let (data, door, him) = tab().await;
    noevias(data.path());
    door.set(json!({"password": WORD}));
    let there = opened(him.at).await;
    let next = "seven slow lemon boats";
    let with = |old: &str| json!({"step": "set", "password": next, "old": old});
    // An older door, and one that doesn't do this: as ever.
    for does in [Value::Null, json!(["diary"])] {
        door.set(json!({"does": does}));
        let said = there.post("/password", with(WORD)).await;
        assert_eq!(code(&said), (403, "need_passkey".into()));
    }
    door.set(json!({"does": ["change"]}));
    let without = there.post("/password", set(next)).await;
    assert_eq!(code(&without), (403, "need_passkey".into()));
    assert!(
        heard(&door, "set").is_empty(),
        "her door isn't even asked for what it can't do"
    );
    let wrong = there.post("/password", with("not the one of now")).await;
    assert_eq!(code(&wrong), (403, "wrong".into()));
    let noevias = json!({"step": "set", "password": NOEVIAS, "old": WORD});
    assert_eq!(code(&there.post("/password", noevias).await).0, 422);
    let done = there.post("/password", with(WORD)).await;
    assert_eq!(done.json(), json!({"set": true}), "{}", done.text);
    assert_eq!(
        there.get("/status").await.json(),
        json!({"unlocked": false})
    );
    let heard = heard(&door, "set");
    let last = heard.last().unwrap();
    assert_eq!(
        (&last["old"], &last["password"]),
        (&json!(WORD), &json!(next))
    );
}

/// The recovery code opens her as the password does, also when nothing else of it is to be had.
#[tokio::test]
async fn the_recovery_code_opens_her() {
    let (_data, door, him) = tab().await;
    let by = |code: &str| {
        let mut body = open(WORD);
        let o = body.as_object_mut().unwrap();
        o.remove("password");
        o.insert("recovery".into(), json!(code));
        body
    };
    door.set(json!({"does": [], "recovery": "4K7M-PQ2R-MADE-0000"}));
    let new = stranger(him.at);
    let wrong = new.post("/password", by("4K7M-PQ2R-MADE-0001")).await;
    assert_eq!(code(&wrong), (403, "wrong".into()));
    let said = new.post("/password", by("4k7m pq2r made oooo")).await;
    assert_eq!(
        (said.status, said.cookies().len()),
        (200, 2),
        "{}",
        said.text
    );
    // One way at a time.
    let mut both = by("4K7M-PQ2R-MADE-0000");
    both["password"] = json!(WORD);
    assert_eq!(new.post("/password", both).await.status, 400);
}

/// The way back when it is forgotten: the code opens her, and typed again it sets a new password; not without a good unlock.
#[tokio::test]
async fn with_the_recovery_code_he_sets_a_new_one() {
    let (data, door, him) = tab().await;
    noevias(data.path());
    let recovery = "4K7M-PQ2R-MADE-0000";
    door.set(json!({"password": WORD, "does": [], "recovery": recovery}));
    let next = "seven slow lemon boats";
    let with = |code: &str| json!({"step": "set", "password": next, "recovery": code});
    // Somebody with only his session learns nothing here, whatever they type.
    let new = stranger(him.at);
    assert_eq!(new.post("/password", with(recovery)).await.status, 423);
    let there = opened(him.at).await;
    // An older door knows no code, so it gets none.
    door.set(json!({"does": null}));
    let older = there.post("/password", with(recovery)).await;
    assert_eq!(code(&older), (403, "need_passkey".into()));
    assert!(heard(&door, "set").is_empty());
    door.set(json!({"does": []}));
    let wrong = there.post("/password", with("4K7M-PQ2R-MADE-0001")).await;
    assert_eq!(code(&wrong), (403, "wrong".into()));
    let mut both = with(recovery);
    both["old"] = json!(WORD);
    assert_eq!(there.post("/password", both).await.status, 400);
    let done = there.post("/password", with(recovery)).await;
    assert_eq!(done.json(), json!({"set": true}), "{}", done.text);
    let mut body = open(next);
    body["device"] = json!("d_madeUpDevice0000000003");
    assert_eq!(new.post("/password", body).await.status, 200);
}

/// A new code with one touch for exactly that, or with the old one; never with the password. It is said once.
#[tokio::test]
async fn a_recovery_code_is_made_with_a_touch_or_with_the_old_one() {
    let (_data, door, him) = tab().await;
    door.set(json!({"password": WORD, "does": []}));
    let begin = json!({"step": "code_begin"});
    let there = opened(him.at).await;
    let said = there.post("/password", begin.clone()).await;
    assert_eq!(code(&said), (403, "need_passkey".into()));
    let asked = him.post("/password", begin.clone()).await.json();
    let with = |asked: &Value| json!({"step": "code", "challenge_id": asked["challenge_id"], "credential": door.touch(asked)});
    let made = him.post("/password", with(&asked)).await;
    assert_eq!(made.status, 200, "{}", made.text);
    let first = made.json()["code"].as_str().unwrap().to_owned();
    assert_eq!(made.json().as_object().unwrap().len(), 1);
    assert!(made
        .headers
        .iter()
        .any(|(k, v)| k == "cache-control" && v.contains("no-store")));
    // A touch that was for something else.
    let unlock = him.post("/unlock", json!({"step": "begin"})).await.json();
    assert_ne!(him.post("/password", with(&unlock)).await.status, 200);
    // The old one replaces itself, from a page that isn't open too, and is good for nothing then.
    let new = stranger(him.at);
    let by = |code: &str| json!({"step": "code", "recovery": code});
    let second = new.post("/password", by(&first)).await.json()["code"].clone();
    assert!(second.is_string() && second != json!(first));
    assert_eq!(
        code(&new.post("/password", by(&first)).await),
        (403, "wrong".into())
    );
    // Not a code: nobody writes that down.
    door.set(json!({"falsely": {"recovery": {"code": "<b>none</b>"}}}));
    let odd = new.post("/password", by(second.as_str().unwrap())).await;
    assert_eq!(code(&odd), (503, "door_failed".into()));
    assert!(!odd.text.contains("none"));
}

/// What is typed is taken from every page of the app's own, however its browser says so, and from no other.
#[tokio::test]
async fn what_is_typed_comes_from_the_apps_own_page() {
    let (data, door, him) = tab().await;
    door.set(json!({"password": WORD}));
    let new = stranger(him.at);
    let body = open(WORD).to_string();
    let same = ("sec-fetch-site", "same-origin");
    for (what, more, good) in [
        (
            "a browser that says both",
            vec![("origin", OURS), same],
            true,
        ),
        (
            "one that only names the origin",
            vec![("origin", OURS)],
            true,
        ),
        ("one that only says same-origin", vec![same], true),
        ("one that says neither", vec![], false),
        (
            "another site",
            vec![("origin", "https://elsewhere.example")],
            false,
        ),
        ("a page without an address", vec![("origin", "null")], false),
        (
            "a neighbour",
            vec![("origin", OURS), ("sec-fetch-site", "same-site")],
            false,
        ),
    ] {
        let mut headers = vec![("cookie", new.cookie.as_str()), ("x-csrf-token", "csrf")];
        headers.extend(more);
        let before = heard(&door, "open").len();
        let said = call(him.at, "POST", "/api/novie-tab/password", &headers, &body).await;
        assert_eq!(said.status == 200, good, "{what}: {}", said.text);
        assert_eq!(
            heard(&door, "open").len() - before,
            usize::from(good),
            "{what}"
        );
    }
    // A server that nobody has told its address: its page is the one at the address it is asked at.
    let mut env = environment(data.path(), Some(&door));
    env.remove("PUBLIC_ORIGIN");
    let at = front_of(env).await;
    let (here, other) = ("https://front.test", "https://203.0.113.5:8021");
    for (origin, good) in [(here, true), (other, false)] {
        let headers = [
            ("cookie", new.cookie.as_str()),
            ("x-csrf-token", "csrf"),
            ("origin", origin),
        ];
        let said = call(at, "POST", "/api/novie-tab/password", &headers, &body).await;
        assert_eq!(
            said.status,
            if good { 200 } else { 400 },
            "{origin}: {}",
            said.text
        );
        // For her question the same. This browser hasn't unlocked her, and only a page of the app's own hears that.
        let yes = json!({"step": "answer", "run": "r_1", "request": "a_1", "generation": 1, "choice": "once", "password": WORD});
        let yes = yes.to_string();
        let said = call(at, "POST", "/api/novie-tab/approval", &headers, &yes).await;
        assert_eq!(said.status == 423, good, "{origin}: {}", said.text);
    }
}

/// Who typed it goes along as a hash, only behind a trusted proxy and only to a door that takes it.
#[tokio::test]
async fn the_door_hears_who_typed_it_and_no_address() {
    let (data, door, him) = tab().await;
    door.set(json!({"password": WORD}));
    let mut env = environment(data.path(), Some(&door));
    env.insert("TRUST_PROXY", "true".into());
    let at = front_of(env).await;
    let new = stranger(at);
    let from = |address: &'static str| {
        let headers = [
            ("cookie", new.cookie.clone()),
            ("origin", OURS.to_owned()),
            ("x-csrf-token", "csrf".to_owned()),
            ("x-forwarded-for", address.to_owned()),
        ];
        async move {
            let headers: Vec<(&str, &str)> =
                headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
            let body = open(WORD).to_string();
            call(at, "POST", "/api/novie-tab/password", &headers, &body).await
        }
    };
    let last = || heard(&door, "open").last().unwrap().clone();
    // An older door would refuse the whole request for it.
    assert_eq!(from("198.51.100.7").await.status, 200);
    assert!(last().get("sender").is_none());
    door.set(json!({"does": []}));
    assert_eq!(from("198.51.100.7").await.status, 200);
    let one = last()["sender"].as_str().unwrap().to_owned();
    assert!(
        one.len() == 43 && !last().to_string().contains("198.51"),
        "{one}"
    );
    from("198.51.100.8").await;
    assert_ne!(last()["sender"], json!(one));
    from("198.51.100.7").await;
    assert_eq!(last()["sender"], json!(one));
    // Without a trusted proxy everybody would be the same one: then nobody is named.
    assert_eq!(
        stranger(him.at).post("/password", open(WORD)).await.status,
        200
    );
    assert!(last().get("sender").is_none());
}

/// A password is taken where it travels unreadable, and nowhere else: then it doesn't reach the door either.
#[tokio::test]
async fn a_password_needs_https_or_this_very_computer() {
    let (data, door, _him) = tab().await;
    door.set(json!({"password": WORD}));
    let body = open(WORD).to_string();
    let same = ("sec-fetch-site", "same-origin");
    let (http, https) = (
        ("x-forwarded-proto", "http"),
        ("x-forwarded-proto", "https"),
    );
    let (taken, unread, unknown) = ((200, ""), (403, "need_https"), (403, "invalid CSRF token"));
    let cases = [
        ("https://app.example", vec![], taken),
        // A proxy in between that says http doesn't lock out a page that came over https.
        ("https://app.example", vec![http], taken),
        ("http://localhost:8021", vec![same], taken),
        ("http://127.0.0.1:8021", vec![same], taken),
        ("http://[::1]:8021", vec![same], taken),
        ("http://192.0.2.10:8021", vec![], unread),
        // Nor does one that says https let in a page that didn't.
        ("http://192.0.2.10:8021", vec![https], unread),
        ("http://localhost.example", vec![], unread),
        // No page's address: a browser that says from where. One that says neither doesn't get past the app's own gate.
        ("", vec![same], taken),
        ("", vec![https], unknown),
        ("", vec![], unknown),
    ];
    for (origin, more, (status, why)) in cases {
        for trusts in ["true", "false"] {
            let mut env = environment(data.path(), Some(&door));
            env.insert(
                "PUBLIC_ORIGIN",
                if origin.is_empty() { OURS } else { origin }.into(),
            );
            env.insert("TRUST_PROXY", trusts.into());
            let at = front_of(env).await;
            let mut cookie = stranger(at).cookie;
            if origin.starts_with("https://") {
                // An install that is https has the sign-in under the host-locked names.
                cookie = cookie.replace("cowork_", "__Host-noevia_");
            }
            let mut headers = vec![("cookie", cookie.as_str()), ("x-csrf-token", "csrf")];
            headers.extend(more.iter().copied());
            if !origin.is_empty() {
                headers.push(("origin", origin));
            }
            let before = heard(&door, "open").len();
            let said = call(at, "POST", "/api/novie-tab/password", &headers, &body).await;
            let what = format!("{origin} {more:?} {trusts}: {}", said.text);
            assert_eq!(said.status, status, "{what}");
            assert!(
                said.text.contains(why) && !said.text.contains("kettles"),
                "{what}"
            );
            assert_eq!(said.cookies().is_empty(), status != 200, "{what}");
            let reached = heard(&door, "open").len() - before;
            assert_eq!(reached, usize::from(status == 200), "{what}");
            // Without a password nothing changes: whether the door knows them, taking it away.
            let can = json!({"step": "can"}).to_string();
            let said = call(at, "POST", "/api/novie-tab/password", &headers, &can).await;
            assert_eq!(
                said.status,
                if why == unknown.1 { 403 } else { 200 },
                "{what}"
            );
        }
    }
}

/// What is not in the format doesn't reach the door, and nobody from elsewhere gets here.
#[tokio::test]
async fn nothing_else_gets_through() {
    let (_data, door, him) = tab().await;
    let before = door.heard().len();
    let long = "x".repeat(7000);
    for (path, body, want) in [
        (
            "/password",
            json!({"step": "open", "password": WORD, "device": "d_madeUpDevice0000000001", "name": "x", "from": "at home"}),
            400,
        ),
        (
            "/password",
            json!({"step": "open", "password": WORD, "name": "x"}),
            400,
        ),
        (
            "/password",
            json!({"step": "open", "password": WORD, "device": "short", "name": "x"}),
            400,
        ),
        (
            "/password",
            json!({"step": "open", "password": "", "device": "d_madeUpDevice0000000001", "name": "x"}),
            400,
        ),
        (
            "/password",
            json!({"step": "open", "password": 7, "device": "d_madeUpDevice0000000001", "name": "x"}),
            400,
        ),
        ("/password", json!({"step": "set"}), 400),
        (
            "/password",
            json!({"step": "set", "password": WORD, "device": "d_madeUpDevice0000000001"}),
            400,
        ),
        (
            "/password",
            json!({"step": "remove", "password": WORD}),
            400,
        ),
        ("/password", json!({"step": "can", "password": WORD}), 400),
        ("/password", json!({"password": WORD}), 400),
        ("/password", json!({"step": "set", "password": long}), 413),
        ("/sessions", json!({}), 400),
        ("/sessions", json!({"step": "close"}), 400),
        ("/sessions", json!({"step": "list", "session": "s_1"}), 400),
        (
            "/sessions",
            json!({"step": "close", "session": "no id!"}),
            400,
        ),
    ] {
        let said = him.post(path, body.clone()).await;
        assert_eq!(said.status, want, "{path} {}", body["step"]);
        assert!(!said.text.contains("kettles"), "{}", said.text);
    }
    assert_eq!(door.heard().len(), before);
    // In the address it means nothing.
    let said = him.get("/password?step=open&password=MARKERword").await;
    assert_eq!(said.status, 404);
    assert!(!said.text.contains(MARKER));
    for headers in [
        vec![
            ("cookie", him.cookie.as_str()),
            ("origin", "https://elsewhere.example"),
            ("x-csrf-token", "csrf"),
        ],
        vec![("cookie", him.cookie.as_str()), ("origin", OURS)],
        vec![
            ("cookie", OTHER_ADMIN),
            ("origin", OURS),
            ("x-csrf-token", "csrf"),
            ("sec-fetch-site", "same-origin"),
        ],
    ] {
        let body = open(WORD).to_string();
        let said = call(him.at, "POST", "/api/novie-tab/password", &headers, &body).await;
        assert_ne!(said.status, 200);
        assert!(!said.text.contains("kettles") && said.cookies().is_empty());
    }
    assert_eq!(door.heard().len(), before);
}

#[tokio::test]
async fn an_older_door_offers_no_password_and_a_false_one_is_not_believed() {
    let (_data, door, him) = tab().await;
    door.set(json!({"older": "password"}));
    let state = him.get("/status").await.json();
    assert!(state["unlocked"] == true && state.get("keys").is_some());
    for field in ["password", "with", "signins"] {
        assert!(state.get(field).is_none(), "{state}");
    }
    let new = stranger(him.at);
    let can = json!({"step": "can"});
    assert_eq!(
        new.post("/password", can.clone()).await.json(),
        json!({"can": false})
    );
    assert_eq!(
        code(&him.post("/password", set(WORD)).await),
        (400, "bad_request".into())
    );
    // A door that isn't there has said nothing about it.
    door.set(json!({"older": null, "fail": "away"}));
    assert_eq!(
        code(&new.post("/password", can).await),
        (503, "away".into())
    );
    door.set(json!({"fail": null, "falsely": {"password": {"set": false}}}));
    assert_eq!(
        code(&him.post("/password", set(WORD)).await),
        (503, "door_failed".into()),
        "not set is not set"
    );
    door.set(json!({"password": WORD, "falsely": {"unlocked": {"with": "passkey"}}}));
    let said = new.post("/password", open(WORD)).await;
    assert_eq!(code(&said), (503, "door_failed".into()));
    assert!(said.cookies().is_empty());
}

/// What this server prints is the kind of request and one word, whatever became of it. Run as a program of its own, so
/// that everything it says can be read.
#[tokio::test]
async fn the_password_is_in_no_log_no_error_no_file_and_no_argument() {
    if std::env::var_os("NOVIE_PASSWORD_INNER").is_none() {
        let me = std::env::current_exe().unwrap();
        let name = "the_password_is_in_no_log_no_error_no_file_and_no_argument";
        let out = Command::new(me)
            .args([name, "--nocapture", "--test-threads=1"])
            .env("NOVIE_PASSWORD_INNER", "1")
            .output()
            .unwrap();
        let all = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.status.success(), "{all}");
        for word in [
            "password ok",
            "password wrong",
            "password weak",
            "sessions ok",
        ] {
            assert!(
                all.contains(&format!("[novie-tab] {word} ms=")),
                "{word}: {all}"
            );
        }
        assert!(!all.contains(MARKER) && !all.contains("Firefox"), "{all}");
        return;
    }
    let (data, door, him) = tab().await;
    let new = stranger(him.at);
    let word = format!("{MARKER} and more words");
    let wrong = new.post("/password", open(&word)).await;
    let done = him.post("/password", set(&word)).await;
    let weak = him
        .post("/password", set(&format!("{MARKER} ").repeat(40)))
        .await;
    let odd = him
        .post_text(
            "/password",
            &format!("{{\"step\":\"set\",\"password\":\"{word}"),
        )
        .await;
    let good = new.post("/password", open(&word)).await;
    him.post("/sessions", json!({"step": "list"})).await;
    assert_eq!(
        (done.status, weak.status, good.status, odd.status),
        (200, 422, 200, 400)
    );
    for said in [&wrong, &done, &weak, &odd, &good] {
        assert!(!said.text.contains(MARKER), "{}", said.text);
        assert!(!said.headers.iter().any(|(_, v)| v.contains(MARKER)));
    }
    let args = std::fs::read_to_string(door.dir.path().join("args")).unwrap();
    assert!(!args.contains(MARKER));
    let mut left = vec![data.path().to_path_buf()];
    while let Some(at) = left.pop() {
        if at.is_dir() {
            left.extend(std::fs::read_dir(at).unwrap().map(|e| e.unwrap().path()));
        } else {
            let bytes = std::fs::read(&at).unwrap();
            let there = bytes.windows(MARKER.len()).any(|w| w == MARKER.as_bytes());
            assert!(!there, "{}", at.display());
        }
    }
}
