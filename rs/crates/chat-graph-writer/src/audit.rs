//! The memory audit ring (Brain v2, PR 2a): the denials and the Diary grants of [`crate::scope::PolicyGate`],
//! kept per account in memory, newest last, `CAPACITY` events each.
//!
//! Only what matters is kept: a denial, or a grant of the Diary to another surface. An ordinary allow
//! (a project chat reading its own project, or the global scope) is not recorded; at one turn per request that
//! would be thousands of rows a year with nothing to see in them. An event holds kinds and a character
//! count only: never a title, a message, a project or chat id, or a path.

use crate::scope::{Action, Caller, Decision, PolicyGate, Reason, Settings, Target};
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

/// Events kept per account.
pub const CAPACITY: usize = 200;

/// What was recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Denied(Reason),
    /// The Diary was shared with another surface (minted by a later change).
    DiaryGrant,
}

impl Outcome {
    pub fn kind(self) -> &'static str {
        match self {
            Outcome::Denied(_) => "deny",
            Outcome::DiaryGrant => "diary-grant",
        }
    }

    pub fn reason(self) -> &'static str {
        match self {
            Outcome::Denied(r) => r.as_str(),
            Outcome::DiaryGrant => "granted",
        }
    }
}

/// One recorded event (kinds only).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub at_ms: i64,
    pub surface: &'static str,
    pub action: &'static str,
    pub target: &'static str,
    pub outcome: Outcome,
    /// Characters involved (0 for a denial).
    pub chars: usize,
}

/// The per-account rings.
#[derive(Default)]
pub struct AuditLog {
    rings: Mutex<HashMap<String, VecDeque<Event>>>,
}

impl AuditLog {
    pub fn new() -> Self {
        AuditLog::default()
    }

    fn push(&self, user: &str, event: Event) {
        let mut rings = self.rings.lock().unwrap_or_else(|e| e.into_inner());
        let ring = rings.entry(user.to_owned()).or_default();
        if ring.len() >= CAPACITY {
            ring.pop_front();
        }
        ring.push_back(event);
    }

    /// Records a Diary grant to `caller`'s surface for `action` on `target` (`chars` of Diary text handed over).
    pub fn record_diary_grant(
        &self,
        user: &str,
        caller: &Caller,
        action: Action,
        target: &Target,
        chars: usize,
        now_ms: i64,
    ) {
        self.push(
            user,
            Event {
                at_ms: now_ms,
                surface: caller.surface.as_str(),
                action: action.as_str(),
                target: target.kind(),
                outcome: Outcome::DiaryGrant,
                chars,
            },
        );
    }

    /// [`PolicyGate::check`], and a denial is recorded for `user`; an allow is not.
    pub fn check(
        &self,
        user: &str,
        caller: &Caller,
        settings: Option<&Settings>,
        action: Action,
        target: &Target,
        now_ms: i64,
    ) -> Decision {
        let decision = PolicyGate::check(caller, settings, action, target);
        if let Decision::Deny(reason) = decision {
            self.push(
                user,
                Event {
                    at_ms: now_ms,
                    surface: caller.surface.as_str(),
                    action: action.as_str(),
                    target: target.kind(),
                    outcome: Outcome::Denied(reason),
                    chars: 0,
                },
            );
        }
        decision
    }

    /// The account's events, oldest first (empty for an unknown account).
    pub fn events(&self, user: &str) -> Vec<Event> {
        let rings = self.rings.lock().unwrap_or_else(|e| e.into_inner());
        rings
            .get(user)
            .map(|r| r.iter().cloned().collect())
            .unwrap_or_default()
    }
}
