//! Routing modes' deterministic pre-rules and chat.cjs's cloud hold of tool results (#779, slice
//! P5d, part 3): moved to [`chat_egress::pre_rules`] (#844 PR-A), so the native executor's tool
//! gate and this crate share one copy; re-exported here unchanged. Still replayed by
//! `tests/node_prerules.rs` on `tests/fixtures/node-prerules.v1.json` (written by
//! `tests/record_prerules.cjs`); no named differences.

pub use chat_egress::pre_rules::*;
