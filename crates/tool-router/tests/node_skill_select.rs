//! core's `server/chat-skill-routing.test.cjs` router cases (3, generic skill names) through
//! [`tool_router::skills::ChatSkillRouter`], tightened to exact answers, plus the JS edges of
//! `select` and its fixes (noevia#2822 deadline, noevia#2821 cache). Expectations worked out by hand.
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tool_router::skills::{ChatSkillRouter, SkillOptions, SkillPorts, SkillRow};
use tool_router::EmbedKind;

type Script =
    Box<dyn Fn(usize, &[String], EmbedKind) -> Option<Result<Vec<Vec<f64>>, String>> + Send + Sync>;

struct Scripted {
    enabled: AtomicBool,
    identity: Mutex<String>,
    script: Script,
    calls: Mutex<Vec<(Vec<String>, EmbedKind)>>,
}

impl SkillPorts for Scripted {
    fn enabled(&self) -> bool {
        self.enabled.load(Ordering::SeqCst)
    }

    fn embed_identity(&self) -> String {
        self.identity.lock().unwrap().clone()
    }

    /// `None` from the script hangs.
    fn embed(
        &self,
        texts: Vec<String>,
        kind: EmbedKind,
    ) -> impl Future<Output = Result<Vec<Vec<f64>>, String>> + Send {
        let n = {
            let mut calls = self.calls.lock().unwrap();
            calls.push((texts.clone(), kind));
            calls.len()
        };
        let reply = (self.script)(n, &texts, kind);
        async move {
            match reply {
                Some(r) => r,
                None => std::future::pending().await,
            }
        }
    }
}

/// core's test `vec`: pdf -> x, spreadsheet -> y, anything else -> z.
fn vec_of(t: &str) -> Vec<f64> {
    let t = t.to_ascii_lowercase();
    if t.contains("pdf") {
        vec![1.0, 0.0, 0.0]
    } else if t.contains("spreadsheet") {
        vec![0.0, 1.0, 0.0]
    } else {
        vec![0.0, 0.0, 1.0]
    }
}

fn by_vec() -> Script {
    Box::new(|_: usize, texts: &[String], _: EmbedKind| {
        Some(Ok(texts.iter().map(|t| vec_of(t)).collect()))
    })
}

fn router(script: Script, options: SkillOptions) -> ChatSkillRouter<Scripted> {
    ChatSkillRouter::new(
        Scripted {
            enabled: AtomicBool::new(true),
            identity: Mutex::new(String::new()),
            script,
            calls: Mutex::new(vec![]),
        },
        options,
    )
}

/// core's test `skill(name, description)`.
fn skill(name: &str, description: &str) -> SkillRow {
    SkillRow {
        file: Some(format!("{name}/SKILL.md")),
        name: Some(name.to_owned()),
        description: Some(description.to_owned()),
        content: Some(format!(
            "---\nname: {name}\ndescription: {description}\n---\nDo the thing."
        )),
        invalid: false,
    }
}

fn names(pick: &tool_router::skills::SkillPick) -> Vec<&str> {
    pick.loaded
        .iter()
        .map(|s| s.name.as_deref().unwrap())
        .collect()
}

fn json(pick: &tool_router::skills::SkillPick) -> String {
    js_json::stringify(&pick.to_json(|s| js_json::JValue::from(s.file.as_deref().unwrap())))
        .unwrap()
}

#[tokio::test]
async fn loads_the_one_skill_whose_description_matches_the_message() {
    let r = router(by_vec(), SkillOptions::default());
    let skills = [
        skill("pdf", "Fill and read PDF forms"),
        skill("sheets", "Clean up spreadsheets"),
    ];
    let pick = r.select(&skills, "Please fill in this PDF").await;
    assert_eq!(names(&pick), ["pdf"]);
    assert_eq!(
        json(&pick),
        r#"{"loaded":["pdf/SKILL.md"],"reason":"matched","scores":[["pdf/SKILL.md",1],["sheets/SKILL.md",0]]}"#
    );
    let calls = r.ports().calls.lock().unwrap().clone();
    assert_eq!(
        calls,
        vec![
            (
                vec![
                    "pdf: Fill and read PDF forms".to_owned(),
                    "sheets: Clean up spreadsheets".to_owned()
                ],
                EmbedKind::Document
            ),
            (vec!["Please fill in this PDF".to_owned()], EmbedKind::Query),
        ]
    );
}

#[tokio::test]
async fn loads_nothing_when_no_skill_matches_when_off_or_when_embeddings_fail() {
    let skills = [skill("pdf", "Fill and read PDF forms")];
    let pick = router(by_vec(), SkillOptions::default())
        .select(&skills, "What is the weather?")
        .await;
    assert_eq!(json(&pick), r#"{"loaded":[],"reason":"no skill matched"}"#);

    let off = router(by_vec(), SkillOptions::default());
    off.ports().enabled.store(false, Ordering::SeqCst);
    let pick = off.select(&skills, "a pdf").await;
    assert_eq!(
        json(&pick),
        r#"{"loaded":[],"reason":"off or nothing to load"}"#
    );
    assert!(off.ports().calls.lock().unwrap().is_empty());

    let failing = router(
        Box::new(|_: usize, _: &[String], _: EmbedKind| Some(Err("down".to_owned()))),
        SkillOptions::default(),
    );
    let pick = failing.select(&skills, "a pdf").await;
    assert_eq!(
        json(&pick),
        r#"{"loaded":[],"reason":"embeddings unavailable: down"}"#
    );
}

#[tokio::test]
async fn a_near_tie_is_left_to_the_model() {
    let r = router(
        Box::new(|_: usize, texts: &[String], _: EmbedKind| {
            Some(Ok(texts.iter().map(|_| vec![1.0, 1.0, 0.0]).collect()))
        }),
        SkillOptions::default(),
    );
    let pick = r.select(&[skill("a", "one"), skill("b", "two")], "x").await;
    assert!(pick.loaded.is_empty());
    assert_eq!(pick.reason, "ambiguous match");
}

// ---- JS edges beyond core's tests ----

#[tokio::test]
async fn only_loadable_skills_count_and_a_blank_message_loads_nothing() {
    let r = router(by_vec(), SkillOptions::default());
    let mut no_body = skill("pdf", "PDF forms");
    no_body.content = Some(String::new());
    let mut invalid = skill("pdf2", "PDF forms");
    invalid.invalid = true;
    let mut no_description = skill("pdf3", "PDF");
    no_description.description = None;
    let pick = r.select(&[no_body, invalid, no_description], "a pdf").await;
    assert_eq!(pick.reason, "off or nothing to load");
    // JS trim: U+FEFF and U+3000 are white space; the message is otherwise sent untrimmed.
    let pick = r
        .select(&[skill("pdf", "PDF forms")], " \u{FEFF}\u{3000}\n")
        .await;
    assert_eq!(pick.reason, "off or nothing to load");
    assert!(r.ports().calls.lock().unwrap().is_empty());
    let pick = r.select(&[skill("pdf", "PDF forms")], "  a pdf  ").await;
    assert_eq!(pick.reason, "matched");
    let calls = r.ports().calls.lock().unwrap().clone();
    assert_eq!(calls[1].0, vec!["  a pdf  ".to_owned()]);
}

#[tokio::test]
async fn one_matching_skill_loads_and_scores_round_to_three_places() {
    let r = router(
        Box::new(|_: usize, texts: &[String], kind: EmbedKind| {
            Some(Ok(texts
                .iter()
                .map(|t| match kind {
                    EmbedKind::Query => vec![1.0, 1.0],
                    EmbedKind::Document if t.starts_with("a:") => vec![1.0, 0.0],
                    EmbedKind::Document => vec![1.0, 0.2],
                })
                .collect()))
        }),
        SkillOptions::default(),
    );
    // a: 1/sqrt(2) = 0.70710678 -> 0.707; b: 1.2/sqrt(1.04 * 2) = 0.83205029 -> 0.832.
    let pick = r.select(&[skill("a", "one"), skill("b", "two")], "x").await;
    assert_eq!(
        json(&pick),
        r#"{"loaded":["b/SKILL.md"],"reason":"matched","scores":[["b/SKILL.md",0.832],["a/SKILL.md",0.707]]}"#
    );
}

#[tokio::test]
async fn vectors_are_cached_by_identity() {
    let r = router(by_vec(), SkillOptions::default());
    let skills = [skill("pdf", "PDF forms"), skill("sheets", "spreadsheets")];
    r.select(&skills, "a pdf").await;
    r.select(&skills, "a pdf").await;
    *r.ports().identity.lock().unwrap() = "embedder-b".to_owned();
    r.select(&skills, "a pdf").await;
    let lengths: Vec<usize> = r
        .ports()
        .calls
        .lock()
        .unwrap()
        .iter()
        .map(|(t, _)| t.len())
        .collect();
    assert_eq!(lengths, vec![2, 1, 1, 2, 1]);
    assert_eq!(r.cached(), 4);
}

#[tokio::test]
async fn an_empty_query_reply_scores_zero() {
    let r = router(
        Box::new(|_: usize, texts: &[String], kind: EmbedKind| {
            Some(Ok(match kind {
                EmbedKind::Query => vec![],
                EmbedKind::Document => texts.iter().map(|t| vec_of(t)).collect(),
            }))
        }),
        SkillOptions {
            threshold: 0.0,
            ..SkillOptions::default()
        },
    );
    // Every score is 0: one row clears a threshold of 0 and loads.
    let pick = r.select(&[skill("pdf", "PDF forms")], "a pdf").await;
    assert_eq!(
        json(&pick),
        r#"{"loaded":["pdf/SKILL.md"],"reason":"matched","scores":[["pdf/SKILL.md",0]]}"#
    );
}

// ---- fixes ----

#[tokio::test]
async fn a_hung_embedder_fails_open_noevia_2822() {
    let r = router(
        Box::new(|_: usize, _: &[String], _: EmbedKind| None),
        SkillOptions {
            timeout_ms: 20.0,
            ..SkillOptions::default()
        },
    );
    let started = Instant::now();
    let pick = r.select(&[skill("pdf", "PDF forms")], "a pdf").await;
    assert_eq!(
        pick.reason,
        "embeddings unavailable: skill embedding timed out after 20ms"
    );
    assert!(started.elapsed() < Duration::from_secs(2));
    let second = router(
        Box::new(|n: usize, texts: &[String], _: EmbedKind| {
            (n == 1).then(|| Ok(texts.iter().map(|t| vec_of(t)).collect()))
        }),
        SkillOptions {
            timeout_ms: 20.0,
            ..SkillOptions::default()
        },
    );
    let pick = second.select(&[skill("pdf", "PDF forms")], "a pdf").await;
    assert_eq!(
        pick.reason,
        "embeddings unavailable: message embedding timed out after 20ms"
    );
    assert_eq!(second.cached(), 1);
}

#[tokio::test]
async fn a_short_reply_is_asked_again_noevia_2821() {
    let r = router(
        Box::new(|n: usize, texts: &[String], _: EmbedKind| {
            let all: Vec<Vec<f64>> = texts.iter().map(|t| vec_of(t)).collect();
            Some(Ok(if n == 1 {
                all.into_iter().take(1).collect()
            } else {
                all
            }))
        }),
        SkillOptions::default(),
    );
    let skills = [skill("sheets", "spreadsheets"), skill("pdf", "PDF forms")];
    let first = r.select(&skills, "a pdf").await;
    assert_eq!(first.reason, "no skill matched");
    let second = r.select(&skills, "a pdf").await;
    assert_eq!(names(&second), ["pdf"]);
    let lengths: Vec<usize> = r
        .ports()
        .calls
        .lock()
        .unwrap()
        .iter()
        .map(|(t, _)| t.len())
        .collect();
    assert_eq!(lengths, vec![2, 1, 1, 1]);
}

#[tokio::test]
async fn vectors_of_this_call_survive_eviction_noevia_2821() {
    let r = router(
        by_vec(),
        SkillOptions {
            cache_max: 0.0,
            ..SkillOptions::default()
        },
    );
    let pick = r
        .select(
            &[skill("pdf", "PDF forms"), skill("sheets", "spreadsheets")],
            "a pdf",
        )
        .await;
    assert_eq!(names(&pick), ["pdf"]);
    assert_eq!(r.cached(), 0);
}

#[test]
fn skill_rows_read_from_json() {
    let v = js_json::parse(
        r#"[{"file":"a/SKILL.md","name":"a","description":"d","content":"c","valid":true},{"valid":0},null,{"valid":false}]"#,
    )
    .unwrap();
    let js_json::JValue::Arr(items) = v else {
        panic!()
    };
    let rows: Vec<Option<SkillRow>> = items.iter().map(SkillRow::from_json).collect();
    assert_eq!(rows[0].as_ref().unwrap().name.as_deref(), Some("a"));
    assert!(!rows[1].as_ref().unwrap().invalid); // only the boolean false is invalid
    assert!(rows[2].is_none());
    assert!(rows[3].as_ref().unwrap().invalid);
}

#[tokio::test]
async fn a_nan_score_among_many_rows_does_not_panic_the_sort() {
    // 1e200 overflows dot and both norms: inf / sqrt(inf * inf) is NaN. Over 20 rows std's sort
    // would be allowed to panic on an inconsistent comparator; the NaN row sorts last instead.
    let r = router(
        Box::new(|_: usize, texts: &[String], _: EmbedKind| {
            Some(Ok(texts
                .iter()
                .map(|t| {
                    if t.contains("huge") {
                        vec![1e200, 0.0]
                    } else {
                        vec![0.0, 1.0]
                    }
                })
                .collect()))
        }),
        SkillOptions::default(),
    );
    let mut skills: Vec<SkillRow> = (0..24).map(|i| skill(&format!("s{i}"), "plain")).collect();
    skills.insert(3, skill("big", "huge"));
    let pick = r.select(&skills, "huge").await;
    // The message is [1e200, 0]: every plain row scores 0, the big one NaN (last), so the best is 0.
    assert_eq!(pick.reason, "no skill matched");
}
