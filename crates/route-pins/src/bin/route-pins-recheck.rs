//! `route-pins-recheck --core DIR [--manifest FILE] [--also LABEL=DIR]...`: re-reads the recording's file facts from
//! a core checkout (no Node; see route_pins::recheck) and prints the drift and the delete list recomputed with them,
//! as Markdown on stdout. With `--manifest` (the output of `noevia-server --owned-routes` from the binary the train
//! ships) the verdicts use that front; without it, every recorded refusal counts as answered, so only the file facts
//! decide. Then (council p12) the core server files the static require graph no longer reaches, today and once the
//! delete list's file deletions are made (route_pins::reach); `--also noevia-rs=DIR --also noevia=DIR` adds the other
//! repos to the name search, so a recorder input or a pairing marker there is kept. With a `noevia-rs` tree it also
//! lists core's `/internal/*` bridge families no Rust source names (route_pins::bridges), with the noevia lines that
//! name their files, and (council p30, route_pins::method_gaps) every (method, row) of its contracts/http/routes.toml
//! the front forwards to Node (the `--manifest` front, else the table's own `methods`) with what core answers: a
//! recorded refusal (pinnable), a core handler (port first) or nothing, and (council p33, route_pins::shadowed) every
//! quoted core path a parameter pin of `PinTable::early` would answer without a probe showing core refuses it. None
//! of these sections changes the exit code.
//!
//! `--fail-on-shadows` (council p33; the gate for turning `NOEVIA_RUST_REFUSAL_PINS=1` on) exits 3 when the shadow
//! section has a hit, or when it could not run because no `--also noevia-rs=DIR` was given.
//!
//! Exit codes: 0 no drift, 1 drift found (the list is printed either way), 2 usage or read error, 3 shadows with
//! `--fail-on-shadows` (checked before drift). Read-only: it
//! never writes into DIR. Inert: nothing in a release or in CI calls it yet (the deletion train will).

use route_pins::recheck::{self, Tree};
use route_pins::{bridges, method_gaps, reach, shadowed, PinTable};
use route_pins::{classify, delete_list, embedded, normalised, Manifest, Verdict};
use std::path::Path;
use std::process::ExitCode;

/// The route table inside a noevia-rs tree (`--also noevia-rs=DIR`).
const ROUTES_TOML: &str = "contracts/http/routes.toml";
/// The recorder's `--exclude-dir` set, plus build output a checkout may hold.
const SKIP_DIRS: &[&str] = &["node_modules", ".git", "target"];
/// Files above this are not core sources (a stray archive); the recorder's grep would read them, so they are named.
const MAX_FILE: u64 = 8 * 1024 * 1024;

fn walk(
    root: &Path,
    dir: &Path,
    tree: &mut Tree,
    skipped: &mut Vec<String>,
) -> std::io::Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let path = e.path();
        let kind = e.file_type()?;
        let name = e.file_name().to_string_lossy().into_owned();
        if kind.is_dir() {
            if !SKIP_DIRS.contains(&name.as_str()) {
                walk(root, &path, tree, skipped)?;
            }
            continue;
        }
        if !kind.is_file() {
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or(name);
        if e.metadata()?.len() > MAX_FILE {
            skipped.push(rel);
            continue;
        }
        let bytes = std::fs::read(&path)?;
        tree.insert(rel, String::from_utf8_lossy(&bytes).into_owned());
    }
    Ok(())
}

fn usage() -> ExitCode {
    eprintln!(
        "usage: route-pins-recheck --core DIR [--manifest FILE] [--also LABEL=DIR]... [--fail-on-shadows]"
    );
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let mut core = None;
    let mut manifest = None;
    let mut fail_on_shadows = false;
    let mut also = Vec::new();
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--core") => core = args.next(),
            Some("--manifest") => manifest = args.next(),
            Some("--fail-on-shadows") => fail_on_shadows = true,
            Some("--also") => match args.next().as_ref().and_then(|v| v.to_str()) {
                Some(v) => match v.split_once('=') {
                    Some((label, dir)) if !label.is_empty() && !dir.is_empty() => {
                        also.push((label.to_string(), dir.to_string()));
                    }
                    _ => return usage(),
                },
                None => return usage(),
            },
            _ => return usage(),
        }
    }
    let Some(core) = core else {
        return usage();
    };
    let root = Path::new(&core);
    let mut tree = Tree::new();
    let mut skipped = Vec::new();
    if let Err(e) = walk(root, root, &mut tree, &mut skipped) {
        eprintln!("route-pins-recheck: reading {}: {e}", root.display());
        return ExitCode::from(2);
    }
    let rec = match embedded() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("route-pins-recheck: the compiled-in recording: {e}");
            return ExitCode::from(2);
        }
    };
    let checked = match recheck::recheck(&rec, &tree) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("route-pins-recheck: {e}");
            return ExitCode::from(2);
        }
    };
    let manifest = match manifest {
        Some(file) => {
            let parsed = std::fs::read_to_string(&file)
                .map_err(|e| e.to_string())
                .and_then(|t| Manifest::parse(&t));
            match parsed {
                Ok(m) => Some((m, Path::new(&file).display().to_string())),
                Err(e) => {
                    eprintln!(
                        "route-pins-recheck: manifest {}: {e}",
                        Path::new(&file).display()
                    );
                    return ExitCode::from(2);
                }
            }
        }
        None => None,
    };
    let list = match &manifest {
        Some((m, _)) => classify(&checked.recording, &m.front(&checked.recording)),
        None => classify(&checked.recording, &|_: &str, _: &str| true),
    };
    println!("## Recheck against {}", root.display());
    println!();
    println!(
        "Recording: core `{}`. Left as recorded: {}.",
        rec.core,
        recheck::Rechecked::kept_as_recorded().join(", ")
    );
    if !skipped.is_empty() {
        println!("Not read (over {MAX_FILE} bytes): {}.", skipped.join(", "));
    }
    println!();
    print!("{}", recheck::report(&checked.drift));
    println!();
    print!("{}", delete_list(&checked.recording, &list));
    let mut others = Vec::new();
    for (label, dir) in &also {
        let (mut t, mut skipped_there) = (Tree::new(), Vec::new());
        if let Err(e) = walk(Path::new(dir), Path::new(dir), &mut t, &mut skipped_there) {
            eprintln!("route-pins-recheck: reading {dir}: {e}");
            return ExitCode::from(2);
        }
        others.push((label.as_str(), t));
    }
    let others: Vec<(&str, &Tree)> = others.iter().map(|(l, t)| (*l, t)).collect();
    let deleted: std::collections::BTreeSet<String> = list
        .iter()
        .filter(|a| {
            matches!(
                a.verdict,
                Verdict::DeleteFile | Verdict::DeleteFileEditTests { .. }
            )
        })
        .map(|a| a.file.clone())
        .collect();
    println!();
    println!("## Core server files no production entry reaches");
    println!();
    println!(
        "Static require graph from `{}`; a file is dead only when no non-test file in core{} names its stem.",
        reach::ENTRY,
        others
            .iter()
            .map(|(l, _)| format!(", {l}"))
            .collect::<String>()
    );
    println!();
    let now = reach::unreached(&tree, &Default::default(), &others);
    println!("Today:");
    println!();
    print!("{}", reach::report(&now));
    println!();
    println!("Stranded by the {} file deletions above:", deleted.len());
    println!();
    let today: std::collections::BTreeSet<&str> = now.iter().map(|u| u.file.as_str()).collect();
    let stranded: Vec<reach::Unreached> = reach::unreached(&tree, &deleted, &others)
        .into_iter()
        .filter(|u| !today.contains(u.file.as_str()))
        .collect();
    print!("{}", reach::report(&stranded));
    let tree_of = |label: &str| others.iter().find(|(l, _)| *l == label).map(|(_, t)| *t);
    if let Some(rust) = tree_of("noevia-rs") {
        println!();
        println!("## Core bridge families no Rust source names");
        println!();
        print!(
            "{}",
            bridges::report(&bridges::bridges(&tree, rust), tree_of("noevia"))
        );
    }
    let mut shadow_count: Option<usize> = None;
    if let Some(routes) = tree_of("noevia-rs").and_then(|t| t.get(ROUTES_TOML)) {
        println!();
        println!("## Requests the front still hands to Node");
        println!();
        let rows = match method_gaps::parse_routes(routes) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("route-pins-recheck: noevia-rs {ROUTES_TOML}: {e}");
                return ExitCode::from(2);
            }
        };
        let (behind, methods) =
            recheck::handler_facts(&tree, &checked.recording, &method_gaps::patterns(&rows));
        let facts = method_gaps::CoreFacts { behind, methods };
        let by_table = |m: &str, p: &str| {
            rows.iter()
                .any(|r| normalised(&r.pattern) == normalised(p) && r.claims(m))
        };
        let (gaps, front) = match &manifest {
            Some((m, file)) => (
                method_gaps::gaps(
                    &rows,
                    &|me: &str, p: &str| m.owns(me, p),
                    &checked.recording,
                    &facts,
                ),
                format!("`{file}`"),
            ),
            None => (
                method_gaps::gaps(&rows, &by_table, &checked.recording, &facts),
                "the route table's own methods (no --manifest)".to_string(),
            ),
        };
        print!("{}", method_gaps::report(&gaps, &front));
        // Council p33 (sbstndalton/noevia#2929 class): core literals a parameter pin of the early table would answer.
        // The front is the manifest's when given, else none (every recorded probe forwarded: the widest table).
        let pins = match &manifest {
            Some((m, _)) => PinTable::early(&checked.recording, &m.front(&checked.recording)),
            None => PinTable::early(&checked.recording, &|_: &str, _: &str| false),
        };
        let shadows = shadowed::shadowed(
            &pins,
            &checked.recording,
            &tree,
            &method_gaps::patterns(&rows),
        );
        print!("{}", shadowed::report(&shadows));
        shadow_count = Some(shadows.len());
    }
    if fail_on_shadows && shadow_count != Some(0) {
        if shadow_count.is_none() {
            eprintln!("route-pins-recheck: --fail-on-shadows needs --also noevia-rs=DIR (its {ROUTES_TOML})");
        }
        return ExitCode::from(3);
    }
    if checked.drift.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
