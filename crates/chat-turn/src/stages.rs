//! #3570: where a reply's time goes. One log line per turn with the milliseconds of each stage and nothing
//! else: the stage names (`prepare`, `prefetch`, `round<n>`, `round<n>.first`, `tool.<name>`, `first`) and
//! whole milliseconds. No message, reply, argument or result text ever reaches it. The next profile of a
//! slow turn reads these instead of estimating.

use std::fmt::Write;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Stages {
    items: Vec<(String, u64)>,
}

impl Stages {
    /// Records a stage that took `ms` (negative or not-a-number counts as 0; fractions are rounded).
    pub fn add(&mut self, name: &str, ms: f64) {
        let whole = if ms.is_finite() && ms > 0.0 {
            // u64 from f64: a duration in milliseconds.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let w = ms.round() as u64;
            w
        } else {
            0
        };
        self.items.push((name.to_string(), whole));
    }

    /// The turn's line, `[stages] prepare=812 prefetch=6400 round0=9100 ...`; `None` when nothing was timed.
    pub fn line(&self) -> Option<String> {
        if self.items.is_empty() {
            return None;
        }
        let mut line = String::from("[stages]");
        for (name, ms) in &self.items {
            let _ = write!(line, " {name}={ms}");
        }
        Some(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_carries_names_and_whole_milliseconds_only() {
        let mut s = Stages::default();
        assert_eq!(s.line(), None);
        s.add("prepare", 812.4);
        s.add("round0.first", 0.0);
        s.add("tool.web_search", 6400.6);
        s.add("round1", -5.0);
        s.add("first", f64::NAN);
        assert_eq!(
            s.line().as_deref(),
            Some("[stages] prepare=812 round0.first=0 tool.web_search=6401 round1=0 first=0")
        );
    }
}
