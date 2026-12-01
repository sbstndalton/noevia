//! noevia#2990: the in-app leaves build whole intermediate texts before they clip. With the 8 000-unit cap on what is shown, a very
//! large file or hit must not be copied whole (twice over, as UTF-16) to show its first page. The test reads the process's peak
//! resident memory above its level at the start while one call runs (Linux). One test only: the counter is process-wide.
#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use js_json::{wtf16, JValue};
use server_projects::file_read::{read_project_file_with, Outcome, TOOL_RESULT_CAP};
use server_projects::inapp_search::finish_with;
/// Resident memory (VmRSS) or its peak (VmHWM) of this process, in bytes.
fn status_kb(key: &str) -> usize {
    let text = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = text.lines().find(|l| l.starts_with(key)).unwrap();
    line.split_whitespace()
        .nth(1)
        .unwrap()
        .parse::<usize>()
        .unwrap()
        * 1024
}

/// The most resident memory this process reached above its level at the start, while `f` ran: the peak counter is reset
/// first (`/proc/self/clear_refs` 5), so allocations made before `f` do not count.
fn peak_above<R>(f: impl FnOnce() -> R) -> (R, usize) {
    std::fs::write("/proc/self/clear_refs", "5").expect("the peak counter can be reset");
    let base = status_kb("VmRSS:");
    let r = f();
    (r, status_kb("VmHWM:").saturating_sub(base))
}

const BIG: usize = 24 * 1024 * 1024;

#[test]
fn a_very_large_input_is_not_copied_whole_to_show_its_first_page() {
    // The peak counter can only be reset where /proc/self/clear_refs is writable; some containers and
    // sandboxes mount /proc read-only. There the measurement is impossible, so say so and skip.
    if std::fs::write("/proc/self/clear_refs", "5").is_err() {
        #[allow(clippy::print_stderr)]
        {
            eprintln!("SKIPPED: /proc/self/clear_refs is not writable here, so the peak cannot be measured");
        }
        return;
    }
    // The file read: one 24 MiB text file; the first page and a later page.
    let text = "x".repeat(BIG);
    let project = wtf16::parse(&format!(
        r#"{{"id":"p1","files":[{{"name":"QA-big.md","content":"{text}"}}]}}"#
    ))
    .unwrap();
    let dir = std::env::temp_dir();
    for offset in [0.0, 1_000_000.0] {
        let args = JValue::obj([
            ("name", JValue::Str("QA-big.md".into())),
            ("offset", JValue::Num(offset)),
        ]);
        let (out, peak) = peak_above(|| read_project_file_with(&dir, Some(&project), &args, true));
        let Outcome::Done(read) = out else {
            panic!("the port answers this read")
        };
        assert!(read
            .text
            .starts_with(&format!("File \"QA-big.md\" ({BIG} chars")));
        assert!(
            read.text.len() < TOOL_RESULT_CAP + 200,
            "{}",
            read.text.len()
        );
        // The file's own text is copied once (content()); the UTF-16 copy of all of it (2x) is what must not be made.
        assert!(
            peak < BIG + BIG / 2,
            "the read of a {BIG}-byte file peaked at {peak} bytes (offset {offset})"
        );
    }

    // The search: three hits of 12 MiB each, joined and clipped.
    let body = "y".repeat(BIG / 2);
    let project = wtf16::parse(
        r#"{"id":"p1","files":[{"name":"QA-a.md","content":"a"},{"name":"QA-b.md","content":"b"},{"name":"QA-c.md","content":"c"}]}"#,
    )
    .unwrap();
    let hits: Vec<(String, String)> = ["QA-a.md", "QA-b.md", "QA-c.md"]
        .iter()
        .map(|f| ((*f).to_string(), body.clone()))
        .collect();
    let (result, peak) = peak_above(|| finish_with(&project, "needle", &[], &hits, true).unwrap());
    let JValue::Arr(items) = result.get("content") else {
        panic!("content is a list")
    };
    let shown = items[0].get("text").as_str().unwrap();
    assert!(shown.starts_with("[from QA-a.md] yyy"));
    assert!(shown.ends_with("…[truncated]"));
    assert!(shown.len() < TOOL_RESULT_CAP + 100, "{}", shown.len());
    // The hits themselves are the caller's (3 x 12 MiB); a copy of one more of them is the most this may add.
    assert!(
        peak < BIG / 2,
        "finishing three {}-byte hits peaked at {peak} bytes",
        BIG / 2
    );
}
