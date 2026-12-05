#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
//! The reader on synthetic graphs: link resolution, backlinks, journal, ordering, every limit,
//! user blocks before Noevia blocks, path safety and skipped files. Fixtures are synthetic.

use chat_graph_writer::*;
use std::fs;
use std::path::Path;

const T0: i64 = 1_794_968_700_000; // 2026-11-18T02:25:00Z (journal 2026_11_18)
const DAY: i64 = 86_400_000;

fn put(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn listing(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) {
        for e in fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            out.push(p.strip_prefix(base).unwrap().to_string_lossy().into_owned());
            if p.is_dir() {
                walk(&p, base, out);
            }
        }
    }
    walk(root, root, &mut out);
    out.sort();
    out
}

fn chat(id: &str, title: &str, project: Option<&str>, topics: &[&str], text: &str) -> Chat {
    Chat {
        id: id.into(),
        title: title.into(),
        previous_title: None,
        project: project.map(|p| ProjectRef {
            id: "p1".into(),
            name: p.into(),
        }),
        topics: topics.iter().map(|t| t.to_string()).collect(),
        created_ms: T0,
        updated_ms: T0,
        messages: vec![ChatMessage {
            id: "m1".into(),
            role: "user".into(),
            text: text.into(),
        }],
    }
}

fn read(root: &Path, target: &Target, today: i64, limits: &ReadLimits) -> GraphContext {
    GraphReader::open(root)
        .unwrap()
        .read_context(target, today, limits)
        .unwrap()
}

fn chat_target(id: &str) -> Target {
    Target::Chat {
        id: id.into(),
        title: None,
    }
}

fn names(ctx: &GraphContext) -> Vec<(Relation, String)> {
    ctx.pages
        .iter()
        .map(|p| (p.relation, p.name.clone()))
        .collect()
}

/// A graph: chat `c1` "Tomato blight" in project "Garden plan" with topics, user pages around it.
fn garden(root: &Path) {
    let w = GraphWriter::open(root).unwrap();
    w.write_chat(&chat(
        "c1",
        "Tomato blight",
        Some("Garden plan"),
        &["soil", "Zinnias"],
        "what is wrong with my tomatoes",
    ))
    .unwrap();
    w.write_project(&Project {
        id: "p1".into(),
        name: "Garden plan".into(),
        created_ms: T0,
        updated_ms: T0,
        chats: vec![ChatRef {
            id: "c1".into(),
            title: "Tomato blight".into(),
        }],
    })
    .unwrap();
}

#[test]
fn current_page_links_backlinks_and_journal_in_order() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    garden(root);
    // The user's own pages: the topic "Soil" (a direct link, written in other case), and two
    // notes that link back to the chat.
    put(
        root,
        "pages/Soil.md",
        "- Clay holds water.\n- Add compost.\n",
    );
    put(root, "pages/Zinnias.md", "- Plant late.\n");
    put(
        root,
        "pages/Notes B.md",
        "- see [[tomato BLIGHT]] for the cure\n",
    );
    put(
        root,
        "pages/Notes A.md",
        "- spotted again, [[Tomato blight]]\n",
    );
    put(root, "pages/Unrelated.md", "- nothing here\n");
    put(
        root,
        "journals/2026_11_10.md",
        "- tried copper spray on [[Tomato blight]]\n",
    );
    put(root, "journals/2026_11_12.md", "- unrelated day\n");
    put(
        root,
        "journals/2026_11_17.md",
        "- [[Tomato blight]]\n  noevia-owned:: c-0000\n",
    );
    put(
        root,
        "journals/2026_11_05.md",
        "- [[tomato blight]] first symptoms\n",
    );

    let ctx = read(root, &chat_target("c1"), T0, &ReadLimits::default());
    assert_eq!(
        names(&ctx),
        vec![
            (Relation::Current, "Tomato blight".to_string()),
            // direct links: file-name order, case-insensitive
            (Relation::Link, "Garden plan".to_string()),
            (Relation::Link, "Soil".to_string()),
            (Relation::Link, "Zinnias".to_string()),
            // backlinks: pages by name, then journals newest first; Noevia's own journal line
            // (2026_11_17) and the unrelated pages are not backlinks
            (Relation::Backlink, "Notes A".to_string()),
            (Relation::Backlink, "Notes B".to_string()),
            (Relation::Backlink, "2026-11-10".to_string()),
            (Relation::Backlink, "2026-11-05".to_string()),
            // today's journal: the chat's day
            (Relation::Journal, "2026-11-18".to_string()),
        ]
    );
    let soil = &ctx.pages[2];
    assert_eq!(soil.user_blocks, vec!["Clay holds water.", "Add compost."]);
    assert!(soil.noevia_blocks.is_empty());
    let journal = ctx.pages.last().unwrap();
    assert_eq!(journal.noevia_blocks, vec!["[[Tomato blight]]"]);
    assert_eq!(ctx.skipped, 0);
    assert!(!ctx.scan_truncated);
    assert_eq!(
        ctx.total_bytes,
        ctx.pages.iter().map(|p| p.bytes).sum::<usize>()
    );
}

#[test]
fn project_page_lists_its_chats_as_links_and_the_chat_sees_the_project() {
    let tmp = tempfile::tempdir().unwrap();
    garden(tmp.path());
    let ctx = read(
        tmp.path(),
        &Target::Project {
            id: "p1".into(),
            name: None,
        },
        T0 + 5 * DAY,
        &ReadLimits::default(),
    );
    // The project's `- [[Tomato blight]]` block links to the chat; the chat's `project::`
    // property links back, so the chat page is both: it is listed once, as a link.
    assert_eq!(
        names(&ctx),
        vec![
            (Relation::Current, "Garden plan".to_string()),
            (Relation::Link, "Tomato blight".to_string()),
        ]
    );
}

#[test]
fn links_come_from_links_properties_tags_and_plain_values_but_not_code() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(
        root,
        "pages/Cur.md",
        "title:: Cur\ntype:: chat\nnoevia-chat:: aaaa\nproject:: [[Proj One]]\ntags:: plain tag, #hashed, [[Bracketed]]\n\n\
         - a [[Inline]] link and a #word and #[[Spaced Tag]]\n\
         - `[[InCode]]` and ```not [[Fenced]]``` inline\n\
         - ```\n  [[InFence]]\n  ```\n\
         - namespaced [[work/Alpha: beta]]\n",
    );
    for n in [
        "Proj One",
        "plain tag",
        "hashed",
        "Bracketed",
        "Inline",
        "word",
        "Spaced Tag",
        "InCode",
        "Fenced",
        "InFence",
    ] {
        put(root, &format!("pages/{n}.md"), "- x\n");
    }
    put(root, "pages/work___Alpha%3A beta.md", "- ns\n");
    let ctx = read(
        root,
        &Target::Page { name: "cur".into() },
        T0,
        &ReadLimits::default(),
    );
    let linked: Vec<String> = ctx
        .pages
        .iter()
        .filter(|p| p.relation == Relation::Link)
        .map(|p| p.name.clone())
        .collect();
    assert_eq!(
        linked,
        vec![
            "Bracketed",
            "hashed",
            "Inline",
            "plain tag",
            "Proj One",
            "Spaced Tag",
            "word",
            "work/Alpha: beta",
        ]
    );
}

#[test]
fn user_blocks_come_before_noevia_blocks_and_children_of_noevia_blocks_are_the_users() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(
        root,
        "pages/Mixed.md",
        "title:: Mixed\ntype:: chat\nnoevia-chat:: bbbb\ncreated:: 2026-11-18T02:25:00Z\nalias:: my alias\n\n\
         - **user**: first noevia message\n  noevia-owned:: m-1\n  more noevia text\n\t- my note on message one\n\
         - my own thought\n\
         - **assistant**: second\n  noevia-owned:: m-2\n",
    );
    let ctx = read(
        root,
        &Target::Page {
            name: "Mixed".into(),
        },
        T0,
        &ReadLimits::default(),
    );
    let p = &ctx.pages[0];
    assert_eq!(p.title, "Mixed");
    assert_eq!(
        p.user_blocks,
        vec![
            "alias:: my alias",
            "my note on message one",
            "my own thought"
        ]
    );
    assert_eq!(
        p.noevia_blocks,
        vec![
            "**user**: first noevia message\nmore noevia text",
            "**assistant**: second"
        ]
    );
    // No ownership mark and no Noevia page property reaches the context.
    let all = format!("{:?}", p);
    assert!(!all.contains("noevia-owned") && !all.contains("noevia-chat"));
}

#[test]
fn truncation_keeps_user_blocks_and_drops_noevia_blocks_first() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut page = String::from("title:: T\n\n- **user**: ");
    page.push_str(&"n".repeat(500));
    page.push_str("\n  noevia-owned:: m-1\n- user note ");
    page.push_str(&"u".repeat(300));
    page.push('\n');
    put(root, "pages/T.md", &page);
    let limits = ReadLimits {
        max_page_bytes: 400,
        ..ReadLimits::default()
    };
    let ctx = read(root, &Target::Page { name: "T".into() }, T0, &limits);
    let p = &ctx.pages[0];
    assert_eq!(p.user_blocks.len(), 1);
    assert!(p.user_blocks[0].starts_with("user note "));
    assert_eq!(p.user_blocks[0].len(), 310);
    // The Noevia block only gets what is left of the page limit and is cut.
    assert_eq!(p.noevia_blocks.len(), 1);
    assert!(p.truncated);
    assert!(p.bytes <= 400, "{}", p.bytes);
    assert_eq!(p.bytes, 400);
}

#[test]
fn page_limit_counts_every_page_and_keeps_the_journal() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut body = String::from("title:: Hub\n\n");
    for i in 0..10 {
        body.push_str(&format!("- [[Leaf {i:02}]]\n"));
        put(root, &format!("pages/Leaf {i:02}.md"), "- leaf text\n");
    }
    put(root, "pages/Hub.md", &body);
    put(root, "journals/2026_11_18.md", "- today's note\n");
    let limits = ReadLimits {
        max_pages: 4,
        ..ReadLimits::default()
    };
    let ctx = read(root, &Target::Page { name: "Hub".into() }, T0, &limits);
    assert_eq!(
        names(&ctx),
        vec![
            (Relation::Current, "Hub".to_string()),
            (Relation::Link, "Leaf 00".to_string()),
            (Relation::Link, "Leaf 01".to_string()),
            (Relation::Journal, "2026-11-18".to_string()),
        ]
    );
    assert_eq!(ctx.pages_omitted, 8);
    // Zero pages: nothing is read at all.
    let none = read(
        root,
        &Target::Page { name: "Hub".into() },
        T0,
        &ReadLimits {
            max_pages: 0,
            ..limits
        },
    );
    assert!(none.pages.is_empty());
}

#[test]
fn per_page_and_total_byte_limits_hold_and_the_journal_keeps_its_share() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let big = "x".repeat(900);
    let mut hub = String::from("title:: Hub\n\n- hub note\n");
    for i in 0..6 {
        hub.push_str(&format!("- [[Big {i}]]\n"));
        put(root, &format!("pages/Big {i}.md"), &format!("- {big}\n"));
    }
    put(root, "pages/Hub.md", &hub);
    put(
        root,
        "journals/2026_11_18.md",
        "- journal entry for today\n",
    );
    let limits = ReadLimits {
        max_page_bytes: 600,
        max_total_bytes: 2000,
        ..ReadLimits::default()
    };
    let ctx = read(root, &Target::Page { name: "Hub".into() }, T0, &limits);
    for p in &ctx.pages {
        assert!(p.bytes <= 600, "{} {}", p.name, p.bytes);
    }
    assert!(ctx.total_bytes <= 2000, "{}", ctx.total_bytes);
    // 2000 bytes: Hub (small) + journal (small) + the big pages until the room is gone.
    assert_eq!(ctx.pages.first().unwrap().relation, Relation::Current);
    let last = ctx.pages.last().unwrap();
    assert_eq!(last.relation, Relation::Journal);
    assert_eq!(last.user_blocks, vec!["journal entry for today"]);
    let big_pages = ctx
        .pages
        .iter()
        .filter(|p| p.name.starts_with("Big"))
        .count();
    assert!((2..6).contains(&big_pages), "{big_pages}");
    assert!(ctx.pages.iter().any(|p| p.truncated));
    assert!(ctx.pages_omitted >= 1);
}

#[test]
fn hard_ceilings_lower_absurd_limits() {
    let huge = ReadLimits {
        max_pages: usize::MAX,
        max_page_bytes: usize::MAX,
        max_total_bytes: usize::MAX,
        max_scan_files: usize::MAX,
        max_list_entries: usize::MAX,
        scan_head_bytes: usize::MAX,
        max_file_bytes: u64::MAX,
        max_read_bytes: usize::MAX,
    }
    .clamped();
    assert_eq!(huge.max_pages, reader::CEILING_MAX_PAGES);
    assert_eq!(huge.max_total_bytes, reader::CEILING_MAX_TOTAL_BYTES);
    assert_eq!(huge.max_scan_files, reader::CEILING_MAX_SCAN_FILES);
    assert_eq!(huge.max_list_entries, reader::CEILING_MAX_LIST_ENTRIES);
    assert_eq!(huge.max_file_bytes, reader::CEILING_MAX_FILE_BYTES);
    let d = ReadLimits::default();
    assert_eq!(d, d.clamped());
    assert_eq!(
        (d.max_pages, d.max_page_bytes, d.max_total_bytes),
        (12, 8192, 32768)
    );
}

#[test]
fn scan_cap_bounds_the_backlink_scan_and_says_so() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root, "pages/Target.md", "- the target\n");
    for i in 0..10 {
        put(root, &format!("pages/A{i}.md"), "- filler\n");
    }
    // Sorts after the first 5 files, so the capped scan never sees it.
    put(root, "pages/Z linker.md", "- [[Target]]\n");
    let capped = ReadLimits {
        max_scan_files: 5,
        ..ReadLimits::default()
    };
    let ctx = read(
        root,
        &Target::Page {
            name: "Target".into(),
        },
        T0,
        &capped,
    );
    assert!(ctx.scan_truncated);
    assert!(!ctx.pages.iter().any(|p| p.relation == Relation::Backlink));
    let full = read(
        root,
        &Target::Page {
            name: "Target".into(),
        },
        T0,
        &ReadLimits::default(),
    );
    assert!(!full.scan_truncated);
    assert_eq!(
        names(&full),
        vec![
            (Relation::Current, "Target".to_string()),
            (Relation::Backlink, "Z linker".to_string()),
        ]
    );
}

#[test]
fn scan_reads_only_the_head_of_each_page() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root, "pages/Target.md", "- the target\n");
    let mut late = "- filler line\n".repeat(100);
    late.push_str("- [[Target]] linked far down\n");
    put(root, "pages/Late linker.md", &late);
    put(
        root,
        "pages/Early linker.md",
        "- [[Target]] linked at once\n",
    );
    let limits = ReadLimits {
        scan_head_bytes: 512,
        ..ReadLimits::default()
    };
    let ctx = read(
        root,
        &Target::Page {
            name: "Target".into(),
        },
        T0,
        &limits,
    );
    let back: Vec<&str> = ctx
        .pages
        .iter()
        .filter(|p| p.relation == Relation::Backlink)
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(back, vec!["Early linker"]);
}

#[test]
fn oversized_and_non_utf8_files_are_skipped_not_fatal() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(
        root,
        "pages/Hub.md",
        "- [[Fine]]\n- [[Huge]]\n- [[Binary]]\n",
    );
    put(root, "pages/Fine.md", "- fine page\n");
    put(root, "pages/Huge.md", &format!("- {}\n", "h".repeat(5000)));
    fs::create_dir_all(root.join("pages")).unwrap();
    fs::write(
        root.join("pages/Binary.md"),
        [0xff, 0xfe, b'\n', 0xc3, 0x28],
    )
    .unwrap();
    let limits = ReadLimits {
        max_file_bytes: 4000,
        ..ReadLimits::default()
    };
    let ctx = read(root, &Target::Page { name: "Hub".into() }, T0, &limits);
    assert_eq!(
        names(&ctx),
        vec![
            (Relation::Current, "Hub".to_string()),
            (Relation::Link, "Fine".to_string()),
        ]
    );
    // Huge (oversized to include) and Binary (not UTF-8: refused by the scan as well as by the
    // read, but one file): two distinct files.
    assert_eq!(ctx.skipped, 2);
}

#[test]
fn only_the_first_read_window_of_an_included_page_is_parsed() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut page = String::new();
    for i in 0..200 {
        page.push_str(&format!("- block number {i:03}\n"));
    }
    put(root, "pages/Long.md", &page);
    let limits = ReadLimits {
        max_read_bytes: 100,
        ..ReadLimits::default()
    };
    let ctx = read(
        root,
        &Target::Page {
            name: "Long".into(),
        },
        T0,
        &limits,
    );
    let p = &ctx.pages[0];
    assert!(p.user_blocks.len() <= 5 && !p.user_blocks.is_empty());
    assert_eq!(p.user_blocks[0], "block number 000");
}

#[test]
fn a_chat_is_found_by_its_id_after_a_rename_and_without_a_title_hint() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    garden(root);
    let w = GraphWriter::open(root).unwrap();
    let mut c = chat(
        "c1",
        "Blight, solved",
        Some("Garden plan"),
        &[],
        "now it is solved",
    );
    c.previous_title = Some("Tomato blight".into());
    w.write_chat(&c).unwrap();
    let by_id = read(root, &chat_target("c1"), T0, &ReadLimits::default());
    assert_eq!(by_id.pages[0].relation, Relation::Current);
    assert_eq!(by_id.pages[0].name, "Blight, solved");
    // A stale or wrong title hint does not matter.
    let hinted = read(
        root,
        &Target::Chat {
            id: "c1".into(),
            title: Some("Tomato blight".into()),
        },
        T0,
        &ReadLimits::default(),
    );
    assert_eq!(names(&by_id), names(&hinted));
    // An unknown chat has no current page; today's journal is still returned.
    let none = read(root, &chat_target("nope"), T0, &ReadLimits::default());
    assert_eq!(
        names(&none),
        vec![(Relation::Journal, "2026-11-18".to_string())]
    );
}

#[test]
fn a_chat_page_beyond_the_scan_cap_is_found_through_its_title_hint() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let w = GraphWriter::open(root).unwrap();
    w.write_chat(&chat("zz", "Zebra chat", None, &[], "stripes"))
        .unwrap();
    for i in 0..6 {
        put(root, &format!("pages/Filler {i}.md"), "- filler\n");
    }
    let limits = ReadLimits {
        max_scan_files: 3,
        ..ReadLimits::default()
    };
    let by_id = read(root, &chat_target("zz"), T0, &limits);
    assert!(by_id.scan_truncated);
    assert!(by_id.pages.iter().all(|p| p.relation != Relation::Current));
    let hinted = read(
        root,
        &Target::Chat {
            id: "zz".into(),
            title: Some("zebra chat".into()),
        },
        T0,
        &limits,
    );
    assert_eq!(hinted.pages[0].relation, Relation::Current);
    assert_eq!(hinted.pages[0].name, "Zebra chat");
}

#[test]
fn journal_is_todays_utc_day_only_and_the_chat_page_is_not_confused_with_it() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    garden(root);
    put(root, "journals/2026_11_19.md", "- tomorrow's plans\n");
    let today = read(root, &chat_target("c1"), T0 + DAY, &ReadLimits::default());
    let j = today.pages.last().unwrap();
    assert_eq!(j.relation, Relation::Journal);
    assert_eq!(j.name, "2026-11-19");
    assert_eq!(j.user_blocks, vec!["tomorrow's plans"]);
    // A day with no journal file: no journal page.
    let empty = read(
        root,
        &chat_target("c1"),
        T0 + 30 * DAY,
        &ReadLimits::default(),
    );
    assert!(empty.pages.iter().all(|p| p.relation != Relation::Journal));
    // Today's journal is never also listed as a backlink.
    let again = read(root, &chat_target("c1"), T0, &ReadLimits::default());
    assert_eq!(
        again
            .pages
            .iter()
            .filter(|p| p.name == "2026-11-18")
            .count(),
        1
    );
}

#[test]
fn output_is_deterministic() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    garden(root);
    for i in 0..8 {
        put(
            root,
            &format!("pages/Back {i}.md"),
            "- [[Tomato blight]] again\n",
        );
        put(root, &format!("pages/Soil{i}.md"), "- soil\n");
    }
    let a = read(root, &chat_target("c1"), T0, &ReadLimits::default());
    let b = read(root, &chat_target("c1"), T0, &ReadLimits::default());
    assert_eq!(a, b);
}

#[test]
fn reading_never_writes_or_creates_anything() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    // An empty graph: no pages/ or journals/ folder, no lock file.
    let before = listing(root);
    let ctx = read(root, &chat_target("c1"), T0, &ReadLimits::default());
    assert!(ctx.pages.is_empty());
    assert_eq!(listing(root), before);
    // A populated one: nothing changes, nothing is added.
    garden(root);
    let before = listing(root);
    let bytes: Vec<Vec<u8>> = before
        .iter()
        .filter(|f| f.ends_with(".md"))
        .map(|f| fs::read(root.join(f)).unwrap())
        .collect();
    read(root, &chat_target("c1"), T0, &ReadLimits::default());
    assert_eq!(listing(root), before);
    let after: Vec<Vec<u8>> = before
        .iter()
        .filter(|f| f.ends_with(".md"))
        .map(|f| fs::read(root.join(f)).unwrap())
        .collect();
    assert_eq!(bytes, after);
}

#[test]
fn link_names_cannot_leave_the_graph() {
    let tmp = tempfile::tempdir().unwrap();
    let outer = tmp.path();
    let root = outer.join("tenant-a");
    fs::create_dir_all(&root).unwrap();
    put(outer, "secret.md", "- other tenant's secret\n");
    put(&root, "pages/secret.md", "- my own page\n");
    put(
        &root,
        "pages/Hub.md",
        "- [[../secret]] [[..\\..\\secret]] [[/etc/passwd]] [[..]] [[.]]\n",
    );
    let ctx = read(
        &root,
        &Target::Page { name: "Hub".into() },
        T0,
        &ReadLimits::default(),
    );
    let text = format!("{ctx:?}");
    assert!(!text.contains("other tenant"), "{text}");
    // `../secret` is cleaned to the in-graph name `secret`: its own page, never the file above.
    assert!(ctx
        .pages
        .iter()
        .any(|p| p.user_blocks == vec!["my own page"]));
    // A target name with separators or dots is cleaned the same way.
    for name in ["../secret", "..", "/", "a/../../secret", ""] {
        let c = read(
            &root,
            &Target::Page { name: name.into() },
            T0,
            &ReadLimits::default(),
        );
        assert!(!format!("{c:?}").contains("other tenant"));
    }
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    #[test]
    fn symlinked_root_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("real");
        fs::create_dir_all(real.join("pages")).unwrap();
        let link = tmp.path().join("link");
        symlink(&real, &link).unwrap();
        assert_eq!(
            GraphReader::open(&link).err(),
            Some(GraphError::RootInvalid)
        );
        assert_eq!(
            GraphReader::open(&tmp.path().join("missing")).err(),
            Some(GraphError::RootInvalid)
        );
    }

    #[test]
    fn symlinked_pages_and_journals_are_never_followed() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        put(outside.path(), "Hub.md", "- outside hub\n");
        put(outside.path(), "2026_11_18.md", "- outside journal\n");
        let root = tmp.path();
        put(root, "pages/Hub.md", "- [[Secret]] [[Dir]] [[Linked]]\n");
        put(outside.path(), "secret-file.md", "- outside secret\n");
        symlink(
            outside.path().join("secret-file.md"),
            root.join("pages/Secret.md"),
        )
        .unwrap();
        fs::create_dir(root.join("pages/Dir.md")).unwrap();
        put(root, "pages/Linked.md", "- outside via hard link\n");
        // A hard link to a file outside the graph.
        fs::remove_file(root.join("pages/Linked.md")).unwrap();
        fs::hard_link(
            outside.path().join("secret-file.md"),
            root.join("pages/Linked.md"),
        )
        .unwrap();
        // A symlinked journal file.
        fs::create_dir_all(root.join("journals")).unwrap();
        symlink(
            outside.path().join("2026_11_18.md"),
            root.join("journals/2026_11_18.md"),
        )
        .unwrap();

        let ctx = read(
            root,
            &Target::Page { name: "Hub".into() },
            T0,
            &ReadLimits::default(),
        );
        let text = format!("{ctx:?}");
        assert!(!text.contains("outside"), "{text}");
        assert_eq!(names(&ctx), vec![(Relation::Current, "Hub".to_string())]);
        assert!(ctx.skipped >= 3, "{}", ctx.skipped);
        // The outside files are untouched.
        assert_eq!(
            fs::read_to_string(outside.path().join("secret-file.md")).unwrap(),
            "- outside secret\n"
        );
    }

    #[test]
    fn symlinked_folders_are_skipped_as_a_whole() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        put(outside.path(), "Hub.md", "- [[Other]]\n- outside page\n");
        put(outside.path(), "2026_11_18.md", "- outside journal\n");
        let root = tmp.path();
        symlink(outside.path(), root.join("pages")).unwrap();
        symlink(outside.path(), root.join("journals")).unwrap();
        let ctx = read(
            root,
            &Target::Page { name: "Hub".into() },
            T0,
            &ReadLimits::default(),
        );
        assert!(ctx.pages.is_empty());
        assert!(ctx.skipped >= 2);
    }

    #[test]
    fn an_unreadable_file_is_skipped_and_the_rest_is_read() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        put(root, "pages/Hub.md", "- [[Locked]] [[Open]]\n");
        put(root, "pages/Locked.md", "- locked text\n");
        put(root, "pages/Open.md", "- open text\n");
        put(root, "journals/2026_11_18.md", "- journal text\n");
        let locked = root.join("pages/Locked.md");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read(&locked).is_ok() {
            // Running as a user that ignores file modes (root): nothing to test.
            return;
        }
        let ctx = read(
            root,
            &Target::Page { name: "Hub".into() },
            T0,
            &ReadLimits::default(),
        );
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            names(&ctx),
            vec![
                (Relation::Current, "Hub".to_string()),
                (Relation::Link, "Open".to_string()),
                (Relation::Journal, "2026-11-18".to_string()),
            ]
        );
        assert!(ctx.skipped >= 1);
    }
}

#[test]
fn a_file_refused_by_the_scan_and_again_by_the_read_is_skipped_once() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root, "pages/Hub.md", "- [[Binary]]\n");
    fs::write(
        root.join("pages/Binary.md"),
        [0xff, 0xfe, b'\n', 0xc3, 0x28],
    )
    .unwrap();
    let ctx = read(
        root,
        &Target::Page { name: "Hub".into() },
        T0,
        &ReadLimits::default(),
    );
    assert_eq!(names(&ctx), vec![(Relation::Current, "Hub".to_string())]);
    assert_eq!(ctx.skipped, 1);
    // The same graph read twice does not accumulate anything.
    let again = read(
        root,
        &Target::Page { name: "Hub".into() },
        T0,
        &ReadLimits::default(),
    );
    assert_eq!(again.skipped, 1);
}

#[test]
fn a_folder_listing_stops_at_the_entry_cap_and_says_so() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    put(root, "pages/Hub.md", "- hub\n");
    for i in 0..20 {
        put(root, &format!("pages/A{i}.md"), "- filler\n");
    }
    let target = Target::Page { name: "Hub".into() };
    // Nothing is read past the cap: with room for 0 entries no page is seen at all.
    let none = ReadLimits {
        max_list_entries: 0,
        ..ReadLimits::default()
    };
    let ctx = read(root, &target, T0, &none);
    assert!(ctx.scan_truncated);
    assert!(ctx.pages.is_empty());
    // The page count of a capped listing is bounded by the cap.
    put(
        root,
        "pages/Hub.md",
        &(0..20).map(|i| format!("- [[A{i}]]\n")).collect::<String>(),
    );
    let few = ReadLimits {
        max_list_entries: 5,
        ..ReadLimits::default()
    };
    let ctx = read(root, &target, T0, &few);
    assert!(ctx.scan_truncated);
    assert!(ctx.pages.len() <= 5, "{}", ctx.pages.len());
    // The default cap leaves a small graph whole.
    let ctx = read(root, &target, T0, &ReadLimits::default());
    assert!(!ctx.scan_truncated);
    assert_eq!(ctx.pages.len(), 12);
}

#[test]
fn multi_byte_text_is_cut_on_a_character_boundary_at_the_page_and_total_limits() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let cjk = "日本語の長い文章".repeat(30);
    let emoji = "😀🌱🍅🧑\u{200d}🌾".repeat(30);
    put(root, "pages/Hub.md", "- [[Wide]] [[Emoji]]\n");
    put(root, "pages/Wide.md", &format!("- {cjk}\n- second {cjk}\n"));
    put(
        root,
        "pages/Emoji.md",
        &format!("- {emoji}\n- second {emoji}\n"),
    );
    let target = Target::Page { name: "Hub".into() };

    // Per-page limit: every size, including those that land inside a 3- or 4-byte character.
    for max_page_bytes in 64..=200 {
        let limits = ReadLimits {
            max_page_bytes,
            ..ReadLimits::default()
        };
        let ctx = read(root, &target, T0, &limits);
        assert_eq!(ctx.pages.len(), 3, "{max_page_bytes}");
        for p in &ctx.pages {
            check_cut(p, &cjk, &emoji, max_page_bytes);
        }
    }
    // Total limit: the room left for the last pages shrinks through every byte offset.
    for max_total_bytes in 100..=400 {
        let limits = ReadLimits {
            max_total_bytes,
            ..ReadLimits::default()
        };
        let ctx = read(root, &target, T0, &limits);
        assert!(ctx.total_bytes <= max_total_bytes, "{max_total_bytes}");
        assert_eq!(
            ctx.total_bytes,
            ctx.pages.iter().map(|p| p.bytes).sum::<usize>()
        );
        for p in &ctx.pages {
            check_cut(p, &cjk, &emoji, max_total_bytes);
        }
    }
}

/// A page's counted bytes are its title and blocks, within `limit`; every block is whole or a
/// prefix of the source text (never a lossy, half-cut character).
fn check_cut(p: &ContextPage, cjk: &str, emoji: &str, limit: usize) {
    let counted: usize = p.title.len()
        + p.user_blocks
            .iter()
            .chain(&p.noevia_blocks)
            .map(String::len)
            .sum::<usize>();
    assert_eq!(counted, p.bytes, "{}", p.name);
    assert!(p.bytes <= limit, "{} {} > {limit}", p.name, p.bytes);
    for b in p.user_blocks.iter().chain(&p.noevia_blocks) {
        assert!(!b.contains('\u{fffd}'), "{b:?}");
        let src = match p.name.as_str() {
            "Wide" => cjk,
            "Emoji" => emoji,
            _ => continue,
        };
        let body = b.strip_prefix("second ").unwrap_or(b);
        assert!(src.starts_with(body), "{b:?}");
    }
}
