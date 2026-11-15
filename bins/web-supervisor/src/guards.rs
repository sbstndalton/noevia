//! The pairing guards the release assembler demands of the web image's supervisor, as facts the
//! assembler can read without the text of build/web-supervisor.sh.
//!
//! noevia deploy/tools/assemble-release.sh proves that the image's supervisor refuses a mixed pair
//! before either process starts by grepping the script's text for the markers each comparison
//! names (seven checks: Diary backup worker, budget watch, calibration worker generation 2, both
//! web-address halves, the start id handed to both children, the DAV listener). Those greps are
//! what keeps build/web-supervisor.sh alive after this binary replaces it: an image whose
//! entrypoint is this binary still ships the script only so the greps find their words.
//!
//! This module gives the two sides one vocabulary:
//!
//! - [`ENFORCED`]: the guard ids this binary enforces, an array of string literals that a strict
//!   source reader can take (as the assembler reads `FEATURES` in noevia-server's lib.rs), and that
//!   `noevia-web-supervisor --guards` prints at run time after [`MANIFEST_HEADER`].
//! - [`shell_manifest`]: the same manifest computed from a supervisor script's bytes with the
//!   assembler's exact rules ([`Rule`]); `--guards-of <script>` prints it. On the script this
//!   binary was ported from (tests/parity/web-supervisor.sh) both manifests are equal, so the
//!   assembler may ask either and get the same answer; a guard added to only one side fails that
//!   test.
//!
//! Every id in [`ENFORCED`] is backed by a refusal test of this binary's own pairing (the tests
//! below), not by its source text: a listed guard is one this binary is shown to refuse.
//! Nothing in production reads this yet (the assembler change is the root's, after the move).

/// The first line of a manifest. A reader refuses any other first line.
pub const MANIFEST_HEADER: &str = "noevia-web-supervisor-guards/1";

/// The guards this binary enforces, in [`GUARDS`] order. A literal list on purpose: a release
/// reader takes it from source without building the binary.
pub const ENFORCED: &[&str] = &[
    "diary-backup-worker",
    "budget-watch",
    "calibration-worker-v2",
    "web-address-write",
    "web-address-read",
    "start-id-both",
    "dav-listener-v1",
    "feature-producer",
];

/// How the assembler tests a supervisor script for one guard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    /// `grep -qF <token> <script>` for every token (comments included, any line).
    AllFixed(&'static [&'static str]),
    /// `code_lines <script> | grep -qF <token>`, where `code_lines` is
    /// `grep -vE '^[[:space:]]*(//|/\*|\*|#)'`: the token on a line that does not start, after
    /// blanks, as a comment.
    CodeLine(&'static str),
    /// `grep -c <literal> <script>` (a basic regular expression whose only special character is
    /// escaped, so a fixed string) is at least the count: that many lines name it.
    Lines(&'static str, usize),
}

/// One assembler check: its id, its rule, and the assembler's refusal when the rule fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Guard {
    pub id: &'static str,
    pub rule: Rule,
    /// The assembler's `die` text for the guard. One row differs:
    /// start-id-both, whose message the assembler prefixes with `noevia-rs at $rs_ref ` (the
    /// release's pinned rs ref, which this table cannot know); [`Guard::message`] adds it back.
    pub refusal: &'static str,
}

impl Guard {
    /// The refusal as the assembler prints it for the release's rs ref (noevia#2843 item 2).
    pub fn message(&self, rs_ref: &str) -> String {
        if self.id == "start-id-both" {
            format!("noevia-rs at {rs_ref} {}", self.refusal)
        } else {
            self.refusal.to_owned()
        }
    }
}

/// The assembler's supervisor checks, in the order the assembler runs them (noevia main at the
/// time of writing: assemble-release.sh lines 1613, 1627, 1654, 4195, 4198, 4241, 4802).
pub const GUARDS: &[Guard] = &[
    Guard {
        id: "diary-backup-worker",
        rule: Rule::AllFixed(&["DIARY_BACKUP_WORKER_OWNER", "rust-diary-backup-worker"]),
        refusal: "diary backup worker pairing: supervisor guard missing",
    },
    Guard {
        id: "budget-watch",
        rule: Rule::AllFixed(&["BUDGET_WATCH_OWNER", "rust-budget-watch"]),
        refusal: "budget watch pairing: web supervisor lacks a prelaunch capability comparison",
    },
    Guard {
        id: "calibration-worker-v2",
        rule: Rule::AllFixed(&["noevia-calibration-worker-rust/2", "rust-calibration-worker-v2"]),
        refusal: "calibration worker pairing: web supervisor lacks a prelaunch capability comparison",
    },
    Guard {
        id: "web-address-write",
        rule: Rule::AllFixed(&["rust-web-address-write"]),
        refusal: "web-address POST ownership pairing: web supervisor lacks a prelaunch capability comparison",
    },
    Guard {
        id: "web-address-read",
        rule: Rule::AllFixed(&["WEB_ADDRESS_READ_OWNER", "rust-web-address-read"]),
        refusal: "web-address GET ownership pairing: web supervisor lacks a prelaunch capability comparison",
    },
    Guard {
        id: "start-id-both",
        rule: Rule::Lines("NOEVIA_START_ID=\"$start_id\"", 2),
        refusal: "needs NOEVIA_START_ID, but this release's build/web-supervisor.sh does not hand it to both processes (sbstndalton/noevia#1071)",
    },
    Guard {
        id: "dav-listener-v1",
        rule: Rule::CodeLine("rust-dav-listener-v1"),
        refusal: "DAV listener ownership pairing: supervisor comparison absent",
    },
    // Not an assembler check yet (the assembler half is on noevia council/p32-2-platform): a release
    // whose front can produce its own feature facts needs a supervisor that refuses that switch
    // beside Core (producer.rs), or Core's own registration is refused and the pair stops.
    Guard {
        id: "feature-producer",
        rule: Rule::CodeLine("NOEVIA_RUST_FEATURE_PRODUCER=1 makes the front the feature producer"),
        refusal: "feature producer pairing: web supervisor does not refuse NOEVIA_RUST_FEATURE_PRODUCER=1 beside Core",
    },
];

/// The guard with this id.
pub fn guard(id: &str) -> Option<&'static Guard> {
    GUARDS.iter().find(|g| g.id == id)
}

fn find(hay: &[u8], needle: &[u8]) -> bool {
    needle.is_empty() || hay.windows(needle.len()).any(|w| w == needle)
}

/// grep's lines: split on `\n`; a final line without its newline is still a line, and an empty
/// file has none.
fn lines(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    let body = text.strip_suffix(b"\n").unwrap_or(text);
    let empty = text.is_empty();
    body.split(|&b| b == b'\n').filter(move |_| !empty)
}

/// `^[[:space:]]*(//|/\*|\*|#)`: [[:space:]] in the C locale is space, \t, \n, \v, \f and \r.
fn is_comment_line(line: &[u8]) -> bool {
    let start = line
        .iter()
        .position(|b| !matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r'))
        .unwrap_or(line.len());
    let rest = line.get(start..).unwrap_or_default();
    rest.starts_with(b"//")
        || rest.starts_with(b"/*")
        || rest.starts_with(b"*")
        || rest.starts_with(b"#")
}

/// Whether a supervisor script passes one rule, as the assembler's grep would decide it. `None`
/// is a script that could not be read: every rule fails. One deliberate divergence: for
/// [`Rule::Lines`] the assembler's `[ "$(grep -c … 2>/dev/null)" -lt 2 ]` compares an empty string,
/// `[` errors, and the check passes (fails open); here a missing script earns nothing
/// (noevia#2840).
pub fn holds(rule: Rule, script: Option<&[u8]>) -> bool {
    let Some(text) = script else { return false };
    match rule {
        Rule::AllFixed(tokens) => tokens.iter().all(|t| {
            let t = t.as_bytes();
            lines(text).any(|line| find(line, t))
        }),
        Rule::CodeLine(token) => lines(text)
            .filter(|line| !is_comment_line(line))
            .any(|line| find(line, token.as_bytes())),
        Rule::Lines(literal, at_least) => {
            lines(text)
                .filter(|line| find(line, literal.as_bytes()))
                .count()
                >= at_least
        }
    }
}

/// The ids of the guards a supervisor script passes, in [`GUARDS`] order.
pub fn shell_guards(script: Option<&[u8]>) -> Vec<&'static str> {
    GUARDS
        .iter()
        .filter(|g| holds(g.rule, script))
        .map(|g| g.id)
        .collect()
}

fn render(ids: &[&str]) -> String {
    let mut out = String::from(MANIFEST_HEADER);
    out.push('\n');
    for id in ids {
        out.push_str(id);
        out.push('\n');
    }
    out
}

/// What `--guards` prints: [`MANIFEST_HEADER`], then one enforced guard id per line.
pub fn manifest() -> String {
    render(ENFORCED)
}

/// What `--guards-of <script>` prints: the manifest a supervisor script earns under the
/// assembler's rules.
pub fn shell_manifest(script: Option<&[u8]>) -> String {
    render(&shell_guards(script))
}

/// Reads a manifest: the guard ids after the header, or None when the header is not
/// [`MANIFEST_HEADER`], a line names no known guard, or a guard is listed twice.
pub fn parse_manifest(text: &str) -> Option<Vec<&'static Guard>> {
    let body = text.strip_suffix('\n').unwrap_or(text);
    let mut rows = body.split('\n');
    if rows.next()? != MANIFEST_HEADER {
        return None;
    }
    let mut out: Vec<&'static Guard> = Vec::new();
    for row in rows {
        let g = guard(row)?;
        if out.iter().any(|seen| seen.id == g.id) {
            return None;
        }
        out.push(g);
    }
    Some(out)
}

/// The web-address routes a release moves (the assembler's `web_rs`, already paired with Core's):
/// none, the three GETs, or the GETs with both POST writers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WebAddress {
    #[default]
    None,
    Reads,
    ReadsAndWrites,
}

/// What the assembler has established about a release before it asks the supervisor, each from
/// its own pairing check (which has already refused a mixed Core and front).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReleaseFacts {
    /// `db_rs_owner = rust`: the front lists rust-diary-backup-worker.
    pub diary_backup_worker: bool,
    /// `bw_rs_owner` set: the front lists a budget watch generation (any of the three).
    pub budget_watch: bool,
    /// `cw_rs_gen` set: the front lists the calibration worker (generation 1 is refused before
    /// the supervisor is asked, so this is generation 2).
    pub calibration_worker: bool,
    pub web_address: WebAddress,
    /// `rs_reads_start_id`: the front reads NOEVIA_START_ID (a source naming it, or `start-id` in
    /// its --features).
    pub front_reads_start_id: bool,
    /// `dav_listener_core_owner = v1`: Core hands the DAV listener to the front.
    pub dav_listener_v1: bool,
    /// The front lists rust-feature-producer (its `--features`, or the FEATURES literal).
    pub feature_producer: bool,
}

/// The supervisor guards a release with these facts needs, in [`GUARDS`] order.
pub fn required(facts: &ReleaseFacts) -> Vec<&'static Guard> {
    GUARDS
        .iter()
        .filter(|g| match g.id {
            "diary-backup-worker" => facts.diary_backup_worker,
            "budget-watch" => facts.budget_watch,
            "calibration-worker-v2" => facts.calibration_worker,
            "web-address-write" => facts.web_address == WebAddress::ReadsAndWrites,
            "web-address-read" => facts.web_address != WebAddress::None,
            "start-id-both" => facts.front_reads_start_id,
            "dav-listener-v1" => facts.dav_listener_v1,
            "feature-producer" => facts.feature_producer,
            _ => false,
        })
        .collect()
}

/// The assembler's supervisor verdict: Ok when the supervisor (by its manifest's ids) has every
/// guard the release needs, else the first missing guard in the assembler's order, whose
/// [`Guard::refusal`] is the assembler's message. Only the supervisor checks: the assembler's
/// other refusals between them (Core still starts the worker, routes disagree, ...) are its own.
pub fn verdict(facts: &ReleaseFacts, supervisor: &[&str]) -> Result<(), &'static Guard> {
    match required(facts)
        .into_iter()
        .find(|g| !supervisor.contains(&g.id))
    {
        Some(missing) => Err(missing),
        None => Ok(()),
    }
}

/// The declaration line [`enforced_from_source`] looks for.
pub const ENFORCED_DECL: &str = "pub const ENFORCED: &[&str] = &[";

/// Reads [`ENFORCED`] from this file's source text, for a release tool that has the noevia-rs tree
/// but not the built binary. Strict, so that what it reads is what the compiler builds: exactly one
/// line equal to [`ENFORCED_DECL`] at the start of a line, then only lines of the form
/// `    "<id>",` (four spaces, a known guard id, no escapes), then a line `];`. Anything else in
/// between (a comment, an attribute, a `concat!`, a blank line, a raw string), an unknown or
/// repeated id, a second declaration or none at all: None.
pub fn enforced_from_source(source: &str) -> Option<Vec<&'static str>> {
    let mut rows = source.split('\n');
    let mut found = None;
    // The last row that is neither blank nor a comment: an attribute there would apply to the
    // declaration (`#[cfg(any())]` compiles it away).
    let mut before = "";
    while let Some(row) = rows.next() {
        let lead = row.trim_start();
        if lead.starts_with("pub const ENFORCED:") || lead.starts_with("pub const ENFORCED ") {
            // `before` ending in `]` is the last line of a multi-line attribute (`  ))]`).
            if found.is_some()
                || row != ENFORCED_DECL
                || before.starts_with('#')
                || before.ends_with(']')
            {
                return None;
            }
            let mut ids: Vec<&'static str> = Vec::new();
            loop {
                let row = rows.next()?;
                if row == "];" {
                    break;
                }
                let id = row.strip_prefix("    \"")?.strip_suffix("\",")?;
                if id.contains(['"', '\\']) {
                    return None;
                }
                let g = guard(id)?;
                if ids.contains(&g.id) {
                    return None;
                }
                ids.push(g.id);
            }
            found = Some(ids);
            before = "];";
        } else if !lead.is_empty() && !lead.starts_with("//") {
            before = lead;
        }
    }
    found
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::env::Env;
    use crate::pairing::tests::{features, refusal, run, Fake};
    use crate::plan;

    const SOURCE: &str = include_str!("guards.rs");

    #[test]
    fn the_source_reader_reads_what_the_compiler_built() {
        assert_eq!(enforced_from_source(SOURCE).unwrap(), ENFORCED);
    }

    #[test]
    fn the_source_reader_refuses_anything_it_cannot_prove() {
        let decl = format!("{ENFORCED_DECL}\n    \"budget-watch\",\n];\n");
        assert_eq!(enforced_from_source(&decl).unwrap(), vec!["budget-watch"]);
        // Doc comments and other items before it are fine.
        let documented = format!("const X: u8 = 1;\n/// The list.\n// note\n\n{decl}");
        assert_eq!(
            enforced_from_source(&documented).unwrap(),
            vec!["budget-watch"]
        );
        assert!(enforced_from_source("").is_none());
        let cases = [
            // An attribute, a comment or a blank line inside the list.
            format!("{ENFORCED_DECL}\n    #[cfg(any())]\n    \"budget-watch\",\n];\n"),
            format!("{ENFORCED_DECL}\n    // \"budget-watch\",\n];\n"),
            format!("{ENFORCED_DECL}\n\n    \"budget-watch\",\n];\n"),
            // An unknown, repeated or escaped id, another indentation, a missing comma.
            format!("{ENFORCED_DECL}\n    \"unknown\",\n];\n"),
            format!("{ENFORCED_DECL}\n    \"budget-watch\",\n    \"budget-watch\",\n];\n"),
            format!("{ENFORCED_DECL}\n    \"\\x62udget-watch\",\n];\n"),
            format!("{ENFORCED_DECL}\n  \"budget-watch\",\n];\n"),
            format!("{ENFORCED_DECL}\n    \"budget-watch\"\n];\n"),
            // Never closed, declared twice, declared another way.
            format!("{ENFORCED_DECL}\n    \"budget-watch\",\n"),
            format!("{decl}{decl}"),
            "pub const ENFORCED: &[&str] = &[\"budget-watch\"];\n".to_owned(),
            " pub const ENFORCED: &[&str] = &[\n];\n".to_owned(),
            format!("#[cfg(any())]\n/// doc\n{ENFORCED_DECL}\n    \"budget-watch\",\n];\n"),
            format!("#[cfg(all(\n    any()\n))]\n{ENFORCED_DECL}\n    \"budget-watch\",\n];\n"),
            format!("{ENFORCED_DECL}\n];\npub const ENFORCED : &[&str] = &[];\n"),
        ];
        for case in &cases {
            assert!(enforced_from_source(case).is_none(), "{case:?}");
        }
        // A list with every guard missing is a valid, empty answer, not a refusal.
        assert_eq!(
            enforced_from_source(&format!("{ENFORCED_DECL}\n];\n"))
                .unwrap()
                .len(),
            0
        );
    }

    #[test]
    fn a_release_needs_only_the_guards_its_facts_name() {
        let ids = |f: &ReleaseFacts| required(f).iter().map(|g| g.id).collect::<Vec<_>>();
        assert!(ids(&ReleaseFacts::default()).is_empty());
        let reads = ReleaseFacts {
            web_address: WebAddress::Reads,
            ..ReleaseFacts::default()
        };
        assert_eq!(ids(&reads), vec!["web-address-read"]);
        let writes = ReleaseFacts {
            web_address: WebAddress::ReadsAndWrites,
            ..ReleaseFacts::default()
        };
        assert_eq!(ids(&writes), vec!["web-address-write", "web-address-read"]);
        let all = ReleaseFacts {
            diary_backup_worker: true,
            budget_watch: true,
            calibration_worker: true,
            web_address: WebAddress::ReadsAndWrites,
            front_reads_start_id: true,
            dav_listener_v1: true,
            feature_producer: true,
        };
        assert_eq!(ids(&all), ENFORCED);
        // Every guard is reachable from exactly one fact (none is listed but never required).
        for g in GUARDS {
            assert!(ids(&all).contains(&g.id), "{}", g.id);
        }
    }

    #[test]
    fn the_verdict_names_the_first_missing_guard_in_the_assemblers_order() {
        let all = ReleaseFacts {
            diary_backup_worker: true,
            budget_watch: true,
            calibration_worker: true,
            web_address: WebAddress::ReadsAndWrites,
            front_reads_start_id: true,
            dav_listener_v1: true,
            feature_producer: true,
        };
        assert_eq!(verdict(&all, ENFORCED), Ok(()));
        assert_eq!(verdict(&ReleaseFacts::default(), &[]), Ok(()));
        let first = |supervisor: &[&str]| verdict(&all, supervisor).err().map(|g| g.id);
        assert_eq!(first(&[]), Some("diary-backup-worker"));
        let no_write: Vec<&str> = ENFORCED
            .iter()
            .copied()
            .filter(|id| *id != "web-address-write")
            .collect();
        // The POST writers are checked before the GETs, as in the assembler's web-address block.
        assert_eq!(first(&no_write), Some("web-address-write"));
        let reads_only = ReleaseFacts {
            web_address: WebAddress::Reads,
            ..all
        };
        assert_eq!(verdict(&reads_only, &no_write), Ok(()));
        let no_dav: Vec<&str> = ENFORCED
            .iter()
            .copied()
            .filter(|id| *id != "dav-listener-v1")
            .collect();
        assert_eq!(first(&no_dav), Some("dav-listener-v1"));
        assert!(verdict(&all, &no_dav).err().is_some_and(
            |g| g.refusal == "DAV listener ownership pairing: supervisor comparison absent"
        ));
        // An old script without the calibration comparison still serves a release that moves none.
        let old = ReleaseFacts {
            calibration_worker: false,
            ..all
        };
        let no_cal: Vec<&str> = ENFORCED
            .iter()
            .copied()
            .filter(|id| *id != "calibration-worker-v2")
            .collect();
        assert_eq!(verdict(&old, &no_cal), Ok(()));
        assert_eq!(first(&no_cal), Some("calibration-worker-v2"));
        // The producer row is last: a supervisor older than producer.rs passes every other row.
        let no_producer = &ENFORCED[..ENFORCED.len() - 1];
        assert_eq!(first(no_producer), Some("feature-producer"));
        let without_producer = ReleaseFacts {
            feature_producer: false,
            ..all
        };
        assert_eq!(verdict(&without_producer, no_producer), Ok(()));
    }

    #[test]
    fn enforced_is_every_guard_in_order() {
        let ids: Vec<&str> = GUARDS.iter().map(|g| g.id).collect();
        assert_eq!(ids, ENFORCED);
    }

    #[test]
    fn the_manifest_round_trips_and_strict_reads_refuse_the_rest() {
        let parsed = parse_manifest(&manifest()).unwrap();
        assert_eq!(parsed.iter().map(|g| g.id).collect::<Vec<_>>(), ENFORCED);
        assert_eq!(parse_manifest(MANIFEST_HEADER).unwrap().len(), 0);
        assert!(parse_manifest("").is_none());
        assert!(parse_manifest("noevia-web-supervisor-guards/2\n").is_none());
        assert!(parse_manifest(&format!("{MANIFEST_HEADER}\nunknown\n")).is_none());
        assert!(
            parse_manifest(&format!("{MANIFEST_HEADER}\nbudget-watch\nbudget-watch\n")).is_none()
        );
        assert!(parse_manifest(&format!("{MANIFEST_HEADER}\n budget-watch\n")).is_none());
        assert!(parse_manifest(&format!("{MANIFEST_HEADER}\n\n")).is_none());
    }

    #[test]
    fn fixed_tokens_match_anywhere_comments_included_but_all_must_be_there() {
        let rule = guard("diary-backup-worker").unwrap().rule;
        assert!(holds(
            rule,
            Some(b"# DIARY_BACKUP_WORKER_OWNER\nx rust-diary-backup-worker")
        ));
        assert!(!holds(rule, Some(b"DIARY_BACKUP_WORKER_OWNER only")));
        assert!(!holds(rule, Some(b"")));
        assert!(!holds(rule, None));
        // grep -F never matches across a newline.
        let rule = Rule::AllFixed(&["a\nb"]);
        assert!(!holds(rule, Some(b"a\nb")));
    }

    #[test]
    fn code_lines_drop_every_comment_shape_the_assembler_drops() {
        let rule = guard("dav-listener-v1").unwrap().rule;
        for comment in [
            "# rust-dav-listener-v1",
            "  # rust-dav-listener-v1",
            "\t// rust-dav-listener-v1",
            "/* rust-dav-listener-v1 */",
            " * rust-dav-listener-v1",
            "*rust-dav-listener-v1",
            "\r\x0b\x0c# rust-dav-listener-v1",
        ] {
            assert!(!holds(rule, Some(comment.as_bytes())), "{comment:?}");
        }
        for code in [
            "cap=rust-dav-listener-v1",
            "x # rust-dav-listener-v1",
            "  grep -qx 'rust-dav-listener-v1' <<<\"$f\"",
            "-# rust-dav-listener-v1",
        ] {
            assert!(holds(rule, Some(code.as_bytes())), "{code:?}");
        }
        // The assembler's own DAV fixtures (test-dav-listener-pairing.sh): one code line, then empty.
        assert!(holds(rule, Some(b"cap=rust-dav-listener-v1\n")));
        assert!(!holds(rule, Some(b"")));
    }

    #[test]
    fn the_start_id_needs_two_lines_not_two_mentions() {
        let rule = guard("start-id-both").unwrap().rule;
        // test-assemble-release.sh: Node alone, then both children.
        let node = "NOEVIA_START_ID=\"$start_id\" node server/index.cjs &\n";
        let both = format!("{node}NOEVIA_START_ID=\"$start_id\" \"$bin\" &\n");
        assert!(!holds(rule, Some(node.as_bytes())));
        assert!(holds(rule, Some(both.as_bytes())));
        let one_line = "NOEVIA_START_ID=\"$start_id\" a; NOEVIA_START_ID=\"$start_id\" b\n";
        assert!(!holds(rule, Some(one_line.as_bytes())));
        // The literal: an unescaped `$start_id` value or another quote is not it.
        assert!(!holds(
            rule,
            Some(b"NOEVIA_START_ID=$start_id a\nNOEVIA_START_ID=$start_id b\n")
        ));
        // A last line without its newline still counts.
        let no_newline = format!("{node}NOEVIA_START_ID=\"$start_id\" b");
        assert!(holds(rule, Some(no_newline.as_bytes())));
    }

    #[test]
    fn a_script_that_cannot_be_read_earns_no_guard() {
        assert_eq!(shell_guards(None), Vec::<&str>::new());
        assert_eq!(shell_manifest(None), format!("{MANIFEST_HEADER}\n"));
    }

    // From here on: each guard this binary lists is one its own pairing is shown to enforce.

    #[test]
    fn diary_backup_worker_is_refused_mixed() {
        let core = Fake::default().probe("rust-diary.cjs", "rust");
        assert!(refusal(&core, &features("")).contains("diary backup worker ownership"));
        assert!(
            refusal(&Fake::default(), &features("rust-diary-backup-worker"))
                .contains("diary backup worker ownership")
        );
        assert!(run(
            &core,
            &features("rust-diary-backup-worker"),
            &Env::default()
        )
        .is_ok());
    }

    #[test]
    fn budget_watch_is_refused_mixed_at_every_generation() {
        for (out, cap) in [
            ("v1", "rust-budget-watch"),
            ("v2", "rust-budget-watch-v2"),
            ("v3", "rust-budget-watch-v3"),
        ] {
            let core = Fake::default().probe("rust-budget-watch.cjs", out);
            assert!(run(&core, &features(cap), &Env::default()).is_ok(), "{cap}");
            assert!(
                refusal(&core, &features("")).contains("budget watch ownership"),
                "{cap}"
            );
            assert!(refusal(&Fake::default(), &features(cap)).contains("budget watch ownership"));
        }
        let core = Fake::default().probe("rust-budget-watch.cjs", "v2");
        assert!(refusal(&core, &features("rust-budget-watch")).contains("budget watch ownership"));
    }

    #[test]
    fn calibration_worker_pairs_only_at_one_generation() {
        let v2 = Fake::default().probe("rust-calibration-routes.cjs", "v2");
        assert!(run(
            &v2,
            &features("rust-calibration-worker-v2"),
            &Env::default()
        )
        .is_ok());
        assert!(refusal(&v2, &features("rust-calibration-worker"))
            .contains("calibration worker ownership"));
        assert!(refusal(&v2, &features("")).contains("calibration worker ownership"));
        assert!(
            refusal(&Fake::default(), &features("rust-calibration-worker-v2"))
                .contains("calibration worker ownership")
        );
    }

    #[test]
    fn both_web_address_halves_are_refused_mixed() {
        let core = Fake::default().probe("rust-web-address.cjs", "rust");
        assert!(run(
            &core,
            &features("rust-web-address-read rust-web-address-write"),
            &Env::default()
        )
        .is_ok());
        assert!(refusal(&core, &features("")).contains("web-address GET ownership"));
        assert!(refusal(&core, &features("rust-web-address-read"))
            .contains("web-address POST ownership"));
        assert!(
            refusal(&Fake::default(), &features("rust-web-address-read"))
                .contains("web-address GET ownership")
        );
        assert!(
            refusal(&Fake::default(), &features("rust-web-address-write"))
                .contains("web-address POST ownership")
        );
    }

    #[test]
    fn dav_listener_is_refused_mixed_and_on_an_invalid_marker() {
        let v1 = Fake::default()
            .file("server/rust-dav-listener.cjs", "x")
            .probe("rust-dav-listener.cjs", "v1");
        assert!(run(&v1, &features("rust-dav-listener-v1"), &Env::default()).is_ok());
        assert!(refusal(&v1, &features("")).contains("DAV listener ownership mismatch"));
        assert!(refusal(&Fake::default(), &features("rust-dav-listener-v1"))
            .contains("DAV listener ownership mismatch"));
        let bad = Fake::default()
            .file("server/rust-dav-listener.cjs", "x")
            .probe("rust-dav-listener.cjs", "invalid");
        assert!(refusal(&bad, &features("rust-dav-listener-v1"))
            .contains("DAV listener ownership mismatch"));
    }

    #[test]
    fn the_feature_producer_is_refused_beside_core_before_the_front_is_probed() {
        use crate::producer::SWITCH;
        // prepare() refuses before it looks for noevia-server, so no binary is needed here.
        let start = |value: &str, alone: bool| {
            let mut pairs = vec![(SWITCH, value), ("NOEVIA_SERVER_BIN", "/nonexistent/front")];
            if alone {
                pairs.push(("NOEVIA_SUPERVISOR_FRONT_ONLY", "1"));
            }
            let mut env = Env::from_pairs(pairs);
            crate::prepare(&mut env, std::path::Path::new("/"), &mut |_| {})
                .err()
                .map(|r| r.0)
                .unwrap_or_default()
        };
        assert!(start("1", false).contains("makes the front the feature producer"));
        assert!(start("yes", false).contains("must be 1, 0 or unset"));
        // Unset, empty and 0 pass the producer check and stop only at the missing binary.
        for off in ["", "0"] {
            assert!(
                start(off, false).contains("has no noevia-server"),
                "{off:?}"
            );
        }
        // Alone the check passes and the start goes on to the front (missing here).
        assert!(!start("1", true).contains("makes the front the feature producer"));
    }

    #[test]
    fn the_start_id_goes_to_both_children_and_is_the_same() {
        let paired = run(&Fake::default(), &features(""), &Env::default()).unwrap();
        let l = plan::plan(
            &Env::default(),
            "/bin/front",
            &paired,
            &[7; 32],
            &[0x5a; 16],
        )
        .unwrap();
        let get = |set: &[(String, String)]| {
            set.iter()
                .filter(|(k, _)| k == "NOEVIA_START_ID")
                .map(|(_, v)| v.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(get(&l.node.set), vec!["5a".repeat(16)]);
        assert_eq!(get(&l.front.set), get(&l.node.set));
    }
}
