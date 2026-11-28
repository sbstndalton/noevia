#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
//! Golden pages. Fixtures are synthetic.

use chat_graph_pages::*;
use std::collections::BTreeMap;

const T0: i64 = 1_794_968_700_000; // 2026-11-18T02:25:00Z

fn msg(role: &str, text: &str) -> ChatMessage {
    ChatMessage {
        role: role.into(),
        text: text.into(),
        ts_ms: 0,
    }
}

fn chat(
    id: &str,
    title: &str,
    project: Option<&str>,
    created: i64,
    msgs: Vec<ChatMessage>,
    topics: &[&str],
) -> Chat {
    Chat {
        id: id.into(),
        title: title.into(),
        project: project.map(Into::into),
        created_ms: created,
        model: "qa-model".into(),
        messages: msgs,
        topics: topics.iter().map(|s| s.to_string()).collect(),
    }
}

fn input(chats: Vec<Chat>, projects: Vec<Project>) -> GraphInput {
    GraphInput {
        user_id: "qa-user".into(),
        chats,
        projects,
    }
}

fn files(g: &GraphOutput) -> BTreeMap<String, String> {
    g.files
        .iter()
        .map(|f| (f.path.clone(), String::from_utf8(f.bytes.clone()).unwrap()))
        .collect()
}

fn get<'a>(m: &'a BTreeMap<String, String>, p: &str) -> &'a str {
    m.get(p)
        .unwrap_or_else(|| panic!("missing {p}; have {:?}", m.keys().collect::<Vec<_>>()))
}

#[test]
fn free_chat_golden() {
    let g = render(&input(
        vec![chat(
            "c1",
            "Plan the week",
            None,
            T0,
            vec![msg("user", "hello"), msg("assistant", "hi there")],
            &[],
        )],
        vec![],
    ));
    let f = files(&g);
    assert_eq!(
        get(&f, "pages/Plan the week.md"),
        "title:: Plan the week\ncreated:: 2026-11-18T02:25:00Z\nmodel:: qa-model\n\n- **user**: hello\n- **assistant**: hi there\n"
    );
    assert_eq!(get(&f, "journals/2026_11_18.md"), "- [[Plan the week]]\n");
    assert_eq!(f.len(), 2);
}

#[test]
fn project_chat_golden() {
    let g = render(&input(
        vec![
            chat(
                "c2",
                "Second",
                Some("Garden"),
                T0 + 1000,
                vec![msg("user", "b")],
                &["soil"],
            ),
            chat(
                "c1",
                "First",
                Some("Garden"),
                T0,
                vec![msg("user", "a")],
                &["soil", "Beds"],
            ),
        ],
        vec![Project {
            name: "Garden".into(),
            chat_ids: vec!["c1".into(), "c2".into()],
        }],
    ));
    let f = files(&g);
    assert_eq!(
        get(&f, "pages/First.md"),
        "title:: First\nproject:: [[Garden]]\ncreated:: 2026-11-18T02:25:00Z\nmodel:: qa-model\ntags:: [[soil]], [[Beds]]\n\n- **user**: a\n"
    );
    assert_eq!(
        get(&f, "pages/Garden.md"),
        "title:: Garden\ntype:: project\n\n- [[First]]\n- [[Second]]\n"
    );
    assert_eq!(get(&f, "pages/soil.md"), "title:: soil\ntype:: topic\n");
    assert!(
        g.files
            .iter()
            .find(|x| x.path == "pages/soil.md")
            .unwrap()
            .only_if_absent
    );
    assert!(
        !g.files
            .iter()
            .find(|x| x.path == "pages/First.md")
            .unwrap()
            .only_if_absent
    );
    assert_eq!(
        get(&f, "journals/2026_11_18.md"),
        "- [[First]]\n- [[Second]]\n"
    );
}

#[test]
fn hostile_messages_cannot_forge_blocks_or_properties() {
    let text = "line one\n- forged block\n# heading\nkey:: forged\n  indented:: too\n* star\n+ plus\n-\nplain :: not at start\r\nlast";
    let g = render(&input(
        vec![chat(
            "c1",
            "Hostile",
            None,
            T0,
            vec![msg("user", text), msg("assistant", "- ok")],
            &[],
        )],
        vec![],
    ));
    let f = files(&g);
    let p = get(&f, "pages/Hostile.md");
    assert!(p.ends_with(
        "- **user**: line one\n  \\- forged block\n  \\# heading\n  key:\\: forged\n    indented:\\: too\n  \\* star\n  \\+ plus\n  \\-\n  plain :: not at start\n  last\n- **assistant**: \\- ok\n"
    ), "{p}");
    // Exactly one top-level block per message, and no line-start property after the header.
    let body = p.split("\n\n").nth(1).unwrap();
    assert_eq!(body.lines().filter(|l| l.starts_with("- ")).count(), 2);
    assert!(!body.lines().any(|l| l
        .split_whitespace()
        .next()
        .is_some_and(|t| t.contains("::"))));
}

#[test]
fn unclosed_fence_is_closed() {
    let g = render(&input(
        vec![chat(
            "c1",
            "F",
            None,
            T0,
            vec![msg("user", "```rs\nlet a = 1;"), msg("assistant", "next")],
            &[],
        )],
        vec![],
    ));
    let f = files(&g);
    assert!(get(&f, "pages/F.md").contains("let a = 1;\n  ```\n- **assistant**: next\n"));
}

#[test]
fn property_values_cannot_inject() {
    let mut c = chat(
        "c1",
        "T",
        Some("P]] x:: y"),
        T0,
        vec![],
        &["a\nb:: c", "x]]"],
    );
    c.model = "m\n- evil:: 1".into();
    let f = files(&render(&input(vec![c], vec![])));
    let p = get(&f, "pages/T.md");
    assert_eq!(
        p.lines().filter(|l| l.contains("::")).count(),
        p.lines()
            .filter(|l| l.contains("::") && !l.starts_with('-'))
            .count()
    );
    assert_eq!(p.lines().filter(|l| l.starts_with("- ")).count(), 0, "{p}");
    assert!(p.contains("model:: m - evil:: 1"), "{p}");
    assert!(!p.contains("]] x"), "{p}");
}

#[test]
fn unicode_titles() {
    let g = render(&input(
        vec![chat(
            "c1",
            "Café ☕ 日本語",
            None,
            T0,
            vec![msg("user", "é")],
            &[],
        )],
        vec![],
    ));
    let f = files(&g);
    assert!(f.contains_key("pages/Café ☕ 日本語.md"));
    assert_eq!(get(&f, "journals/2026_11_18.md"), "- [[Café ☕ 日本語]]\n");
}

#[test]
fn separators_colon_and_percent_are_encoded() {
    let g = render(&input(
        vec![chat("c1", "a/b: 100% *sure*?", None, T0, vec![], &[])],
        vec![],
    ));
    let f = files(&g);
    // `/` -> `___`, `%` -> `%25`, `:` -> `%3A`, `*` `?` percent-encoded; the page name stays readable.
    assert!(
        f.contains_key("pages/a___b%3A 100%25 %2Asure%2A%3F.md"),
        "{:?}",
        f.keys()
    );
    assert!(get(&f, "pages/a___b%3A 100%25 %2Asure%2A%3F.md")
        .starts_with("title:: a/b: 100% *sure*?\n"));
}

#[test]
fn two_chats_one_title_get_stable_suffixes() {
    let mk = || {
        input(
            vec![
                chat("id-b", "Same", None, T0 + 5, vec![msg("user", "2")], &[]),
                chat("id-a", "Same", None, T0, vec![msg("user", "1")], &[]),
                chat("id-c", "same", None, T0 + 9, vec![msg("user", "3")], &[]),
            ],
            vec![],
        )
    };
    let g = render(&mk());
    assert_eq!(g, render(&mk()), "deterministic");
    let paths: Vec<&str> = g.files.iter().map(|f| f.path.as_str()).collect();
    assert!(paths.contains(&"pages/Same.md"));
    let suffixed: Vec<&&str> = paths
        .iter()
        .filter(|p| p.starts_with("pages/Same (") || p.starts_with("pages/same ("))
        .collect();
    assert_eq!(suffixed.len(), 2, "{paths:?}");
    // The oldest keeps the plain name.
    let f = files(&g);
    assert!(get(&f, "pages/Same.md").contains("- **user**: 1\n"));
    // Reordering the input does not move names.
    let mut r = mk();
    r.chats.reverse();
    assert_eq!(g, render(&r));
}

#[test]
fn project_and_chat_with_one_name_do_not_collide() {
    let g = render(&input(
        vec![chat(
            "c1",
            "Garden",
            Some("Garden"),
            T0,
            vec![msg("user", "x")],
            &["garden"],
        )],
        vec![],
    ));
    let f = files(&g);
    assert!(get(&f, "pages/Garden.md").contains("type:: project"));
    let chat_page = f
        .iter()
        .find(|(k, v)| k.starts_with("pages/Garden (") && v.contains("- **user**: x"))
        .unwrap();
    assert!(chat_page.1.contains("project:: [[Garden]]"));
    assert!(
        chat_page.1.contains("tags:: [[Garden]]"),
        "topic equal to a project reuses its page"
    );
    assert_eq!(f.keys().filter(|k| k.starts_with("pages/")).count(), 2);
}

#[test]
fn traversal_names_exact() {
    let name = |t: &str| -> String {
        let g = render(&input(vec![chat("c1", t, None, T0, vec![], &[])], vec![]));
        g.files
            .iter()
            .find(|f| f.path.starts_with("pages/"))
            .unwrap()
            .path
            .clone()
    };
    assert_eq!(name("../x"), "pages/x.md");
    assert_eq!(name("a/b"), "pages/a___b.md");
    assert_eq!(name(".hidden"), "pages/hidden.md");
    assert_eq!(name("con"), "pages/con_.md");
    assert_eq!(name("CON.txt"), "pages/CON.txt_.md");
    assert_eq!(name("a\\b\0c\u{7}"), "pages/abc.md");
    assert_eq!(name("x..y"), "pages/x.y.md");
    assert_eq!(name("   "), "pages/Untitled chat.md");
    assert_eq!(name("[[evil]]"), "pages/((evil)).md");
    assert_eq!(name("../../etc/passwd"), "pages/etc___passwd.md");
    assert_eq!(name("a/../b"), "pages/a___.___b.md");
}

#[test]
fn long_names_are_cut_on_char_boundaries() {
    let title = "é".repeat(200);
    let g = render(&input(
        vec![chat("c1", &title, None, T0, vec![], &[])],
        vec![],
    ));
    for f in &g.files {
        let file = f.path.strip_prefix("pages/").unwrap_or("");
        if !file.is_empty() {
            assert!(file.len() - 3 <= MAX_STEM_BYTES, "{}", f.path);
        }
    }
    // A clashing long name stays within the bound too.
    let g = render(&input(
        vec![
            chat("c1", &title, None, T0, vec![], &[]),
            chat("c2", &title, None, T0 + 1, vec![], &[]),
        ],
        vec![],
    ));
    for f in g.files.iter().filter(|f| f.path.starts_with("pages/")) {
        assert!(
            f.path.len() - "pages/".len() - 3 <= MAX_STEM_BYTES,
            "{}",
            f.path
        );
    }
    assert_eq!(
        g.files
            .iter()
            .filter(|f| f.path.starts_with("pages/"))
            .count(),
        2
    );
}

#[test]
fn oversize_message_and_page_are_cut_with_markers() {
    let big = "x".repeat(MAX_MESSAGE_BYTES * 2);
    let g = render(&input(
        vec![chat("c1", "Big", None, T0, vec![msg("user", &big)], &[])],
        vec![],
    ));
    let p = &files(&g)["pages/Big.md"];
    assert!(p.contains("  *[message truncated]*\n"));
    assert!(p.len() < MAX_MESSAGE_BYTES + 400);

    let msgs: Vec<ChatMessage> = (0..40)
        .map(|i| msg("user", &format!("{i} {}", "y".repeat(MAX_MESSAGE_BYTES))))
        .collect();
    let g = render(&input(
        vec![chat("c1", "Huge", None, T0, msgs, &[])],
        vec![],
    ));
    let page = g.files.iter().find(|f| f.path == "pages/Huge.md").unwrap();
    assert!(page.bytes.len() <= MAX_PAGE_BYTES);
    assert_eq!(g.truncated_pages, 1);
    let s = String::from_utf8(page.bytes.clone()).unwrap();
    assert!(
        s.lines()
            .last()
            .unwrap()
            .contains("further entries omitted"),
        "{}",
        &s[s.len() - 120..]
    );
    assert!(
        g.files.iter().any(|f| f.path == "journals/2026_11_18.md"),
        "the rest of the graph still renders"
    );
}

#[test]
fn journal_day_boundaries_are_utc() {
    let end = 1_795_046_399_999; // 2026-11-18T23:59:59.999Z
    let g = render(&input(
        vec![
            chat("a", "Late", None, end, vec![], &[]),
            chat("b", "Next", None, end + 1, vec![], &[]),
            chat("c", "Early", None, end - 86_399_999, vec![], &[]), // 2026-11-18T00:00:00.000Z
            chat("d", "Before", None, end - 86_400_000, vec![], &[]), // 2026-11-17T23:59:59.999Z
            chat("e", "Epoch", None, -5, vec![], &[]),
        ],
        vec![],
    ));
    let f = files(&g);
    assert_eq!(get(&f, "journals/2026_11_17.md"), "- [[Before]]\n");
    assert_eq!(
        get(&f, "journals/2026_11_18.md"),
        "- [[Early]]\n- [[Late]]\n"
    );
    assert_eq!(get(&f, "journals/2026_11_19.md"), "- [[Next]]\n");
    assert_eq!(get(&f, "journals/1970_01_01.md"), "- [[Epoch]]\n");
    assert!(get(&f, "pages/Epoch.md").contains("created:: 1970-01-01T00:00:00Z"));
}

#[test]
fn leap_day_and_far_future() {
    let g = render(&input(
        vec![
            chat("a", "Leap", None, 1_709_164_800_000, vec![], &[]),
            chat("b", "Far", None, i64::MAX, vec![], &[]),
        ],
        vec![],
    ));
    let f = files(&g);
    assert!(f.contains_key("journals/2024_02_29.md"));
    assert!(f.contains_key("journals/9999_12_31.md"));
}

#[test]
fn bounds_on_tags_and_counts() {
    let topics: Vec<String> = (0..100).map(|i| format!("t{i}")).collect();
    let refs: Vec<&str> = topics.iter().map(String::as_str).collect();
    let long = "z".repeat(500);
    let mut t = refs.clone();
    t.insert(0, &long);
    let g = render(&input(
        vec![chat("a", "Tags", None, T0, vec![], &t)],
        vec![],
    ));
    let f = files(&g);
    let line = get(&f, "pages/Tags.md")
        .lines()
        .find(|l| l.starts_with("tags::"))
        .unwrap()
        .to_string();
    assert_eq!(line.matches("[[").count(), MAX_TAGS);
    assert!(line.contains(&format!("[[{}]]", "z".repeat(MAX_TAG_CHARS))));

    let many: Vec<Chat> = (0..MAX_CHATS + 3)
        .map(|i| {
            chat(
                &format!("id{i}"),
                &format!("c{i}"),
                None,
                i as i64,
                vec![],
                &[],
            )
        })
        .collect();
    let g = render(&input(many, vec![]));
    assert_eq!(g.dropped_chats, 3);
}

#[derive(Default)]
struct Mem {
    files: BTreeMap<String, Vec<u8>>,
    fail: Vec<String>,
}
impl GraphStore for Mem {
    fn write(&mut self, p: &str, b: &[u8]) -> Result<(), StoreError> {
        if self.fail.iter().any(|f| f == p) {
            return Err(StoreError);
        }
        self.files.insert(p.into(), b.to_vec());
        Ok(())
    }
    fn create_new(&mut self, p: &str, b: &[u8]) -> Result<Created, StoreError> {
        if self.files.contains_key(p) {
            return Ok(Created::AlreadyExists);
        }
        self.write(p, b).map(|()| Created::Written)
    }
}

#[test]
fn writer_skips_existing_stubs_and_survives_a_failure() {
    let g = render(&input(
        vec![chat("c1", "A", None, T0, vec![msg("user", "x")], &["soil"])],
        vec![],
    ));
    let mut m = Mem::default();
    m.files.insert("pages/soil.md".into(), b"mine".to_vec());
    m.fail.push("pages/A.md".into());
    let r = write_graph(&mut m, &g);
    assert_eq!(
        r,
        WriteReport {
            written: 1,
            skipped_existing: 1,
            rejected: 0,
            failed: 1
        }
    );
    assert_eq!(m.files["pages/soil.md"], b"mine");
    assert!(m.files.contains_key("journals/2026_11_18.md"));
}

#[test]
fn writer_rejects_bad_paths() {
    let g = GraphOutput {
        files: [
            "../x.md",
            "pages/a/b.md",
            "pages/.h.md",
            "other/x.md",
            "pages/x.txt",
            "pages/..md",
            "/pages/x.md",
        ]
        .iter()
        .map(|p| GraphFile {
            path: p.to_string(),
            bytes: vec![],
            only_if_absent: false,
        })
        .collect(),
        ..Default::default()
    };
    let mut m = Mem::default();
    let r = write_graph(&mut m, &g);
    assert_eq!(r.rejected, 7);
    assert!(m.files.is_empty());
}

#[test]
fn every_output_path_is_valid_for_hostile_input() {
    let titles = [
        "",
        ".",
        "..",
        "/",
        "\\",
        "a/../b",
        "%2e%2e",
        "CON",
        "aux.md",
        "a:b",
        "x\u{202e}y",
        "\u{0}",
        "💥",
        "é\u{301}",
    ];
    let chats: Vec<Chat> = titles
        .iter()
        .enumerate()
        .map(|(i, t)| {
            chat(
                &format!("id{i}"),
                t,
                Some(t),
                T0 + i as i64,
                vec![msg("user", t)],
                &[t],
            )
        })
        .collect();
    let g = render(&input(
        chats,
        vec![Project {
            name: "../p".into(),
            chat_ids: vec!["id1".into()],
        }],
    ));
    let mut seen = std::collections::HashSet::new();
    for f in &g.files {
        assert!(valid_output_path(&f.path), "{}", f.path);
        assert!(portable_output_path(&f.path), "{}", f.path);
        assert!(
            seen.insert(f.path.to_lowercase()),
            "duplicate/case-clash {}",
            f.path
        );
    }
}

#[test]
fn errors_and_reports_carry_no_content() {
    assert_eq!(format!("{:?}", StoreError), "StoreError");
}

/// FNV-1a 64, as names.rs derives clash suffixes.
fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The `[[name]]` links of a page body.
fn links(body: &str) -> Vec<String> {
    body.split("[[")
        .skip(1)
        .filter_map(|r| r.split_once("]]").map(|(n, _)| n.to_owned()))
        .collect()
}

/// #3073: when every preferred candidate of a chat's name (the plain name, each hash suffix and
/// the final fallback) already belongs to another page, the chat still gets a page of its own:
/// no page replaces another and every journal backlink leads to its own page.
#[test]
fn every_page_and_backlink_survives_when_every_candidate_is_taken() {
    let h = fnv("qa-late");
    let mut taken = vec!["T".to_owned()];
    taken.push(format!("T ({:08x})", h & 0xffff_ffff));
    taken.push(format!("T ({h:016x})"));
    taken.extend((2..64).map(|n| format!("T ({h:016x}-{n})")));
    taken.push(format!("page {h:016x}"));
    let mut chats: Vec<Chat> = taken
        .iter()
        .enumerate()
        .map(|(i, t)| {
            chat(
                &format!("qa-{i}"),
                t,
                None,
                T0 + i as i64,
                vec![msg("user", t)],
                &[],
            )
        })
        .collect();
    chats.push(chat(
        "qa-late",
        "T",
        None,
        T0 + 1000,
        vec![msg("user", "late")],
        &[],
    ));
    let total = chats.len();
    let g = render(&input(chats, vec![]));
    let f = files(&g);
    let pages: Vec<(&String, &String)> =
        f.iter().filter(|(p, _)| p.starts_with("pages/")).collect();
    assert_eq!(pages.len(), total, "a page was replaced");
    let mut titles = std::collections::HashSet::new();
    for (path, body) in &pages {
        let stem = path
            .strip_prefix("pages/")
            .unwrap()
            .strip_suffix(".md")
            .unwrap();
        assert!(stem.len() <= MAX_STEM_BYTES);
        let title = body
            .lines()
            .next()
            .unwrap()
            .strip_prefix("title:: ")
            .unwrap();
        assert!(titles.insert(title.to_owned()), "two pages named {title}");
    }
    // Each journal line links one page, and each chat's page holds that chat's own message.
    let journal = get(&f, "journals/2026_11_18.md");
    let linked = links(journal);
    assert_eq!(linked.len(), total);
    let unique: std::collections::HashSet<&String> = linked.iter().collect();
    assert_eq!(unique.len(), total, "two backlinks lead to one page");
    for name in &linked {
        assert!(titles.contains(name), "backlink to a missing page {name}");
    }
    let late = pages
        .iter()
        .find(|(_, b)| b.contains("- **user**: late\n"))
        .unwrap();
    assert!(late.0.starts_with("pages/page "), "{}", late.0);
}

/// A unique graph root under the system temp folder, removed on drop (no dev-dependencies).
struct Root(std::path::PathBuf);
impl Root {
    fn new(tag: &str) -> Self {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "qa-graph-{tag}-{}-{n}-{:x}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&p).unwrap();
        Root(p)
    }
}
impl Drop for Root {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A store that lets another writer make the topic page right before its own atomic create, the
/// window in which the old `exists` then `write` pair replaced it.
struct Racing {
    inner: DirStore,
    root: std::path::PathBuf,
}
impl GraphStore for Racing {
    fn write(&mut self, p: &str, b: &[u8]) -> Result<(), StoreError> {
        self.inner.write(p, b)
    }
    fn create_new(&mut self, p: &str, b: &[u8]) -> Result<Created, StoreError> {
        std::fs::write(self.root.join(p), b"mine, made concurrently").unwrap();
        self.inner.create_new(p, b)
    }
}

/// #3072: a topic page another writer makes while the graph is written is kept.
#[test]
fn a_topic_page_made_concurrently_is_preserved() {
    let root = Root::new("race");
    let g = render(&input(
        vec![chat("c1", "A", None, T0, vec![msg("user", "x")], &["soil"])],
        vec![],
    ));
    std::fs::create_dir(root.0.join("pages")).unwrap();
    let mut store = Racing {
        inner: DirStore::new(&root.0).unwrap(),
        root: root.0.clone(),
    };
    let r = write_graph(&mut store, &g);
    assert_eq!(r.skipped_existing, 1, "{r:?}");
    assert_eq!(r.written, 2, "{r:?}");
    assert_eq!(
        std::fs::read(root.0.join("pages/soil.md")).unwrap(),
        b"mine, made concurrently"
    );
    assert!(std::fs::read_to_string(root.0.join("pages/A.md"))
        .unwrap()
        .starts_with("title:: A\n"));
    // No temporary file is left behind.
    for dir in ["pages", "journals"] {
        for e in std::fs::read_dir(root.0.join(dir)).unwrap() {
            let name = e.unwrap().file_name();
            assert!(!name.to_string_lossy().ends_with(".tmp"), "{name:?}");
        }
    }
}

/// #3072: writers racing to create one topic page: exactly one makes it, whole, and the rest are
/// told it already exists.
#[test]
fn racing_creates_make_one_whole_page() {
    let root = Root::new("threads");
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
    let handles: Vec<_> = (0..8u8)
        .map(|i| {
            let (dir, barrier) = (root.0.clone(), std::sync::Arc::clone(&barrier));
            std::thread::spawn(move || {
                let mut store = DirStore::new(dir).unwrap();
                let body = vec![b'a' + i; 64 * 1024];
                barrier.wait();
                (i, store.create_new("pages/soil.md", &body).unwrap())
            })
        })
        .collect();
    let results: Vec<(u8, Created)> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    let winners: Vec<u8> = results
        .iter()
        .filter(|(_, c)| *c == Created::Written)
        .map(|(i, _)| *i)
        .collect();
    assert_eq!(winners.len(), 1, "{results:?}");
    let body = std::fs::read(root.0.join("pages/soil.md")).unwrap();
    assert_eq!(body, vec![b'a' + winners[0]; 64 * 1024]);
}

/// #3072: the store stays under its root and refuses non-portable names.
#[test]
fn the_dir_store_stays_under_its_root() {
    let root = Root::new("confine");
    let outside = Root::new("outside");
    let mut store = DirStore::new(&root.0).unwrap();
    for bad in [
        "../x.md",
        "pages/../x.md",
        "pages/a/b.md",
        "pages/.h.md",
        "pages/a:b.md",
        "pages/a .md",
        "pages/a..md",
        "pages/con.md",
        "pages/x\u{202e}y.md",
        "other/x.md",
    ] {
        assert_eq!(store.write(bad, b"x"), Err(StoreError), "{bad}");
        assert_eq!(store.create_new(bad, b"x"), Err(StoreError), "{bad}");
    }
    let long = format!("pages/{}.md", "a".repeat(MAX_STEM_BYTES + 1));
    assert_eq!(store.write(&long, b"x"), Err(StoreError));
    assert!(store
        .write(&format!("pages/{}.md", "a".repeat(MAX_STEM_BYTES)), b"x")
        .is_ok());
    assert!(store.write("pages/con_.md", b"x").is_ok());
    assert!(store.write("pages/aux.md_ (2bb83368).md", b"x").is_ok());
    assert_eq!(
        store.write("pages/aux.md (2bb83368).md", b"x"),
        Err(StoreError)
    );
    // A link in place of the folder is refused, never followed.
    std::os::unix::fs::symlink(&outside.0, root.0.join("journals")).unwrap();
    assert_eq!(store.write("journals/2026_11_18.md", b"x"), Err(StoreError));
    assert_eq!(
        store.create_new("journals/2026_11_18.md", b"x"),
        Err(StoreError)
    );
    assert_eq!(std::fs::read_dir(&outside.0).unwrap().count(), 0);
    // A link at a file's name: create_new leaves it (and its target), write replaces the link.
    let target = outside.0.join("target.md");
    std::fs::write(&target, b"outside").unwrap();
    std::os::unix::fs::symlink(&target, root.0.join("pages/link.md")).unwrap();
    assert_eq!(
        store.create_new("pages/link.md", b"x"),
        Ok(Created::AlreadyExists)
    );
    store.write("pages/link.md", b"inside").unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"outside");
    assert!(!std::fs::symlink_metadata(root.0.join("pages/link.md"))
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(
        std::fs::read(root.0.join("pages/link.md")).unwrap(),
        b"inside"
    );
    // A root that is a link is refused.
    let linked_root = outside.0.join("root-link");
    std::os::unix::fs::symlink(&root.0, &linked_root).unwrap();
    assert!(DirStore::new(&linked_root).is_err());
}
