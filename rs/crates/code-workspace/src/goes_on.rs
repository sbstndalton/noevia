//! Going on with a finished task's work (code goes on, step A1): where its branch stands now, and a
//! new task's workspace that starts there.
//!
//! Only new commits are ever added: no branch is reset, forced or removed here. "Main" is the
//! source repository's own HEAD, where every new task starts too.

use crate::pipeline::coded;
use crate::{branch_name_ok, hostile, opt_str, realpath, s, with, Claim, Error, Workspaces};
use js_json::JValue;

/// Where a finished task's work is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Standing {
    pub repo: String,
    pub branch: String,
    /// The branch the source repository has open, `None` when it has none open.
    pub base: Option<String>,
    /// The branch's tip, `None` when the branch is not there.
    pub tip: Option<String>,
    /// The first commit the chain of tasks started from.
    pub root: Option<String>,
    /// Main has commits the branch does not have.
    pub base_moved: bool,
    /// The branch has work, and all of it is in main (merged, or squashed).
    pub merged: bool,
    /// The branch had work and is not there any more.
    pub gone: bool,
    /// The task was cut off: what it did last was never saved to a branch.
    pub unsaved: bool,
    /// Every commit of the branch is in main, also when it has none of its own.
    in_main: bool,
    /// One of his own folders has the branch open: git takes nothing new into it from outside.
    open: bool,
}

/// [`Standing::folder`] where the earlier task left nothing.
pub const NOTHING_SAVED: &str = "Nothing was changed then, and the folder is main as it is today.";

/// Where the new task started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum From {
    /// The same branch, at its tip.
    Branch,
    /// A branch of its own that begins at the earlier one's tip.
    Beside,
    /// A branch of its own that begins at main.
    Main,
}

impl From {
    pub fn name(self) -> &'static str {
        match self {
            From::Branch => "branch",
            From::Beside => "beside",
            From::Main => "main",
        }
    }
}

impl Standing {
    /// What the person has to agree to before a new task goes on without part of the earlier work.
    pub fn missing(&self) -> Option<&'static str> {
        if self.unsaved {
            Some("work_unsaved")
        } else if self.gone {
            Some("branch_gone")
        } else {
            None
        }
    }

    pub fn from(&self) -> From {
        match self.tip {
            // The folder every task starts from has the branch itself open: his tip is "main" then.
            Some(_) if self.base.as_deref() == Some(self.branch.as_str()) => From::Beside,
            Some(_) if self.in_main => From::Main,
            // A claim that was cut off still holds its branch, and git adds nothing to an open one.
            Some(_) if self.unsaved || self.open => From::Beside,
            Some(_) => From::Branch,
            None => From::Main,
        }
    }

    /// One sentence for the agent about what a task that goes on from here finds in its folder.
    pub fn folder(&self) -> &'static str {
        match self.from() {
            From::Main if self.merged => {
                "That work is in main now, and the folder is main as it is today."
            }
            From::Main if self.gone || self.unsaved => {
                "That work is gone: the folder is main as it is today, without it."
            }
            From::Main => NOTHING_SAVED,
            _ if self.unsaved => {
                "The last task was cut off: the folder holds what was saved before, not what it did last."
            }
            _ if self.base_moved => {
                "The folder holds the work as it was left then. Main has moved on since, and the folder does not have that."
            }
            _ => "The folder holds the work as it was left then.",
        }
    }

    /// As the page gets it.
    pub fn view(&self) -> JValue {
        JValue::obj([
            ("branch", s(&self.branch)),
            ("base", opt_str(self.base.clone())),
            ("baseMoved", JValue::Bool(self.base_moved)),
            ("merged", JValue::Bool(self.merged)),
            ("gone", JValue::Bool(self.gone)),
            ("unsaved", JValue::Bool(self.unsaved)),
        ])
    }
}

fn text(record: &JValue, key: &str) -> Option<String> {
    let v = record.get(key).as_str()?;
    (!v.is_empty()).then(|| v.to_string())
}

impl Workspaces {
    /// `git …` in the source repository; `None` when it says no or fails.
    fn says(&self, repo: &str, list: &[&str]) -> Option<String> {
        self.run(&hostile(list), Some(repo)).ok()
    }

    /// Where the work of a finished task stands; `None` when it never got a workspace.
    pub fn standing(&self, task_id: &str) -> Result<Option<Standing>, Error> {
        let _held = self.guard();
        Ok(self.read(task_id)?.map(|record| self.stands(&record)))
    }

    fn stands(&self, record: &JValue) -> Standing {
        let (repo, branch) = (
            text(record, "repo").unwrap_or_default(),
            text(record, "branch").unwrap_or_default(),
        );
        let root = text(record, "rootSha").or_else(|| text(record, "baseSha"));
        let commit = |rev: &str| {
            let rev = format!("{rev}^{{commit}}");
            self.says(&repo, &["rev-parse", "--verify", "--quiet", &rev])
                .filter(|sha| !sha.is_empty())
        };
        let tip = Some(&branch)
            .filter(|b| branch_name_ok(b))
            .and_then(|b| commit(&format!("refs/heads/{b}")));
        let main = commit("HEAD");
        let inside = |a: &str, b: &str| {
            self.says(&repo, &["merge-base", "--is-ancestor", a, b])
                .is_some()
        };
        let had_work = text(record, "headSha").is_some_and(|head| Some(head) != root);
        let mut out = Standing {
            gone: tip.is_none() && had_work,
            unsaved: record.get("status").as_str() != Some("released"),
            base: self
                .says(&repo, &["symbolic-ref", "--quiet", "--short", "HEAD"])
                .filter(|b| !b.is_empty()),
            ..Standing::default()
        };
        if let (Some(tip), Some(main)) = (&tip, &main) {
            out.base_moved = !inside(main, tip);
            let own = Some(tip) != root.as_ref();
            // He looks at the work itself, without a branch: that is not main, and merges nothing.
            let looked_at = own && out.base.is_none() && tip == main;
            out.in_main = !looked_at && (inside(tip, main) || self.squashed(&repo, tip, main));
            out.merged = out.in_main && own && out.base.as_deref() != Some(branch.as_str());
        }
        out.open = self
            .says(&repo, &["worktree", "list", "--porcelain"])
            .is_none_or(|list| {
                let wanted = format!("branch refs/heads/{branch}");
                list.lines().any(|line| line == wanted)
            });
        Standing {
            repo,
            branch,
            tip,
            root,
            ..out
        }
    }

    /// Whether merging the branch would change nothing in main: its work is there although its
    /// commits are not. A conflict, or a git that cannot say, is a no.
    fn squashed(&self, repo: &str, tip: &str, main: &str) -> bool {
        let tree = self.says(repo, &["rev-parse", &format!("{main}^{{tree}}")]);
        let merged = self.says(repo, &["merge-tree", "--write-tree", main, tip]);
        matches!((tree, merged), (Some(a), Some(b)) if !a.is_empty() && a == b.trim())
    }

    /// [`Workspaces::standing`] of the nearest task of `before` (newest first) that has a workspace: one
    /// whose start failed left none, and the work is still where the task before it put it.
    pub fn nearest(&self, before: &[String]) -> Result<Option<Standing>, Error> {
        let _held = self.guard();
        Ok(self.nearest_record(before)?.map(|r| self.stands(&r)))
    }

    fn nearest_record(&self, before: &[String]) -> Result<Option<JValue>, Error> {
        for id in before {
            if let Some(record) = self.read(id)? {
                return Ok(Some(record));
            }
        }
        Ok(None)
    }

    /// The workspace of a new task that goes on with the work of the finished tasks `before`, newest
    /// first ([`Standing::from`] of the nearest that has one). Without `without`, work that is missing
    /// refuses it: it never starts from main in silence. `claim.repo_path` must be their repository.
    pub fn go_on(
        &self,
        claim: Claim<'_>,
        before: &[String],
        without: bool,
    ) -> Result<(JValue, From), Error> {
        let _held = self.guard();
        let earlier = before.first().map_or("", String::as_str);
        let Some(record) = self.nearest_record(before)? else {
            // None of them ever had a workspace: nothing is missing.
            let made = self.claim_at(&claim, None)?;
            return Ok((self.next_of(&made, earlier, None, From::Main)?, From::Main));
        };
        if realpath(claim.repo_path).as_deref() != record.get("repo").as_str() {
            return Err(coded(
                "other_folder",
                "The earlier task worked in another folder.",
            ));
        }
        let standing = self.stands(&record);
        if let Some(code) = standing.missing().filter(|_| !without) {
            return Err(coded(code, missing_text(code)));
        }
        let from = standing.from();
        let (branch, start, root) = match from {
            From::Branch => (
                Some(standing.branch.as_str()),
                standing.tip.as_deref(),
                standing.root.clone(),
            ),
            From::Beside => (None, standing.tip.as_deref(), standing.root.clone()),
            From::Main => (None, None, None),
        };
        let claim = Claim { branch, ..claim };
        let made = self.claim_at(&claim, start)?;
        let record = self.next_of(&made, earlier, root, from)?;
        if matches!(from, From::Branch) {
            // Its turn may rewrite the commits that were there before it.
            self.beside_next(claim.task_id)?;
        }
        Ok((record, from))
    }

    /// Notes on a claim what it goes on from.
    fn next_of(
        &self,
        made: &JValue,
        earlier: &str,
        root: Option<String>,
        from: From,
    ) -> Result<JValue, Error> {
        let root = root.map_or_else(|| made.get("baseSha").clone(), JValue::Str);
        self.write(with(
            made,
            vec![
                ("continues", s(earlier)),
                ("rootSha", root),
                ("from", s(from.name())),
            ],
        ))
    }
}

/// What a refusal of [`Standing::missing`] says.
pub fn missing_text(code: &str) -> &'static str {
    if code == "work_unsaved" {
        "The earlier task was cut off, and what it did last was never saved. Send again to go on from what is saved."
    } else {
        "The earlier work is no longer there. Send again to start from main without it."
    }
}
