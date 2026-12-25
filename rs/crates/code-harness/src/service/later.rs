//! Tasks whose question was declined while they could not go on: a "no" is taken at any time, and the task
//! goes on without the action once the model engine and the project are free. A small mark beside the
//! waiting messages names each of them, so nobody's other tasks are opened to find them; whether one
//! really is to go on, its journal says.

use super::{fail, Resolved, Service, Tenant};
use crate::executor::Fail;
use js_json::JValue;
use server_projects::task_journals::{valid_id, Job};
use std::path::{Path, PathBuf};
use std::sync::PoisonError;

const MISSING: &str =
    "The task\u{2019}s work could not be taken up again after your answer, so it stopped.";

/// A task that goes on without the action.
#[derive(Debug, Clone)]
pub struct Declined {
    pub project_id: String,
    pub task_id: String,
}

fn mark(dir: &Path, task_id: &str) -> PathBuf {
    dir.join("code-queue").join(format!("{task_id}.later"))
}

impl Service {
    pub(super) fn mark_later(&self, tenant: &Tenant, task_id: &str) -> Result<(), Fail> {
        let file = mark(&tenant.dir, task_id);
        let made = std::fs::create_dir_all(file.parent().unwrap_or(&tenant.dir))
            .and_then(|()| std::fs::write(&file, ""));
        made.map_err(|_| fail(503, "Your answer could not be kept. Try again shortly."))
    }

    /// The account's tasks that are to go on after a no.
    pub fn declined(&self, dir: &str) -> Vec<Declined> {
        let mut found = Vec::new();
        let marks = std::fs::read_dir(Path::new(dir).join("code-queue"));
        for entry in marks.into_iter().flatten().flatten() {
            let name = entry.file_name().into_string().unwrap_or_default();
            let Some(id) = name.strip_suffix(".later").filter(|id| valid_id(id)) else {
                continue;
            };
            let Ok(tenant) = self.tenant(dir) else {
                return found;
            };
            match tenant.store.get(id) {
                Ok(Some(job)) if job.resumes().is_some() => {
                    if let Some(project) = job.project_id.as_str() {
                        found.push(Declined {
                            project_id: project.to_string(),
                            task_id: id.to_string(),
                        });
                    }
                }
                // Its no may be on the way to the journal at this moment.
                Ok(Some(job)) if job.waits().is_some() => {}
                Ok(_) => drop(std::fs::remove_file(entry.path())),
                Err(_) => {}
            }
        }
        found
    }

    /// Lets the task go on without the action, as the person who declined it. An error leaves it for the
    /// next look, unless its work is gone: then it ends and says so.
    pub fn resume(
        &self,
        dir: &str,
        user_id: Option<&str>,
        one: &Declined,
        resolve: &dyn Fn(Option<&str>) -> Result<Resolved, Fail>,
    ) -> Result<(), Fail> {
        let tenant = self.tenant(dir)?;
        let id = one.task_id.as_str();
        let _one = tenant
            .starting
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let resumes = || -> Option<Job> {
            let job = tenant.store.get(id).ok().flatten()?;
            let mine = job.project_id.as_str() == Some(&one.project_id);
            (mine && job.resumes().is_some()).then_some(job)
        };
        let gone = || fail(409, "This task has gone on already.");
        let job = resumes().ok_or_else(gone)?;
        let parked = job.resumes().ok_or_else(gone)?;
        let woken = self.wake(
            &tenant,
            user_id,
            &one.project_id,
            id,
            &job,
            parked,
            "deny",
            resolve,
            &|| resumes().is_some(),
        );
        if let Err(e) = &woken {
            if e.result.get("code").as_str() == Some("work_missing") {
                let why = JValue::obj([("error", JValue::Str(MISSING.into()))]);
                tenant.executor.idle(id, || {
                    resumes().map(|_| tenant.store.append(id, "job.failed", why))
                });
                self.changed();
            }
        }
        woken
    }
}
