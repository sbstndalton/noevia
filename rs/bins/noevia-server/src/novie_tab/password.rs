//! A password for her page, his way in where no passkey works, and the list of what is open
//! (`POST /api/novie-tab/password` and `/sessions`; docs/novie-tab.md, "A password for her page").
//!
//! - The password goes from the page's request into one line to her door and nowhere else. [`Secret`] has neither `Debug`
//!   nor `Serialize`, and what held it here is wiped: the body, the text, the line. It is in no address, header, answer,
//!   file or log.
//! - It is taken only from a page that came over https, or from this very computer. Any other request with one ends here,
//!   before the door.
//! - Her door keeps it, counts the tries, sets the pauses and decides what a session may do. This side adds no second
//!   count and passes on what the door says.
//! - A typed password or recovery code is taken only from a page that says it is the app's own: no touch binds it to our
//!   address, as a passkey's does. Who typed it goes along as a hash, so that the door can slow a stranger down alone.
//! - The one thing the door can't know is his Noevia password. Setting that one is refused here, only after the door has
//!   said that the unlock is a passkey's, and only as often as a sign-in may be tried.

use super::door::{self, Ask, Code, Does, Event, Id, Purpose, Weakness, With, Words};
use super::{bad_request, body_of, challenge, need, ok, only, place, put_cookie, sender};
use super::{Credentials, Him, Pass, Refusal};
use super::{Reply, Settings};
use crate::serve::Conn;
use crate::{identity, reply, App};
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{header::HOST, request::Parts, HeaderMap, StatusCode};
use http_body_util::BodyExt;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::{json, Value};
use server_auth::Creds;
use std::sync::Arc;
use zeroize::{Zeroize, Zeroizing};

/// Two passwords of 200 letters of any kind, a device's id and its name.
const BODY: usize = 6 * 1024;
/// More new devices at once than anybody has.
const NAMES: usize = 50;
/// The door ends a session that the password has opened after four hours.
const LONGEST_S: i64 = 4 * 3600;
/// An unlock no door gives out. A door that knows sessions says that it isn't good; an older one doesn't know the
/// question.
const NOBODYS: &str = "p_0000000000000000000000000000000000000000";

/// His password, on its way. Wiped when it goes.
pub(super) struct Secret(pub(super) Zeroizing<String>);

impl Secret {
    /// Out of the request's own bytes. A parser would keep a copy of its own of anything with a `\` in it.
    pub(super) fn read(raw: &RawValue) -> Option<Self> {
        let inside = raw.get().strip_prefix('"')?.strip_suffix('"')?;
        // Never longer than how it was written, so it doesn't move while it is filled.
        let mut text = Zeroizing::new(String::with_capacity(inside.len()));
        let mut rest = inside.chars();
        while let Some(c) = rest.next() {
            text.push(match c {
                '\\' => match rest.next()? {
                    c @ ('"' | '\\' | '/') => c,
                    'b' => '\u{8}',
                    'f' => '\u{c}',
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    'u' => {
                        let four = (0..4).try_fold(0, |n, _| {
                            Some(n * 16 + rest.next().and_then(|d| d.to_digit(16))?)
                        });
                        char::from_u32(four?)?
                    }
                    _ => return None,
                },
                c => c,
            });
        }
        (!text.is_empty()).then_some(Secret(text))
    }
}

/// The id a browser made for itself, so that the door knows a new device from one it has seen. It opens nothing.
#[derive(Clone, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
struct Device(String);

impl TryFrom<String> for Device {
    type Error = &'static str;
    fn try_from(v: String) -> Result<Self, Self::Error> {
        let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
        let good = (16..=64).contains(&v.len()) && v.bytes().all(plain);
        good.then_some(Device(v)).ok_or("not a device")
    }
}

impl From<Device> for String {
    fn from(v: Device) -> String {
        v.0
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Step {
    /// Whether her door has this at all.
    Can,
    /// Where her door takes it in the passkey's stead, asked before he is in.
    Does,
    Open,
    Set,
    Remove,
    /// A new recovery code: one touch for exactly that, then the code, said once. Or with the old one.
    CodeBegin,
    Code,
}

/// Read as one flat thing: a tagged one is kept by the parser in between, and so would the password be.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Said<'a> {
    step: Step,
    #[serde(borrow, default)]
    password: Option<&'a RawValue>,
    /// The password of now, where one is changed without a passkey.
    #[serde(borrow, default)]
    old: Option<&'a RawValue>,
    /// The recovery code. It opens her as the password does.
    #[serde(borrow, default)]
    recovery: Option<&'a RawValue>,
    device: Option<Device>,
    name: Option<String>,
    challenge_id: Option<Id>,
    credential: Option<Credentials>,
}

/// The body, in one place from the start, wiped afterwards. Where a piece is nobody else's, it is wiped too.
pub(super) async fn bytes_of(mut body: Body, most: usize) -> Result<Zeroizing<Vec<u8>>, Refusal> {
    let mut all = Zeroizing::new(Vec::with_capacity(most));
    while let Some(frame) = body.frame().await {
        let Ok(data) = frame.map_err(|_| bad_request())?.into_data() else {
            continue;
        };
        if all.len() + data.len() > most {
            return Err(Refusal::code(Code::TooLarge));
        }
        all.extend_from_slice(&data);
        if let Ok(mut piece) = data.try_into_mut() {
            piece.zeroize();
        }
    }
    Ok(all)
}

pub async fn serve(
    app: &Arc<App>,
    settings: &Settings,
    him: &Him,
    creds: &Creds,
    pass: Option<Pass>,
    parts: &Parts,
    body: Body,
) -> Reply {
    let bytes = bytes_of(body, BODY).await?;
    // serde's own message can quote the input, so it goes no further than here.
    let said: Said = serde_json::from_slice(&bytes).map_err(|_| bad_request())?;
    let read = |raw: Option<&RawValue>| match raw {
        Some(raw) => Secret::read(raw).map(Some).ok_or_else(bad_request),
        None => Ok(None),
    };
    let (password, old, recovery) = (read(said.password)?, read(said.old)?, read(said.recovery)?);
    let (step, device, name) = (said.step, said.device, said.name);
    let touch = match (said.challenge_id, said.credential) {
        (Some(challenge_id), Some(credential)) => Some((challenge_id, credential)),
        (None, None) => None,
        _ => return Err(bad_request()),
    };
    drop(bytes);
    let typed = password.is_some() || old.is_some() || recovery.is_some();
    if typed {
        may_type(app, creds, &parts.headers).await?;
    }
    // The touch belongs to a new code and to nothing else here.
    if touch.is_some() && !matches!(step, Step::Code) {
        return Err(bad_request());
    }
    match (step, password, old, recovery, device, name) {
        (Step::CodeBegin, None, None, None, None, None) => {
            let _place = place(&settings.shorts).await?;
            let ask = Ask::new(
                "password",
                json!({"step": "code_begin", "pass": need(pass)?.secret()}),
            );
            let event = only(door::once(settings, ask).await?)?;
            challenge(app, event, Purpose::Recovery).await
        }
        (Step::Code, None, None, old, None, None) => {
            let ask = match (touch, old) {
                (Some((challenge_id, credential)), None) => Some(Ask::new(
                    "password",
                    json!({"step": "code", "pass": need(pass)?.secret(), "challenge_id": challenge_id, "credential": credential.0}),
                )),
                (None, Some(old)) => {
                    let sender = sender_of(app, settings, parts).await;
                    let mut fields = json!({"step": "code"});
                    if let Some(o) = fields.as_object_mut() {
                        o.extend(sender.map(|v| ("sender".into(), json!(v))));
                    }
                    Ask::with_secrets("password", fields, &[("recovery", &old.0)])
                }
                _ => return Err(bad_request()),
            };
            let _place = place(&settings.shorts).await?;
            match only(door::once(settings, ask.ok_or(Refusal::Odd)?).await?)? {
                Event::Recovery { code } => ok(json!({"code": code})),
                _ => Err(Refusal::Odd),
            }
        }
        (Step::Can, None, None, None, None, None) => can(settings).await,
        (Step::Does, None, None, None, None, None) => ok(json!({"does": does(settings).await?})),
        (Step::Open, password, None, recovery, Some(device), Some(name)) => {
            let secret = match (password, recovery) {
                (Some(secret), None) => ("password", secret),
                (None, Some(secret)) => ("recovery", secret),
                _ => return Err(bad_request()),
            };
            let from = place_of(&parts.headers);
            let sender = sender_of(app, settings, parts).await;
            open(settings, him, secret, device, name, from, sender).await
        }
        (Step::Set, Some(secret), old, recovery, None, None) => {
            let pass = need(pass)?;
            let proof = match (old, recovery) {
                (Some(old), None) => Some(("old", old)),
                (None, Some(code)) => Some(("recovery", code)),
                (None, None) => None,
                _ => return Err(bad_request()),
            };
            let sender = match proof {
                Some(_) => sender_of(app, settings, parts).await,
                None => None,
            };
            set(app, settings, pass, secret, proof, sender).await
        }
        (Step::Remove, None, None, None, None, None) => {
            let fields = json!({"step": "remove", "pass": need(pass)?.secret()});
            has(settings, Ask::new("password", fields), false).await
        }
        _ => Err(bad_request()),
    }
}

/// Before he is in, the door says nothing about a password, only whether it knows the question.
async fn can(settings: &Settings) -> Reply {
    let _place = place(&settings.shorts).await?;
    let ask = Ask::new("sessions", json!({"pass": NOBODYS}));
    match door::once(settings, ask).await {
        Err(Refusal::Door {
            code: Code::Locked, ..
        }) => ok(json!({"can": true})),
        Err(Refusal::Door {
            code: Code::BadRequest,
            ..
        }) => ok(json!({"can": false})),
        Err(why) => Err(why),
        Ok(_) => Err(Refusal::Odd),
    }
}

/// Null: an older door, which doesn't know the question. A new one can do nothing of it just now and still knows the
/// recovery code, so an empty list is something else.
async fn does(settings: &Settings) -> Result<Option<Vec<Does>>, Refusal> {
    let _place = place(&settings.shorts).await?;
    let ask = Ask::new("password", json!({"step": "does"}));
    match door::once(settings, ask).await {
        Err(Refusal::Door {
            code: Code::BadRequest,
            ..
        }) => {
            settings.knows.has_said(false);
            Ok(None)
        }
        Err(why) => Err(why),
        Ok(events) => match only(events)? {
            Event::Password {
                set: None,
                does: Some(does),
            } => {
                settings.knows.has_said(true);
                Ok(Some(does))
            }
            _ => Err(Refusal::Odd),
        },
    }
}

/// Whether something typed may be taken from this page at all: it is the app's own, and what is typed there travels
/// unreadable. Asked before anything goes to the door.
pub(super) async fn may_type(
    app: &Arc<App>,
    creds: &Creds,
    headers: &HeaderMap,
) -> Result<(), Refusal> {
    if !typed_here(app, creds, headers).await {
        return Err(bad_request());
    }
    if !identity::IdentityLayer::typed_unread(creds) {
        return Err(Refusal::code(Code::NeedHttps));
    }
    Ok(())
}

/// Whether it was typed on a page of the app's own. When nobody can say, it wasn't.
async fn typed_here(app: &Arc<App>, creds: &Creds, headers: &HeaderMap) -> bool {
    let (layer, creds) = (Arc::clone(&app.identity), creds.clone());
    let host = headers.get(HOST).and_then(|v| v.to_str().ok());
    let host = host.map(str::to_owned);
    let asked =
        tokio::task::spawn_blocking(move || layer.typed_here_blocking(&creds, host.as_deref()));
    matches!(asked.await, Ok(Ok(true)))
}

/// Who typed it, for a door that takes that. Asked first when nobody has asked since the start: an older door refuses
/// the whole request for a field it doesn't know.
pub(super) async fn sender_of(app: &App, settings: &Settings, parts: &Parts) -> Option<String> {
    let ConnectInfo(conn) = parts.extensions.get::<ConnectInfo<Conn>>()?;
    let sender = sender::of(app.config.trust_proxy, conn.peer.ip(), &parts.headers)?;
    if !settings.knows.it() {
        does(settings).await.ok()?;
    }
    settings.knows.it().then_some(sender)
}

async fn open(
    settings: &Settings,
    him: &Him,
    (kind, secret): (&'static str, Secret),
    device: Device,
    name: String,
    from: Option<String>,
    sender: Option<String>,
) -> Reply {
    let name = String::from(Words::<60>::from(name));
    if name.trim().is_empty() {
        return Err(bad_request());
    }
    let mut fields = json!({"step": "open", "device": device, "name": name});
    if let Some(o) = fields.as_object_mut() {
        o.extend(from.map(|v| ("from".into(), json!(v))));
        o.extend(sender.map(|v| ("sender".into(), json!(v))));
    }
    let ask = Ask::with_secrets("password", fields, &[(kind, &secret.0)]).ok_or(Refusal::Odd)?;
    drop(secret);
    let _place = place(&settings.shorts).await?;
    let Event::Unlocked {
        pass,
        until,
        with: Some(With::Password),
    } = only(door::once(settings, ask).await?)?
    else {
        return Err(Refusal::Odd);
    };
    let age = until.seconds_from(identity::now_ms()).clamp(0, LONGEST_S);
    let told = json!({"until": until, "with": With::Password});
    let mut res = reply::json(StatusCode::OK, &told, true);
    put_cookie(&mut res, Some((him, &pass, age)));
    Ok(res)
}

async fn set(
    app: &Arc<App>,
    settings: &Settings,
    pass: Pass,
    secret: Secret,
    proof: Option<(&'static str, Secret)>,
    sender: Option<String>,
) -> Reply {
    // Somebody who has only his session could make an unlock up, and learn here what his Noevia password is not. So the
    // door says first whether this one is good and a passkey's.
    let state = {
        let _place = place(&settings.shorts).await?;
        let ask = Ask::new("status", json!({"pass": pass.secret()}));
        only(door::once(settings, ask).await?)?
    };
    match state {
        Event::State {
            unlocked: false, ..
        } => return Err(Refusal::code(Code::Locked)),
        Event::State {
            with: Some(With::Passkey),
            password: Some(_),
            ..
        } => {}
        // With the old one typed again, where her door takes that; with the recovery code at every door that knows it.
        Event::State {
            with: Some(With::Password),
            password: Some(has),
            ..
        } if match proof {
            Some(("old", _)) => has.does(Does::Change),
            Some(_) => has.knows_codes(),
            None => false,
        } => {}
        Event::State {
            with: Some(With::Password),
            ..
        } => return Err(Refusal::code(Code::NeedPasskey)),
        Event::State { .. } => return Err(bad_request()),
        _ => return Err(Refusal::Odd),
    }
    let (app, account) = (Arc::clone(app), settings.account.clone());
    let looked = tokio::task::spawn_blocking(move || {
        let now = identity::now_ms();
        let accounts = app.accounts.account(&app, now)?;
        let same = server_account::same_as_sign_in(&accounts, &account, &secret.0, now);
        Some((same.ok()?, secret))
    });
    // When nobody can say whether it is that one, it isn't set.
    let (same, secret) = looked.await.ok().flatten().ok_or(Refusal::Odd)?;
    match same {
        server_account::SameAsSignIn::No => {}
        server_account::SameAsSignIn::Yes => {
            return Err(Refusal::code(Code::WeakBy(Weakness::Noevia)))
        }
        server_account::SameAsSignIn::TooOften(seconds) => {
            return Err(Refusal::Door {
                code: Code::TooMany,
                retry_after: Some(seconds),
                run: None,
                left: None,
            })
        }
    }
    let mut fields = json!({"step": "set", "pass": pass.secret()});
    if let Some(o) = fields.as_object_mut() {
        o.extend(sender.map(|v| ("sender".into(), json!(v))));
    }
    let mut secrets = vec![("password", secret.0.as_str())];
    secrets.extend(
        proof
            .as_ref()
            .map(|(name, typed)| (*name, typed.0.as_str())),
    );
    let ask = Ask::with_secrets("password", fields, &secrets).ok_or(Refusal::Odd)?;
    drop(secrets);
    drop((secret, proof));
    has(settings, ask, true).await
}

/// Set or removed: only when the door says exactly that.
async fn has(settings: &Settings, ask: Ask, want: bool) -> Reply {
    let _place = place(&settings.shorts).await?;
    match only(door::once(settings, ask).await?)? {
        Event::Password { set: Some(set), .. } if set == want => ok(json!({"set": set})),
        _ => Err(Refusal::Odd),
    }
}

/// Where a request comes from, and only when it came through the tunnel, which leaves its marks: then the country it
/// names. Never that somebody is at home: behind a tunnel or a proxy a private address proves nothing, and a stranger who
/// reads as home would be worse than no word at all.
fn place_of(headers: &HeaderMap) -> Option<String> {
    if !headers.contains_key("cf-ray") && !headers.contains_key("cf-connecting-ip") {
        return None;
    }
    let country = headers.get("cf-ipcountry").and_then(|v| v.to_str().ok());
    let country =
        country.filter(|c| c.len() == 2 && c.bytes().all(|b| b.is_ascii_uppercase()) && *c != "XX");
    Some(country.map_or_else(|| "internet".into(), |c| format!("internet {c}")))
}

#[derive(Deserialize)]
#[serde(tag = "step", rename_all = "snake_case", deny_unknown_fields)]
enum Which {
    List {},
    Close {
        session: Id,
    },
    CloseAll {},
    /// Without names: every new device there is.
    Seen {
        #[serde(default, deserialize_with = "named")]
        sessions: Option<Vec<Id>>,
    },
    NotMe {
        session: Id,
    },
}

/// Names are there or not. A `null` is a mistake, not "all of them".
fn named<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Vec<Id>>, D::Error> {
    Vec::deserialize(d).map(Some)
}

/// What is open. Every step answers with the door's own list as it is then, and nothing is made up here.
pub async fn sessions(settings: &Settings, pass: Option<Pass>, body: Body) -> Reply {
    let which = body_of::<Which>(body).await?;
    let pass = need(pass)?;
    // To close something has places of its own, like Deny.
    let (lane, mut fields) = match which {
        Which::List {} => (&settings.shorts, json!({})),
        Which::Seen { sessions: None } => (&settings.shorts, json!({"step": "seen"})),
        Which::Seen {
            sessions: Some(names),
        } if (1..=NAMES).contains(&names.len()) => {
            (&settings.shorts, json!({"step": "seen", "sessions": names}))
        }
        Which::Seen { .. } => return Err(bad_request()),
        Which::CloseAll {} => (&settings.urgent, json!({"step": "close_all"})),
        Which::Close { session } => (
            &settings.urgent,
            json!({"step": "close", "session": session}),
        ),
        Which::NotMe { session } => (
            &settings.urgent,
            json!({"step": "not_me", "session": session}),
        ),
    };
    if let Value::Object(o) = &mut fields {
        o.insert("pass".into(), json!(pass.secret()));
    }
    let _place = place(lane).await?;
    match only(door::once(settings, Ask::new("sessions", fields)).await?)? {
        Event::Sessions {
            list,
            openings: Some(openings),
            openings_dropped: Some(dropped),
        } => ok(json!({"list": list, "openings": openings, "openings_dropped": dropped})),
        Event::Sessions {
            list,
            openings: None,
            openings_dropped: None,
        } => ok(json!({"list": list})),
        // One without the other: nobody knows then whether something is missing, and that isn't "nothing".
        _ => Err(Refusal::Odd),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn read(json: &str) -> Option<String> {
        let raw: &RawValue = serde_json::from_str(json).unwrap();
        Secret::read(raw).map(|s| s.0.to_string())
    }

    #[test]
    fn a_password_is_read_letter_by_letter() {
        for word in [
            "green kettles",
            "\"\\/ \t\n\r\u{8}\u{c}\u{1}",
            "\u{fc}ber \u{1f511} \u{65e5}\u{672c}",
            " spaces ",
        ] {
            assert_eq!(read(&json!(word).to_string()).as_deref(), Some(word));
        }
        assert_eq!(read(r#""\u00fc\/""#).as_deref(), Some("\u{fc}/"));
        for bad in [r#""""#, r#""\ud800""#, "7", "null", "{}", "[\"a\"]"] {
            assert_eq!(read(bad), None, "{bad}");
        }
    }

    #[test]
    fn it_stands_in_the_line_to_the_door_as_any_other_field() {
        for word in ["\"\\ \u{1} \u{fc}\u{1f511}", "plain"] {
            let ask = Ask::with_secrets(
                "password",
                json!({"step": "set", "pass": "p"}),
                &[("password", word)],
            )
            .unwrap();
            let want = json!({"v": 1, "id": ask.id, "do": "password", "step": "set", "pass": "p", "password": word});
            assert_eq!(ask.body(), want);
        }
    }

    #[test]
    fn where_it_comes_from_is_said_only_when_the_tunnel_says_it() {
        let at = |headers: &[(&'static str, &'static str)]| {
            let mut all = HeaderMap::new();
            for (k, v) in headers {
                all.insert(*k, v.parse().unwrap());
            }
            place_of(&all)
        };
        let ray = ("cf-ray", "1");
        assert_eq!(at(&[ray]).as_deref(), Some("internet"));
        assert_eq!(
            at(&[ray, ("cf-ipcountry", "DE")]).as_deref(),
            Some("internet DE")
        );
        for odd in ["XX", "T1", "de", "<b>"] {
            let said = at(&[ray, ("cf-ipcountry", odd)]);
            assert_eq!(said.as_deref(), Some("internet"), "{odd}");
        }
        // Without its marks nobody knows, whatever address or country somebody names.
        assert_eq!(at(&[]), None);
        let forged = ("x-forwarded-for", "127.0.0.1");
        assert_eq!(at(&[forged, ("cf-ipcountry", "DE")]), None);
    }
}
