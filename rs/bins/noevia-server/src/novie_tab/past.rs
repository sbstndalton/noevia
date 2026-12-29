//! What she did in an answer that is over (`/api/novie-tab/steps`, section 19 of the format): the kind of each step, one
//! line, and a short piece of what the tool said. Her door cuts and filters that piece; this module holds it to the limits
//! and passes on nothing the format doesn't name. All of it is foreign text and only ever text. Nothing here implements
//! `Debug`, and nothing is stored or logged.

use super::door::{self, Ask, Event, Id, Kind, Pass, Refusal, Words};
use super::{bad_request, need, ok, only, place, Reply, Settings};
use serde::{Deserialize, Serialize};
use serde_json::json;

pub const MOST_STEPS: usize = 200;
pub const MOST_LINES: usize = 12;
pub const MOST_SIGNS: usize = 1000;

#[derive(Serialize, Deserialize)]
pub struct Step {
    kind: Kind,
    title: Words<40>,
    #[serde(default)]
    detail: Option<Words<60>>,
    /// Null: nothing is shown of this one.
    #[serde(default)]
    output: Option<String>,
    /// There was more than this piece.
    #[serde(default)]
    more: bool,
    #[serde(default)]
    failed: bool,
}

/// Longer than agreed is no piece but a mistake: refused, not cut here, so that nobody takes this for the place where it is cut.
fn piece(said: &str) -> Result<Option<String>, Refusal> {
    if said.chars().count() > MOST_SIGNS || said.split('\n').count() > MOST_LINES {
        return Err(Refusal::Odd);
    }
    let plain = |c: char| {
        let hides = c.is_control() || door::is_invisible(c) || matches!(c, '\u{2028}' | '\u{2029}');
        if hides && !matches!(c, '\n' | '\t') {
            ' '
        } else {
            c
        }
    };
    let text: String = said.chars().map(plain).collect();
    Ok((!text.trim().is_empty()).then_some(text))
}

fn checked(mut step: Step) -> Result<Step, Refusal> {
    let output = piece(step.output.as_deref().unwrap_or_default())?;
    // Never a piece of these, whatever her door says: his Diary, her memory, and what she asked him.
    let quiet = matches!(step.kind, Kind::Diary | Kind::Memory | Kind::Asking);
    step.output = output.filter(|_| !quiet);
    step.more &= step.output.is_some();
    if matches!(step.kind, Kind::Diary) {
        step.detail = None;
    }
    Ok(step)
}

/// Her private time has no steps. A door that says both is not believed in either.
fn of_answer(private: bool, list: Vec<Step>) -> Result<Vec<Step>, Refusal> {
    if list.len() > MOST_STEPS || (private && !list.is_empty()) {
        return Err(Refusal::Odd);
    }
    list.into_iter().map(checked).collect()
}

/// `GET /api/novie-tab/steps?message=<id>`: only when he asks for it, one answer at a time.
pub async fn get(settings: &Settings, pass: Option<Pass>, query: &str) -> Reply {
    let pass = need(pass)?;
    let mut asked = url::form_urlencoded::parse(query.as_bytes());
    let id = match (asked.next(), asked.next()) {
        (Some((name, id)), None) if name == "message" => {
            Id::try_from(id.into_owned()).map_err(|_| bad_request())?
        }
        _ => return Err(bad_request()),
    };
    let _place = place(&settings.shorts).await?;
    let ask = Ask::new("steps", json!({"pass": pass.secret(), "message": id}));
    match only(door::once(settings, ask).await?)? {
        Event::Steps { private, list } => {
            ok(json!({"private": private, "list": of_answer(private, list)?}))
        }
        _ => Err(Refusal::Odd),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn told(private: bool, list: Value) -> Result<Value, &'static str> {
        let list: Vec<Step> = serde_json::from_value(list).unwrap();
        of_answer(private, list)
            .map(|l| json!(l))
            .map_err(|e| e.word())
    }

    #[test]
    fn a_step_is_what_the_format_names_and_only_text() {
        let hostile = "<img src=x onerror=alert(1)> [a](https://elsewhere.invalid)";
        let got = told(
            false,
            json!([
                {"kind": "terminal", "title": "Running a command", "detail": "ls made-up", "output": format!("{hostile}\n\tb\u{202e}c\u{1b}[0m"), "more": true, "failed": true, "path": "/made-up", "args": {"a": 1}},
                {"kind": "juggling", "title": "Juggling", "detail": null, "output": " \n\u{200b}", "more": true}
            ]),
        )
        .unwrap();
        assert_eq!(
            got,
            json!([
                {"kind": "terminal", "title": "Running a command", "detail": "ls made-up", "output": format!("{hostile}\n\tb c [0m"), "more": true, "failed": true},
                {"kind": "tool", "title": "Juggling", "detail": null, "output": null, "more": false, "failed": false}
            ])
        );
    }

    #[test]
    fn nothing_of_the_diary_her_memory_or_private_time() {
        for kind in ["diary", "memory", "asking"] {
            let got = told(false, json!([{"kind": kind, "title": "T", "detail": "d", "output": "words", "more": true, "failed": false}])).unwrap();
            assert_eq!((&got[0]["output"], &got[0]["more"]), (&Value::Null, &json!(false)), "{kind}");
            assert_eq!(got[0]["detail"].is_null(), kind == "diary", "{kind}");
        }
        assert_eq!(told(true, json!([])), Ok(json!([])));
        assert_eq!(told(true, json!([{"kind": "tool", "title": "T"}])), Err("door_failed"));
    }

    #[test]
    fn over_the_limits_is_refused_not_cut() {
        let of = |output: String| told(false, json!([{"kind": "tool", "title": "T", "output": output}])).map(|_| ());
        assert_eq!(of("\u{e4}".repeat(1000)), Ok(()));
        assert_eq!(of("\u{e4}".repeat(1001)), Err("door_failed"));
        assert_eq!(of(["x"; 12].join("\n")), Ok(()));
        assert_eq!(of(["x"; 13].join("\n")), Err("door_failed"));
        let many = |n: usize| told(false, json!(vec![json!({"kind": "tool", "title": "T"}); n])).map(|_| ());
        assert_eq!((many(200), many(201)), (Ok(()), Err("door_failed")));
    }
}
