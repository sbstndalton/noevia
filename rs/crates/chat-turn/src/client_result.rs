//! `server/tool-result-client.cjs` (#3494): the client's copy of a tool result.
//!
//! The client was sent only the first 300 characters of each tool result (about 200 after the compaction note), so a
//! reply that cites a web search could not be checked against what the search returned. The client now gets up to
//! [`PER_RESULT`] units of each result (the client's own limit), with a total per reply of [`PER_TURN`] so a long tool
//! loop cannot grow the stream or the saved chat without bound. Once that total is spent, each further result keeps
//! [`FLOOR`]. The model's own copy is unchanged (`reduce_tool_result` with the tool result cap).
//!
//! Lengths and cuts count UTF-16 code units as `String.prototype.length` and `slice` do, and a cut never leaves half
//! of a surrogate pair.

use js_json::wtf16;

/// `TOOL_RESULT_CLIENT_CHARS`.
pub const PER_RESULT: usize = 4000;
/// `TOOL_RESULT_CLIENT_TURN_CHARS`.
pub const PER_TURN: usize = 16000;
/// `TOOL_RESULT_CLIENT_FLOOR`.
pub const FLOOR: usize = 300;

/// `headUnits(text, max)`: the first `max` UTF-16 units of `text`, never ending on half of a surrogate pair.
#[must_use]
pub fn head_units(text: &str, max: usize) -> String {
    if wtf16::len(text) <= max {
        return text.to_owned();
    }
    // `slice` keeps the high surrogate of a pair it cuts in half, as JS does; that one goes too.
    let mut out = wtf16::slice(text, max);
    if out
        .chars()
        .next_back()
        .and_then(wtf16::lone_unit)
        .is_some_and(|u| (0xD800..=0xDBFF).contains(&u))
    {
        out.pop();
    }
    out
}

/// One reply's budget (`createClientResultBudget`): gives the client's text for each tool result in turn.
#[derive(Debug, Clone)]
pub struct ClientResults {
    per_result: usize,
    floor: usize,
    left: usize,
}

impl Default for ClientResults {
    fn default() -> Self {
        Self::new(PER_RESULT, PER_TURN, FLOOR)
    }
}

impl ClientResults {
    #[must_use]
    pub fn new(per_result: usize, per_turn: usize, floor: usize) -> Self {
        Self {
            per_result,
            floor,
            left: per_turn,
        }
    }

    /// The client's text for one tool result, charged to the reply's total.
    pub fn take(&mut self, result: &str) -> String {
        let out = head_units(result, self.floor.max(self.per_result.min(self.left)));
        self.left = self.left.saturating_sub(wtf16::len(&out));
        out
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_never_splits_a_pair() {
        assert_eq!(head_units("ab\u{1F600}", 3), "ab");
        assert_eq!(head_units("ab\u{1F600}", 4), "ab\u{1F600}");
        assert_eq!(head_units("short", 3), "sho");
        assert_eq!(head_units("short", 9), "short");
    }

    #[test]
    fn the_reply_budget_is_spent_then_the_floor_applies() {
        let big = "a".repeat(10000);
        let mut take = ClientResults::default();
        let lens: Vec<usize> = (0..5).map(|_| take.take(&big).len()).collect();
        assert_eq!(lens, [4000, 4000, 4000, 4000, 300]);
        let mut part = ClientResults::new(4000, 5000, 300);
        assert_eq!(part.take(&big).len(), 4000);
        assert_eq!(part.take(&big).len(), 1000, "what is left of the total");
        assert_eq!(part.take(&big).len(), 300, "the floor");
    }
}
