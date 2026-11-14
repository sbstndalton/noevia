//! `route-pins-train --core DIR [--manifest FILE] [--noevia DIR] [--stage plain|edit-tests]... [--functions] [--apply]`:
//! the deletion train's core edits (route_pins::train) for the delete list rechecked at DIR, as Markdown on stdout.
//!
//! It rechecks the recording's file facts at DIR (route_pins::recheck), classifies with the `--manifest` front
//! (`noevia-server --owned-routes` of the binary the train ships; without it every refusal counts as answered), plans
//! every file verdict, makes the chosen stages' edits in memory (default: stage 1, the plain deletions) and checks the
//! result: no production line names a deleted file, no test still requires one, nothing newly unreached. With
//! `--noevia DIR` it lists each noevia line naming a planned file by kind (the pairing blocks the same train edits by
//! hand). Only with `--apply`, and only when the dry run is clean (no drift needing a re-record, every planned stub
//! mechanical, no problem) and with `--manifest`, it rewrites DIR's server/index.cjs and then deletes the files: point
//! it at the train's own worktree, never a shared checkout. Stage 2 never applies as it stands (its foreign tests still
//! name the stub): edit those tests in the worktree first; the rerun then reads the stub as stage 1 (plain).
//! The tree is read as UTF-8 (lossy) and files over 8 MiB are skipped, as in route-pins-recheck.
//!
//! With `--functions` it plans the "delete function" verdicts instead (route_pins::train_fn: the refusal function, its
//! export entry, its index.cjs guard and the test statements naming it, in stubs that stay), as a separate step: run
//! it after the file stages are applied and committed, so every plan reads the tree it edits. Stage 1 is the plans
//! that edit no test, stage 2 the ones whose test edits were computed. `--apply` writes each edited file only when it
//! is still byte-identical on disk to what was read.
//!
//! With `--noevia DIR` both steps also answer every content probe noevia's assembler and supervisor make of a core
//! file (route_pins::probes: `code_has`, `code_lines` here-strings, `grep` of a file, `core_requires`) on the tree
//! before and after the edits, and list each one whose answer changes; `--apply` needs `--noevia` and refuses on any
//! changed answer or any probe of an edited file it cannot decide (computed probes are listed for the hand edit).
//!
//! Exit codes: 0 clean (and applied with `--apply`), 1 not clean (drift needing a re-record, a plan that is not
//! mechanical, or a post-condition problem; nothing written), 2 usage or I/O error. Inert: nothing calls it.

use route_pins::probes;
use route_pins::recheck::{self, Tree};
use route_pins::train::{self, Problem, SiteKind, Stage};
use route_pins::train_fn::{self, FnProblem};
use route_pins::{classify, embedded, Manifest};
use std::path::Path;
use std::process::ExitCode;

/// As route-pins-recheck: the recorder's `--exclude-dir` set plus build output, and no file over 8 MiB.
const SKIP_DIRS: &[&str] = &["node_modules", ".git", "target"];
const MAX_FILE: u64 = 8 * 1024 * 1024;

fn walk(root: &Path, dir: &Path, tree: &mut Tree) -> std::io::Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let path = e.path();
        let kind = e.file_type()?;
        let name = e.file_name().to_string_lossy().into_owned();
        if kind.is_dir() {
            if !SKIP_DIRS.contains(&name.as_str()) {
                walk(root, &path, tree)?;
            }
            continue;
        }
        if !kind.is_file() || e.metadata()?.len() > MAX_FILE {
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or(name);
        let bytes = std::fs::read(&path)?;
        tree.insert(rel, String::from_utf8_lossy(&bytes).into_owned());
    }
    Ok(())
}

fn read_tree(dir: &str) -> Result<Tree, String> {
    let root = Path::new(dir);
    let mut tree = Tree::new();
    walk(root, root, &mut tree).map_err(|e| format!("reading {dir}: {e}"))?;
    Ok(tree)
}

fn usage() -> ExitCode {
    eprintln!(
        "usage: route-pins-train --core DIR [--manifest FILE] [--noevia DIR] [--stage plain|edit-tests]... [--functions] [--apply (needs --manifest and --noevia)]"
    );
    ExitCode::from(2)
}

fn kind_label(k: &SiteKind) -> &'static str {
    match k {
        SiteKind::OwnerProbe => "owner probe",
        SiteKind::FileRead => "file read",
        SiteKind::TableRow => "table row",
        SiteKind::PairCall => "pair call",
        SiteKind::Fixture => "fixture",
        SiteKind::Comment => "comment",
        SiteKind::Other => "other",
    }
}

fn problem_line(p: &Problem) -> String {
    match p {
        Problem::StillNamed { file, at } => format!("- `{file}` is still named at {at}"),
        Problem::TestStillNames { file, test } => {
            format!("- `{file}` is still required or named by the test {test} (edit it in the same step)")
        }
        Problem::Stranded { file } => {
            format!("- `{file}` is no longer reached from server/index.cjs")
        }
    }
}

fn fn_problem_line(p: &FnProblem) -> String {
    match p {
        FnProblem::StillInStub {
            file,
            function,
            line,
        } => format!("- `{file}`:{line} still declares, exports or uses `{function}`"),
        FnProblem::StillCalled { file, function, at } => {
            format!("- `{function}` of `{file}` is still called at {at}")
        }
        FnProblem::TestStillNames {
            file,
            function,
            test,
        } => format!("- the test {test} still names `{function}` of `{file}`"),
        FnProblem::Stranded { file } => {
            format!("- `{file}` is no longer reached from server/index.cjs")
        }
        FnProblem::Broken { path, why } => format!("- `{path}` no longer lexes: {why}"),
    }
}

/// Prints what the edits do to noevia's content probes of core; false when an answer changes or a probe of an
/// edited file cannot be decided. Without a noevia tree nothing is checked (and `--apply` was already refused).
fn probes_clean(noevia: Option<&Tree>, before: &Tree, after: &Tree) -> bool {
    let Some(n) = noevia else {
        return true;
    };
    // A wrong directory would read as "no probes, nothing flips": refuse it.
    if let Some(missing) = probes::SCRIPTS.iter().find(|s| !n.contains_key(**s)) {
        println!();
        println!("Refused: the noevia tree has no {missing} (point --noevia at the release pair's noevia checkout).");
        return false;
    }
    let all = probes::scan_noevia(n);
    if all.is_empty() {
        println!();
        println!("Refused: no probe of core found in the noevia scripts (the reader no longer understands them).");
        return false;
    }
    let effect = probes::flips(&all, before, after);
    println!();
    print!("{}", probes::report(&effect).replacen("## ", "### ", 1));
    effect.clean()
}

/// `--functions`: plan, dry-run and (with `--apply`, only when clean) write the delete-function edits.
fn run_functions(
    core: &str,
    tree: &Tree,
    noevia: Option<&Tree>,
    list: &[route_pins::Assessment],
    stages: &[Stage],
    write: bool,
    mut clean: bool,
) -> ExitCode {
    let plans = train_fn::plan_functions(tree, list);
    print!("{}", train_fn::report(&plans));
    println!();
    println!("### Dry run (functions)");
    println!();
    let after = match train_fn::apply_functions(tree, &plans, stages) {
        Ok(a) => a,
        Err(e) => {
            println!("Refused: {e}");
            return ExitCode::from(1);
        }
    };
    let chosen: Vec<train_fn::FnPlan> = plans
        .iter()
        .filter(|p| stages.contains(&p.stage))
        .cloned()
        .collect();
    let problems = train_fn::check_functions(tree, &after, &chosen);
    let changed: Vec<&String> = after
        .iter()
        .filter(|(p, t)| tree.get(*p) != Some(*t))
        .map(|(p, _)| p)
        .collect();
    println!(
        "{} functions, {} files edited; {} problems.",
        chosen.len(),
        changed.len(),
        problems.len()
    );
    for p in &problems {
        println!("{}", fn_problem_line(p));
    }
    if !problems.is_empty() {
        clean = false;
    }
    if !probes_clean(noevia, tree, &after) {
        clean = false;
    }
    if !clean {
        if write {
            println!();
            println!("Not applied: the dry run is not clean.");
        }
        return ExitCode::from(1);
    }
    if write {
        let root = Path::new(core);
        // Every file first checked unchanged on disk (and valid UTF-8), then all written.
        for path in &changed {
            let on_disk = std::fs::read(root.join(path)).unwrap_or_default();
            if tree.get(*path).map(|t| t.as_bytes()) != Some(on_disk.as_slice()) {
                eprintln!("route-pins-train: {path} changed or is not UTF-8; nothing written");
                return ExitCode::from(2);
            }
        }
        for path in &changed {
            if let Some(text) = after.get(*path) {
                if let Err(e) = std::fs::write(root.join(path), text) {
                    eprintln!("route-pins-train: writing {path}: {e}");
                    return ExitCode::from(2);
                }
            }
        }
        println!();
        println!("Applied to {core}.");
    }
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let (mut core, mut manifest, mut noevia) = (None, None, None);
    let (mut stages, mut write, mut functions) = (Vec::new(), false, false);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--core" => match args.next() {
                Some(v) => core = Some(v),
                None => return usage(),
            },
            "--manifest" => match args.next() {
                Some(v) => manifest = Some(v),
                None => return usage(),
            },
            "--noevia" => match args.next() {
                Some(v) => noevia = Some(v),
                None => return usage(),
            },
            "--stage" => match args.next().as_deref() {
                Some("plain") => stages.push(Stage::Plain),
                Some("edit-tests") => stages.push(Stage::EditTests),
                _ => return usage(),
            },
            "--apply" => write = true,
            "--functions" => functions = true,
            _ => return usage(),
        }
    }
    let Some(core) = core else {
        return usage();
    };
    if write && manifest.is_none() {
        // Without the shipped front's manifest every refusal counts as answered, so a stub the front still forwards
        // would read as deletable: never write on that guess.
        eprintln!(
            "route-pins-train: --apply needs --manifest (the shipped front's --owned-routes)"
        );
        return ExitCode::from(2);
    }
    if write && noevia.is_none() {
        // An edit can flip an assembler or supervisor probe of core's content without touching a marker: never
        // write without having answered them (route_pins::probes).
        eprintln!("route-pins-train: --apply needs --noevia (the release pair's noevia tree, for its probes of core)");
        return ExitCode::from(2);
    }
    if stages.is_empty() {
        stages.push(Stage::Plain);
    }
    let fail = |e: String| {
        eprintln!("route-pins-train: {e}");
        ExitCode::from(2)
    };
    let tree = match read_tree(&core) {
        Ok(t) => t,
        Err(e) => return fail(e),
    };
    let noevia_tree = match noevia.as_deref().map(read_tree).transpose() {
        Ok(t) => t,
        Err(e) => return fail(e),
    };
    let rec = match embedded() {
        Ok(r) => r,
        Err(e) => return fail(format!("the compiled-in recording: {e}")),
    };
    let checked = match recheck::recheck(&rec, &tree) {
        Ok(c) => c,
        Err(e) => return fail(e),
    };
    let list = match &manifest {
        Some(file) => {
            let m = match std::fs::read_to_string(file)
                .map_err(|e| e.to_string())
                .and_then(|t| Manifest::parse(&t))
            {
                Ok(m) => m,
                Err(e) => return fail(format!("manifest {file}: {e}")),
            };
            classify(&checked.recording, &m.front(&checked.recording))
        }
        None => classify(&checked.recording, &|_: &str, _: &str| true),
    };
    let plans = train::plan(&tree, &list);
    let mut clean = true;

    println!("## Deletion train against {core}");
    println!();
    println!(
        "Recording: core `{}`. Front: {}. Stages: {}.",
        rec.core,
        manifest
            .as_deref()
            .map(|m| format!("`{m}`"))
            .unwrap_or_else(|| "every refusal answered (no --manifest)".to_string()),
        stages
            .iter()
            .map(Stage::label)
            .collect::<Vec<_>>()
            .join(", ")
    );
    println!();
    let stale: Vec<_> = checked
        .drift
        .iter()
        .filter(|d| d.needs_rerecord())
        .collect();
    if !stale.is_empty() {
        clean = false;
        println!(
            "**{} drift entries need a re-record first** (route-pins-recheck lists them).",
            stale.len()
        );
        println!();
    }
    if functions {
        return run_functions(
            &core,
            &tree,
            noevia_tree.as_ref(),
            &list,
            &stages,
            write,
            clean,
        );
    }
    print!("{}", train::report(&plans, noevia_tree.as_ref()));
    if let Some(n) = &noevia_tree {
        println!();
        println!("### noevia lines naming the planned files (edit in the same step)");
        for p in plans.iter().filter(|p| stages.contains(&p.stage)) {
            let sites = train::pairing_sites(n, &p.file);
            if sites.is_empty() {
                continue;
            }
            println!();
            println!("`{}`:", p.file);
            for s in sites {
                println!(
                    "- {}:{} ({}): `{}`",
                    s.path,
                    s.line,
                    kind_label(&s.kind),
                    s.text
                );
            }
        }
    }
    println!();
    println!("### Dry run");
    println!();
    let after = match train::apply(&tree, &plans, &stages) {
        Ok(a) => a,
        Err(e) => {
            println!("Refused: {e}");
            return ExitCode::from(1);
        }
    };
    let chosen: Vec<&train::CorePlan> =
        plans.iter().filter(|p| stages.contains(&p.stage)).collect();
    let deleted: Vec<String> = chosen.iter().map(|p| p.file.clone()).collect();
    let problems = train::check(&tree, &after, &deleted);
    println!(
        "{} stubs, {} files deleted, {} index.cjs lines removed; {} problems.",
        chosen.len(),
        chosen.iter().map(|p| p.delete.len()).sum::<usize>(),
        chosen.iter().map(|p| p.index_lines.len()).sum::<usize>(),
        problems.len()
    );
    for p in &problems {
        println!("{}", problem_line(p));
    }
    if !chosen.is_empty() {
        // One line per deleted stub, as core's index.cjs probe names it: the noevia retired-stubs list of the same
        // release pair (the pairing rule reads a listed, absent stub as retired, not as Node's).
        println!();
        println!("### Retired markers (noevia retired-stubs list, same release pair)");
        println!();
        println!("```");
        for p in &chosen {
            println!(
                "require('./{}')",
                p.file.strip_prefix("server/").unwrap_or(&p.file)
            );
        }
        println!("```");
    }
    if !problems.is_empty() {
        clean = false;
    }
    if !probes_clean(noevia_tree.as_ref(), &tree, &after) {
        clean = false;
    }
    if !clean {
        if write {
            println!();
            println!("Not applied: the dry run is not clean.");
        }
        return ExitCode::from(1);
    }
    if write {
        let root = Path::new(&core);
        // The tree was read lossily: write only when index.cjs on disk is still exactly what was read (valid UTF-8,
        // unchanged since).
        let on_disk = std::fs::read(root.join(train::INDEX)).unwrap_or_default();
        if tree.get(train::INDEX).map(|t| t.as_bytes()) != Some(on_disk.as_slice()) {
            return fail(format!(
                "{} changed or is not UTF-8; nothing written",
                train::INDEX
            ));
        }
        // index.cjs first: if a removal fails later, only files nothing requires are left behind.
        if let Some(index) = after.get(train::INDEX) {
            if let Err(e) = std::fs::write(root.join(train::INDEX), index) {
                return fail(format!("writing {}: {e}", train::INDEX));
            }
        }
        for p in &chosen {
            for f in &p.delete {
                if let Err(e) = std::fs::remove_file(root.join(f)) {
                    return fail(format!("removing {f}: {e}"));
                }
            }
        }
        println!();
        println!("Applied to {core}.");
    }
    ExitCode::SUCCESS
}
