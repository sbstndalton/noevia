//! Startup/restore task and run reconciliation (noevia#3586 / Priority 6A).
//!
//! Runs in `main.rs` before the HTTP server answers requests so that a freshly restored data
//! directory never surfaces stale `queued`, `running` or `waiting_approval` tasks/runs as active,
//! and never silently replays an external side-effect that may already have been sent before the
//! backup was taken.
//!
//! - `agents.db`: when `NOEVIA_AGENTS_FEED=1`, [`crate::agents_runner::Service::new`] already
//!   reconciles active runs under the run/handoff locks. When agents are off, this pass still
//!   reconciles an existing `agents.db` under the same locks so no stale active row survives boot.
//! - Per-account `users/<id>/jobs/*.jsonl`: reconciles unfinished `code`, `browser`, `research`
//!   and `source` journals owned by this front (`front_only`, native executor enabled, or
//!   `.restore-reconcile` marker) via [`server_projects::task_store::Store::recover_reconcile`],
//!   flagging jobs with prior tool activity or pending approvals as `needs_reconcile`.
//!   Corrupted/unreadable journals are left untouched for operator review.

use crate::App;
use server_projects::task_store::{Options as StoreOptions, Store as TaskStore};
use std::path::Path;
use std::sync::Arc;

/// Optional marker file in `UI_DATA_DIR` created by restore tooling to force full journal
/// reconciliation even when paired behind legacy Node.
pub const RESTORE_MARKER: &str = ".restore-reconcile";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Options {
    pub agents: bool,
    pub code: bool,
    pub browser: bool,
    pub jobs: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Summary {
    pub agent_runs: usize,
    pub task_journals: usize,
}

/// Reconciles `data_dir` synchronously (for `spawn_blocking` at startup and unit tests).
/// Never creates missing `users/` or `jobs/` directories and never follows symlinks.
pub fn reconcile_dir(data_dir: &Path, opts: Options, now_ms: i64) -> Summary {
    let mut summary = Summary::default();

    if opts.agents {
        match crate::agents_runner::try_reconcile_store(data_dir, now_ms) {
            Ok(n) => summary.agent_runs = summary.agent_runs.saturating_add(n),
            Err(e) => eprintln!("noevia-server: startup reconcile agents.db skipped: {e}"),
        }
    }

    let mut kinds: Vec<String> = Vec::new();
    if opts.code {
        kinds.push("code".to_owned());
    }
    if opts.browser {
        kinds.push("browser".to_owned());
    }
    if opts.jobs {
        kinds.push("research".to_owned());
        kinds.push("source".to_owned());
    }
    if kinds.is_empty() {
        return summary;
    }

    let users_root = data_dir.join("users");
    let Ok(entries) = std::fs::read_dir(&users_root) else {
        return summary;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let user_dir = entry.path();
        let jobs_dir = user_dir.join("jobs");
        let Ok(jmeta) = std::fs::symlink_metadata(&jobs_dir) else {
            continue;
        };
        if !jmeta.file_type().is_dir() {
            continue;
        }
        let store = TaskStore::with(
            &user_dir,
            StoreOptions {
                kinds: Some(kinds.clone()),
                ..StoreOptions::default()
            },
            Box::new(server_projects::task_store::date_now),
            Box::new(String::new),
        );
        match store.recover_reconcile(&|_| false) {
            Ok(n) => summary.task_journals = summary.task_journals.saturating_add(n),
            Err(e) => eprintln!(
                "noevia-server: startup reconcile task journals skipped: {}",
                e.message
            ),
        }
    }

    summary
}

/// Runs startup/restore reconciliation before the server accepts requests.
pub async fn run(app: &Arc<App>) -> Summary {
    let Some(data_dir) = app.config.data_dir.clone() else {
        return Summary::default();
    };
    let marker = data_dir.join(RESTORE_MARKER).is_file();
    let opts = Options {
        agents: app.agents.is_none(),
        code: app.config.front_only || marker,
        browser: app.config.front_only || app.config.browser.executor || marker,
        jobs: app.config.front_only || marker,
    };
    let now = crate::identity::now_ms();
    let summary = tokio::task::spawn_blocking(move || reconcile_dir(&data_dir, opts, now))
        .await
        .unwrap_or_default();
    if summary.agent_runs > 0 || summary.task_journals > 0 {
        println!(
            "noevia-server: startup reconcile held {} agent run(s) and {} task journal(s)",
            summary.agent_runs, summary.task_journals
        );
    }
    summary
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use js_json::JValue;
    use server_agents::{NewEvent, Store as AgentsStore};
    use server_projects::task_store::{NewJob, Options as TaskOptions, Store as TaskStore};

    #[test]
    fn reconcile_dir_holds_restored_agent_runs_and_task_journals_with_external_effects() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path();

        // 1. Seed agents.db with a completed run, a queued run, and a running run that already sent an external effect.
        let (agent_done, agent_external) = {
            let store = AgentsStore::open(data_dir).unwrap();
            let done = store
                .create_run("u-1", "brief", "manual", "brief", "finished", 10)
                .unwrap()
                .unwrap();
            assert!(store.finish("u-1", &done, "done", None, 20).unwrap());

            let ext = store
                .create_run("u-1", "brief", "manual", "brief", "sent-external", 30)
                .unwrap()
                .unwrap();
            assert!(store.set_state("u-1", &ext, "running", None, 40).unwrap());
            store
                .append_event(
                    "u-1",
                    &ext,
                    50,
                    NewEvent {
                        event: "tool.started",
                        step: Some("send"),
                        tool: Some("external_post"),
                        arg: Some("idem-ext-1"),
                        ok: None,
                    },
                )
                .unwrap();
            store
                .append_event(
                    "u-1",
                    &ext,
                    55,
                    NewEvent {
                        event: "tool.completed",
                        step: Some("send"),
                        tool: Some("external_post"),
                        arg: Some("idem-ext-1"),
                        ok: Some(true),
                    },
                )
                .unwrap();
            (done, ext)
        };

        // 2. Seed users/u-1/jobs/*.jsonl with code, browser, research tasks (one with external tool call, one corrupted).
        let user_dir = data_dir.join("users").join("u-1");
        std::fs::create_dir_all(&user_dir).unwrap();
        let next = std::sync::atomic::AtomicU64::new(1);
        let ts = TaskStore::with(
            &user_dir,
            TaskOptions::default(),
            Box::new(|| 1000.0),
            Box::new(move || {
                let n = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                format!("00000000-0000-4000-8000-{n:012x}")
            }),
        );

        let code_ext = ts
            .create(NewJob {
                kind: "code",
                project_id: Some("proj-1"),
                parent_id: None,
                capabilities: &[],
            })
            .unwrap();
        ts.append(&code_ext, "job.started", JValue::Undefined)
            .unwrap();
        ts.append(
            &code_ext,
            "tool.started",
            JValue::obj([("tool", JValue::Str("external_deploy".into()))]),
        )
        .unwrap();
        ts.append(
            &code_ext,
            "tool.completed",
            JValue::obj([("tool", JValue::Str("external_deploy".into()))]),
        )
        .unwrap();

        let browser_run = ts
            .create(NewJob {
                kind: "browser",
                project_id: Some("proj-1"),
                parent_id: None,
                capabilities: &[],
            })
            .unwrap();
        ts.append(&browser_run, "job.started", JValue::Undefined)
            .unwrap();

        let code_done = ts
            .create(NewJob {
                kind: "code",
                project_id: Some("proj-1"),
                parent_id: None,
                capabilities: &[],
            })
            .unwrap();
        ts.append(&code_done, "job.started", JValue::Undefined)
            .unwrap();
        ts.append(&code_done, "job.completed", JValue::Undefined)
            .unwrap();

        let corrupt_id = "00000000-0000-4000-8000-ffffffffffff";
        std::fs::write(
            user_dir.join("jobs").join(format!("{corrupt_id}.jsonl")),
            "{corrupt\n{corrupt2\n",
        )
        .unwrap();

        // 3. Run startup reconcile.
        let summary = reconcile_dir(
            data_dir,
            Options {
                agents: true,
                code: true,
                browser: true,
                jobs: true,
            },
            500,
        );
        assert_eq!(summary.agent_runs, 1);
        assert_eq!(summary.task_journals, 2);

        // Verify agents.db outcomes.
        let store = AgentsStore::open(data_dir).unwrap();
        let r_ext = store.run("u-1", &agent_external).unwrap().unwrap();
        assert_eq!(r_ext.state, "interrupted");
        assert_eq!(r_ext.reason.as_deref(), Some("needs_reconcile"));
        assert_eq!(r_ext.error_code.as_deref(), Some("restart"));

        let r_done = store.run("u-1", &agent_done).unwrap().unwrap();
        assert_eq!(r_done.state, "done");

        // Verify task journals.
        let j_code = ts.get(&code_ext).unwrap().unwrap();
        assert_eq!(j_code.status.as_str(), Some("interrupted"));
        assert!(j_code
            .error
            .as_str()
            .is_some_and(|e| e.contains("needs_reconcile")));

        let j_browser = ts.get(&browser_run).unwrap().unwrap();
        assert_eq!(j_browser.status.as_str(), Some("interrupted"));

        let j_done = ts.get(&code_done).unwrap().unwrap();
        assert_eq!(j_done.status.as_str(), Some("completed"));

        assert!(ts.get(corrupt_id).unwrap_err().is_unreadable());

        // Idempotent on second start.
        let second = reconcile_dir(
            data_dir,
            Options {
                agents: true,
                code: true,
                browser: true,
                jobs: true,
            },
            600,
        );
        assert_eq!(second, Summary::default());
    }
}
