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
        .trim_start()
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
    fn exists(&self, p: &str) -> bool {
        self.files.contains_key(p)
    }
    fn write(&mut self, p: &str, b: &[u8]) -> Result<(), StoreError> {
        if self.fail.iter().any(|f| f == p) {
            return Err(StoreError);
        }
        self.files.insert(p.into(), b.to_vec());
        Ok(())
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
