//! core's `server/chat-tool-routing.test.cjs` (11 cases) through [`tool_router::ChatToolRouter`],
//! with generic box ids and tightened to exact answers, plus the JS edges of `select` (duplicates in
//! the selection, a `Map` of boxes, an empty query reply, the cache's insertion order) and the two
//! cache fixes of noevia#2821. Every expectation is worked out by hand from the JS.
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tool_router::select::{cache_key, js_cut};
use tool_router::{
    box_text, BoxRow, ChatToolRouter, EmbedKind, Options, Ports, Selection, ToolRow,
};

/// What one scripted embed call does.
pub enum Reply {
    Vectors(Vec<Vec<f64>>),
    Fail(String),
    Hang,
}

type Script = Box<dyn Fn(usize, &[String], EmbedKind) -> Reply + Send + Sync>;

struct Scripted {
    enabled: AtomicBool,
    boxes: Mutex<Vec<BoxRow>>,
    model: Mutex<String>,
    script: Script,
    calls: Mutex<Vec<(Vec<String>, EmbedKind)>>,
}

impl Scripted {
    fn new(boxes: Vec<BoxRow>, script: Script) -> Self {
        Scripted {
            enabled: AtomicBool::new(true),
            boxes: Mutex::new(boxes),
            model: Mutex::new(String::new()),
            script,
            calls: Mutex::new(vec![]),
        }
    }

    /// `calls.push(texts.length)`.
    fn lengths(&self) -> Vec<usize> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .map(|(t, _)| t.len())
            .collect()
    }
}

impl Ports for Scripted {
    fn enabled(&self) -> bool {
        self.enabled.load(Ordering::SeqCst)
    }

    fn boxes(&self) -> Vec<BoxRow> {
        self.boxes.lock().unwrap().clone()
    }

    fn embed_model(&self) -> String {
        self.model.lock().unwrap().clone()
    }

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
                Reply::Vectors(v) => Ok(v),
                Reply::Fail(e) => Err(e),
                Reply::Hang => std::future::pending().await,
            }
        }
    }
}

const AXES: [&str; 4] = ["file", "calendar", "wiki", "notes"];

/// The test's "embedding": one axis per keyword, then 0.01.
fn vec_of(text: &str) -> Vec<f64> {
    let t = text.to_ascii_lowercase();
    AXES.iter()
        .map(|k| if t.contains(k) { 1.0 } else { 0.0 })
        .chain([0.01])
        .collect()
}

/// Occurrence counts per keyword, then 0.01.
fn counts_of(text: &str) -> Vec<f64> {
    let t = text.to_ascii_lowercase();
    AXES.iter()
        .map(|k| t.matches(k).count() as f64)
        .chain([0.01])
        .collect()
}

fn tool(name: &str, description: &str) -> ToolRow {
    ToolRow {
        name: Some(name.to_owned()),
        description: Some(description.to_owned()),
    }
}

fn row(id: &str, label: &str, description: &str, tools: Vec<ToolRow>) -> BoxRow {
    BoxRow {
        id: id.to_owned(),
        label: Some(label.to_owned()),
        description: Some(description.to_owned()),
        tools,
    }
}

fn boxes() -> Vec<BoxRow> {
    vec![
        row(
            "files",
            "Files",
            "List and read file contents",
            vec![tool("files_list", "list file")],
        ),
        row(
            "calendar",
            "Calendar",
            "Calendar events",
            vec![tool("cal_list", "calendar events")],
        ),
        row(
            "reference",
            "Reference",
            "Search the offline wiki",
            vec![tool("wiki_search", "wiki search")],
        ),
    ]
}

fn by_vec() -> Script {
    Box::new(|_: usize, texts: &[String], _: EmbedKind| {
        Reply::Vectors(texts.iter().map(|t| vec_of(t)).collect())
    })
}

fn make(script: Script, options: Options) -> ChatToolRouter<Scripted> {
    ChatToolRouter::new(Scripted::new(boxes(), script), options)
}

fn ids(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}

fn json(s: &Selection) -> String {
    js_json::stringify(&s.to_json()).unwrap()
}

#[tokio::test]
async fn narrows_a_multi_box_selection_to_the_boxes_that_match_the_message() {
    let r = make(by_vec(), Options::default());
    let out = r
        .select(
            &ids(&["files", "calendar", "reference"]),
            "Search the wiki for a mathematician",
        )
        .await;
    assert_eq!(
        json(&out),
        r#"{"ids":["reference"],"routed":true,"narrowed":true,"reasons":{"reference":"matched this task (1.00)"}}"#
    );
    // One document call for the three boxes, then the query.
    let calls = r.ports().calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].1, EmbedKind::Document);
    assert_eq!(
        calls[0].0,
        vec![
            "Files: List and read file contents\nfiles_list: list file".to_owned(),
            "Calendar: Calendar events\ncal_list: calendar events".to_owned(),
            "Reference: Search the offline wiki\nwiki_search: wiki search".to_owned(),
        ]
    );
    assert_eq!(
        calls[1],
        (
            vec!["Search the wiki for a mathematician".to_owned()],
            EmbedKind::Query
        )
    );
}

#[tokio::test]
async fn never_adds_a_box_the_project_did_not_select() {
    let r = make(by_vec(), Options::default());
    let out = r
        .select(&ids(&["files", "calendar"]), "Search the wiki")
        .await;
    assert!(out.ids().iter().all(|id| id == "files" || id == "calendar"));
    // Nothing clears the threshold: the whole selection, as given.
    assert_eq!(
        json(&out),
        r#"{"ids":["files","calendar"],"routed":false,"reason":"no toolbox matched"}"#
    );
}

#[tokio::test]
async fn fails_open_to_the_whole_selection_when_nothing_matches_embeddings_fail_or_the_flag_is_off()
{
    let out = make(by_vec(), Options::default())
        .select(&ids(&["files", "calendar"]), "hello there")
        .await;
    assert_eq!(out.ids(), ids(&["files", "calendar"]));
    assert_eq!(out.reason(), Some("no toolbox matched"));

    let broken = make(
        Box::new(|_: usize, _: &[String], _: EmbedKind| Reply::Fail("embeddings 503".to_owned())),
        Options::default(),
    );
    let out = broken
        .select(&ids(&["files", "calendar"]), "open the file")
        .await;
    assert_eq!(
        json(&out),
        r#"{"ids":["files","calendar"],"routed":false,"reason":"embeddings unavailable: embeddings 503"}"#
    );
    assert!(!out.routed());

    let off = make(by_vec(), Options::default());
    off.ports().enabled.store(false, Ordering::SeqCst);
    let out = off
        .select(&ids(&["files", "calendar"]), "open the file")
        .await;
    assert_eq!(out.ids(), ids(&["files", "calendar"]));
    assert_eq!(out.reason(), Some("off"));
    assert!(off.ports().lengths().is_empty());
}

#[tokio::test]
async fn one_or_zero_selected_boxes_skip_the_embedding_call_entirely() {
    let r = make(by_vec(), Options::default());
    let one = r.select(&ids(&["calendar"]), "calendar please").await;
    assert_eq!(
        json(&one),
        r#"{"ids":["calendar"],"routed":false,"reason":"nothing to narrow"}"#
    );
    let none = r.select(&[], "x").await;
    assert_eq!(
        json(&none),
        r#"{"ids":[],"routed":false,"reason":"nothing to narrow"}"#
    );
    // An unknown id does not count as a box, but it is returned as given.
    let gone = r.select(&ids(&["gone-box", "calendar"]), "x").await;
    assert_eq!(gone.ids(), ids(&["gone-box", "calendar"]));
    assert_eq!(gone.reason(), Some("nothing to narrow"));
    assert!(r.ports().lengths().is_empty());
}

#[tokio::test]
async fn box_embeddings_are_cached_later_turns_embed_only_the_message() {
    let r = make(by_vec(), Options::default());
    r.select(&ids(&["files", "calendar"]), "file one").await;
    r.select(&ids(&["files", "calendar"]), "file two").await;
    assert_eq!(r.ports().lengths(), vec![2, 1, 1]);
    assert_eq!(r.cached(), 2);
}

#[tokio::test]
async fn unknown_selected_ids_are_ignored_not_fatal() {
    let r = make(by_vec(), Options::default());
    let out = r
        .select(&ids(&["gone-box", "calendar", "files"]), "my calendar")
        .await;
    assert_eq!(out.ids(), ids(&["calendar"]));
    assert_eq!(
        json(&out),
        r#"{"ids":["calendar"],"routed":true,"narrowed":true,"reasons":{"calendar":"matched this task (1.00)"}}"#
    );
}

#[tokio::test]
async fn routed_ids_come_back_best_match_first_so_the_token_budget_keeps_the_best_box() {
    let r = make(
        Box::new(|_: usize, texts: &[String], _: EmbedKind| {
            Reply::Vectors(texts.iter().map(|t| counts_of(t)).collect())
        }),
        Options::default(),
    );
    let out = r
        .select(&ids(&["calendar", "files"]), "file file, and the calendar")
        .await;
    assert!(out.routed());
    assert_eq!(out.ids(), ids(&["files", "calendar"]));
    // Every selected box matched: the order helps, but nothing was left out.
    let Selection::Routed {
        narrowed, reasons, ..
    } = &out
    else {
        panic!("routed: {out:?}")
    };
    assert!(!narrowed);
    // files [4,0,0,0,.01] and calendar [0,3,0,0,.01] against [2,1,0,0,.01].
    assert_eq!(
        reasons,
        &vec![
            ("files".to_owned(), "matched this task (0.89)".to_owned()),
            ("calendar".to_owned(), "matched this task (0.45)".to_owned()),
        ]
    );
}

#[tokio::test]
async fn a_hung_embedder_does_not_hang_the_chat_it_falls_back_to_the_full_selection() {
    let r = make(
        Box::new(|_: usize, _: &[String], _: EmbedKind| Reply::Hang),
        Options {
            timeout_ms: 20.0,
            ..Options::default()
        },
    );
    let started = Instant::now();
    let out = r
        .select(&ids(&["files", "calendar", "reference"]), "Search the wiki")
        .await;
    assert!(!out.routed(), "the whole selection is kept");
    assert_eq!(out.ids(), ids(&["files", "calendar", "reference"]));
    assert_eq!(
        out.reason(),
        Some("embeddings unavailable: toolbox embedding timed out after 20ms")
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "and it gives up promptly"
    );
    // Nothing was cached from the late call.
    assert_eq!(r.cached(), 0);
}

#[tokio::test]
async fn a_hang_on_the_second_embedding_call_is_caught_too() {
    let r = make(
        Box::new(|n: usize, texts: &[String], _: EmbedKind| {
            if n == 1 {
                Reply::Vectors(texts.iter().map(|t| vec_of(t)).collect())
            } else {
                Reply::Hang
            }
        }),
        Options {
            timeout_ms: 20.0,
            ..Options::default()
        },
    );
    let out = r.select(&ids(&["files", "calendar"]), "my calendar").await;
    assert!(!out.routed());
    assert_eq!(
        out.reason(),
        Some("embeddings unavailable: message embedding timed out after 20ms")
    );
    // The box vectors of the first call stay cached.
    assert_eq!(r.cached(), 2);
}

#[tokio::test]
async fn changing_the_embedding_model_invalidates_cached_box_vectors() {
    let r = make(by_vec(), Options::default());
    *r.ports().model.lock().unwrap() = "embedder-a".to_owned();
    r.select(&ids(&["files", "calendar"]), "my calendar").await;
    r.select(&ids(&["files", "calendar"]), "my calendar").await;
    assert_eq!(
        r.ports().lengths(),
        vec![2, 1, 1],
        "boxes are embedded once, then cached"
    );
    *r.ports().model.lock().unwrap() = "embedder-b".to_owned();
    r.select(&ids(&["files", "calendar"]), "my calendar").await;
    assert_eq!(
        r.ports().lengths(),
        vec![2, 1, 1, 2, 1],
        "the new model re-embeds both boxes"
    );
    // The old model's two vectors are still cached (only evicted by size).
    assert_eq!(r.cached(), 4);
}

#[tokio::test]
async fn narrowed_is_true_only_when_some_selected_toolbox_was_left_out() {
    let boxes = vec![
        BoxRow {
            id: "a".to_owned(),
            label: Some("Alpha".to_owned()),
            description: None,
            tools: vec![ToolRow {
                name: Some("a1".to_owned()),
                description: None,
            }],
        },
        BoxRow {
            id: "b".to_owned(),
            label: Some("Beta".to_owned()),
            description: None,
            tools: vec![ToolRow {
                name: Some("b1".to_owned()),
                description: None,
            }],
        },
    ];
    let vec2 = |t: &str| {
        let t = t.to_ascii_lowercase();
        if t.contains("alpha") {
            vec![1.0, 0.0]
        } else if t.contains("beta") {
            vec![0.0, 1.0]
        } else {
            vec![0.7, 0.7]
        }
    };
    let r = ChatToolRouter::new(
        Scripted::new(
            boxes,
            Box::new(move |_: usize, texts: &[String], _: EmbedKind| {
                Reply::Vectors(texts.iter().map(|t| vec2(t)).collect())
            }),
        ),
        Options {
            threshold: 0.5,
            ..Options::default()
        },
    );
    let one = r.select(&ids(&["a", "b"]), "alpha please").await;
    assert_eq!(
        json(&one),
        r#"{"ids":["a"],"routed":true,"narrowed":true,"reasons":{"a":"matched this task (1.00)"}}"#
    );
    let both = r.select(&ids(&["a", "b"]), "something general").await;
    // Equal scores (0.71 each) order by id.
    assert_eq!(
        json(&both),
        r#"{"ids":["a","b"],"routed":true,"narrowed":false,"reasons":{"a":"matched this task (0.71)","b":"matched this task (0.71)"}}"#
    );
    // The box texts as embedded: no description reads ''.
    let calls = r.ports().calls.lock().unwrap().clone();
    assert_eq!(
        calls[0].0,
        vec!["Alpha: \na1: ".to_owned(), "Beta: \nb1: ".to_owned()]
    );
}

// ---- JS edges beyond core's tests ----

#[tokio::test]
async fn a_selection_with_a_duplicate_id_counts_it_twice_but_routes_it_once() {
    let r = make(by_vec(), Options::default());
    // rows = [calendar, calendar]: two rows, so it is not "nothing to narrow"; both are missing,
    // so the same text is embedded twice in one call.
    let out = r
        .select(&ids(&["calendar", "calendar"]), "my calendar")
        .await;
    assert_eq!(
        json(&out),
        r#"{"ids":["calendar"],"routed":true,"narrowed":false,"reasons":{"calendar":"matched this task (1.00)"}}"#
    );
    assert_eq!(r.ports().lengths(), vec![2, 1]);
    assert_eq!(r.cached(), 1);
    // A kept answer returns the duplicates as given.
    let kept = r.select(&ids(&["calendar", "calendar"]), "hello").await;
    assert_eq!(kept.ids(), ids(&["calendar", "calendar"]));
}

#[tokio::test]
async fn of_two_boxes_with_one_id_the_later_is_used() {
    let mut list = boxes();
    list.push(row(
        "files",
        "Notes",
        "Plain notes",
        vec![tool("notes_read", "notes")],
    ));
    let r = ChatToolRouter::new(Scripted::new(list, by_vec()), Options::default());
    let out = r.select(&ids(&["files", "calendar"]), "my notes").await;
    assert_eq!(out.ids(), ids(&["files"]));
    let calls = r.ports().calls.lock().unwrap().clone();
    assert_eq!(calls[0].0[0], "Notes: Plain notes\nnotes_read: notes");
}

#[tokio::test]
async fn an_empty_query_reply_is_no_toolbox_matched() {
    let r = make(
        Box::new(|_: usize, texts: &[String], kind: EmbedKind| match kind {
            EmbedKind::Document => Reply::Vectors(texts.iter().map(|t| vec_of(t)).collect()),
            EmbedKind::Query => Reply::Vectors(vec![]),
        }),
        Options::default(),
    );
    let out = r.select(&ids(&["files", "calendar"]), "my calendar").await;
    assert_eq!(out.reason(), Some("no toolbox matched"));
    // An empty vector reads the same (route's `!taskEmbedding.length`).
    let r = make(
        Box::new(|_: usize, texts: &[String], kind: EmbedKind| match kind {
            EmbedKind::Document => Reply::Vectors(texts.iter().map(|t| vec_of(t)).collect()),
            EmbedKind::Query => Reply::Vectors(vec![vec![]]),
        }),
        Options::default(),
    );
    let out = r.select(&ids(&["files", "calendar"]), "my calendar").await;
    assert_eq!(out.reason(), Some("no toolbox matched"));
}

#[tokio::test]
async fn top_k_and_threshold_reach_route() {
    let r = make(
        Box::new(|_: usize, texts: &[String], _: EmbedKind| {
            Reply::Vectors(texts.iter().map(|t| counts_of(t)).collect())
        }),
        Options {
            top_k: 1.0,
            ..Options::default()
        },
    );
    let out = r
        .select(&ids(&["calendar", "files"]), "file file, and the calendar")
        .await;
    assert_eq!(out.ids(), ids(&["files"]));
    let r = make(
        Box::new(|_: usize, texts: &[String], _: EmbedKind| {
            Reply::Vectors(texts.iter().map(|t| counts_of(t)).collect())
        }),
        Options {
            threshold: 0.9,
            ..Options::default()
        },
    );
    let out = r
        .select(&ids(&["calendar", "files"]), "file file, and the calendar")
        .await;
    assert_eq!(out.reason(), Some("no toolbox matched"));
}

#[tokio::test]
async fn the_cache_forgets_the_oldest_inserted_first() {
    let r = make(
        by_vec(),
        Options {
            cache_max: 2.0,
            ..Options::default()
        },
    );
    r.select(&ids(&["files", "calendar"]), "x").await; // [files, calendar]
    r.select(&ids(&["calendar", "reference"]), "x").await; // + reference, files out
    assert_eq!(r.ports().lengths(), vec![2, 1, 1, 1]);
    r.select(&ids(&["files", "calendar"]), "x").await; // files again, calendar out
    assert_eq!(r.ports().lengths(), vec![2, 1, 1, 1, 1, 1]);
    assert_eq!(r.cached(), 2);
}

#[tokio::test]
async fn timeout_text_writes_the_option_as_js_does() {
    let r = make(
        Box::new(|_: usize, _: &[String], _: EmbedKind| Reply::Hang),
        Options {
            timeout_ms: 0.5,
            ..Options::default()
        },
    );
    let out = r.select(&ids(&["files", "calendar"]), "x").await;
    assert_eq!(
        out.reason(),
        Some("embeddings unavailable: toolbox embedding timed out after 0.5ms")
    );
}

// ---- noevia#2821: fixed here, Node differs ----

#[tokio::test]
async fn a_short_reply_is_not_cached_and_the_box_is_asked_again() {
    let r = make(
        Box::new(|n: usize, texts: &[String], _: EmbedKind| {
            let all: Vec<Vec<f64>> = texts.iter().map(|t| vec_of(t)).collect();
            if n == 1 {
                // One vector for two texts: calendar's position is missing.
                Reply::Vectors(all.into_iter().take(1).collect())
            } else {
                Reply::Vectors(all)
            }
        }),
        Options::default(),
    );
    let first = r.select(&ids(&["files", "calendar"]), "my calendar").await;
    // This turn calendar has no vector, so nothing matched (Node: the same).
    assert_eq!(first.reason(), Some("no toolbox matched"));
    assert_eq!(r.cached(), 1);
    let second = r.select(&ids(&["files", "calendar"]), "my calendar").await;
    // Node cached `undefined` and would answer "no toolbox matched" again with calls [2, 1, 1].
    assert_eq!(second.ids(), ids(&["calendar"]));
    assert_eq!(r.ports().lengths(), vec![2, 1, 1, 1]);
}

#[tokio::test]
async fn vectors_of_this_call_are_used_even_when_the_cache_evicts_them() {
    let r = make(
        by_vec(),
        Options {
            cache_max: 0.0,
            ..Options::default()
        },
    );
    // Node: every vector is evicted before it is read, so it never routes.
    let out = r.select(&ids(&["files", "calendar"]), "my calendar").await;
    assert_eq!(out.ids(), ids(&["calendar"]));
    assert_eq!(r.cached(), 0);
    // A hit at the start of the call survives an eviction during it.
    let r = make(
        by_vec(),
        Options {
            cache_max: 1.0,
            ..Options::default()
        },
    );
    r.select(&ids(&["files", "calendar"]), "x").await; // cache: [calendar]
    let out = r
        .select(&ids(&["calendar", "reference"]), "my calendar")
        .await;
    // calendar was a hit; reference's insert evicts it, but this call still ranks it.
    assert_eq!(out.ids(), ids(&["calendar"]));
}

// ---- texts and keys ----

#[test]
fn box_text_reads_missing_parts_as_js_does() {
    let b = BoxRow {
        id: "id-1".to_owned(),
        label: Some(String::new()),
        description: None,
        tools: vec![
            ToolRow {
                name: None,
                description: Some("d".to_owned()),
            },
            ToolRow {
                name: Some("t".to_owned()),
                description: Some(String::new()),
            },
        ],
    };
    assert_eq!(box_text(&b), "id-1: \nundefined: d\nt: ");
    let bare = BoxRow {
        id: "x".to_owned(),
        ..BoxRow::default()
    };
    assert_eq!(box_text(&bare), "x: \n");
    let long = row("x", "L", &"y".repeat(5000), vec![]);
    assert_eq!(js_json::js_len(&box_text(&long)), 4000);
    assert_eq!(box_text(&long), format!("L: {}", "y".repeat(3997)));
}

#[test]
fn box_rows_read_from_json() {
    let v = js_json::parse(
        r#"{"id":"a","label":7,"description":"d","tools":[{"function":{"name":"n"}},{"type":"function"},null]}"#,
    )
    .unwrap();
    let b = BoxRow::from_json(&v).unwrap();
    assert_eq!(b.label, None);
    assert_eq!(b.description.as_deref(), Some("d"));
    assert_eq!(b.tools.len(), 3);
    assert_eq!(b.tools[0].name.as_deref(), Some("n"));
    assert_eq!(b.tools[1], ToolRow::default());
    assert!(BoxRow::from_json(&js_json::parse(r#"{"label":"x"}"#).unwrap()).is_none());
}

#[test]
fn cache_key_is_hex_sha256_of_model_nul_text() {
    // printf 'm\0x' | sha256sum
    assert_eq!(
        cache_key("m", "x"),
        "641d56e99de5013f595b5833dcb36bdf407d0261e6e450e0753e607f4fb33325"
    );
    // printf '\0' | sha256sum (no model, empty text)
    assert_eq!(
        cache_key("", ""),
        "6e340b9cffb37a989ca544e6bb780a2c78901d3fb33738768511a30617afa01d"
    );
    // A pair cut in half: Node hashes the lone surrogate as EF BF BD, which is U+FFFD here.
    // printf 'm\0a\xef\xbf\xbd' | sha256sum
    assert_eq!(
        cache_key("m", &js_cut("a\u{1F600}", 2)),
        "ba17f06ae758dc1812ca28c5bcfc144c9d9777b1bbb1b9b7d715b9bc567c34f4"
    );
}

#[tokio::test]
async fn the_message_is_cut_to_2000_units() {
    let r = make(by_vec(), Options::default());
    let message = format!("{}calendar", "z".repeat(1995));
    r.select(&ids(&["files", "calendar"]), &message).await;
    let calls = r.ports().calls.lock().unwrap().clone();
    assert_eq!(calls[1].0, vec![format!("{}calen", "z".repeat(1995))]);
}
