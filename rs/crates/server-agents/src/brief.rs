//! The daily brief's model answer check (PLAN.md section 4): strict JSON
//! `{"title": string, "points": [string, ...<=6], "links"?: [{"id": runId, "title": string}, ...<=6]}`.
//! Validated like the chat brain: anything else is rejected, never repaired; the caller then posts
//! the plain facts ([`fallback`]) instead, with no model text at all.
use serde_json::{json, Map, Value};

pub const MAX_TITLE: usize = 120;
pub const MAX_POINT: usize = 300;
pub const MAX_POINTS: usize = 6;
pub const MAX_LINKS: usize = 6;
/// The longest answer text looked at (bytes).
pub const MAX_ANSWER: usize = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Brief {
    pub title: String,
    pub points: Vec<String>,
    pub links: Vec<Link>,
}

impl Brief {
    /// The feed item's `body_json` (v2 `FeedItem` briefing variant: `points[]`, `links[]`, `source`).
    pub fn body(&self, source: &str) -> Value {
        json!({
            "points": self.points,
            "links": self.links.iter().map(|l| json!({"id": l.id, "title": l.title})).collect::<Vec<_>>(),
            "source": source,
        })
    }
}

/// One line of text the brief may show: trimmed, 1..=max chars, no control characters.
fn line(v: &Value, max: usize) -> Option<String> {
    let s = v.as_str()?.trim();
    if s.is_empty() || s.chars().count() > max || s.chars().any(char::is_control) {
        return None;
    }
    Some(s.to_owned())
}

/// Parses the model's answer. `runs` are the run ids the facts named: a link to anything else is a
/// rejection (the model may not invent ids). `None` = rejected.
pub fn parse(answer: &str, runs: &[String]) -> Option<Brief> {
    if answer.len() > MAX_ANSWER {
        return None;
    }
    let v: Value = serde_json::from_str(answer.trim()).ok()?;
    let o: &Map<String, Value> = v.as_object()?;
    if o.keys()
        .any(|k| !matches!(k.as_str(), "title" | "points" | "links"))
    {
        return None;
    }
    let title = line(o.get("title")?, MAX_TITLE)?;
    let points_v = o.get("points")?.as_array()?;
    if points_v.is_empty() || points_v.len() > MAX_POINTS {
        return None;
    }
    let points = points_v
        .iter()
        .map(|p| line(p, MAX_POINT))
        .collect::<Option<Vec<_>>>()?;
    let links = match o.get("links") {
        None => Vec::new(),
        Some(l) => {
            let arr = l.as_array()?;
            if arr.len() > MAX_LINKS {
                return None;
            }
            arr.iter()
                .map(|x| {
                    let lo = x.as_object()?;
                    if lo.keys().any(|k| !matches!(k.as_str(), "id" | "title")) {
                        return None;
                    }
                    let id = lo.get("id")?.as_str()?;
                    if !runs.iter().any(|r| r == id) {
                        return None;
                    }
                    Some(Link {
                        id: id.to_owned(),
                        title: line(lo.get("title")?, MAX_TITLE)?,
                    })
                })
                .collect::<Option<Vec<_>>>()?
        }
    };
    Some(Brief {
        title,
        points,
        links,
    })
}

/// The facts the brief is written from (all local reads; never model text).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    /// `(run id, title, state)` of runs that ended since the last brief.
    pub finished: Vec<(String, String, String)>,
    pub unread: i64,
    pub needs_you: i64,
    /// The chat model the engine has loaded.
    pub model: Option<String>,
}

impl Facts {
    pub fn run_ids(&self) -> Vec<String> {
        self.finished.iter().map(|(id, _, _)| id.clone()).collect()
    }

    /// The facts as the JSON the model reads (inside the untrusted-data frame).
    pub fn json(&self) -> Value {
        json!({
            "finishedRuns": self.finished.iter().map(|(id, t, s)| json!({"id": id, "title": t, "state": s})).collect::<Vec<_>>(),
            "unreadFeedItems": self.unread,
            "needsYou": self.needs_you,
            "engineModel": self.model,
        })
    }
}

fn clip(s: &str, max: usize) -> String {
    let t: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let t = t.trim();
    if t.chars().count() <= max {
        t.to_owned()
    } else {
        let mut out: String = t.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// The brief without a model: the facts as plain lines.
pub fn fallback(f: &Facts) -> Brief {
    let mut points = Vec::new();
    points.push(match f.finished.len() {
        0 => "No agent runs finished since the last brief.".to_owned(),
        1 => "1 agent run finished since the last brief.".to_owned(),
        n => format!("{n} agent runs finished since the last brief."),
    });
    points.push(format!(
        "{} unread feed items, {} waiting for you.",
        f.unread, f.needs_you
    ));
    points.push(match &f.model {
        Some(m) => clip(&format!("Engine: {m} is loaded."), MAX_POINT),
        None => "Engine: no chat model is loaded.".to_owned(),
    });
    let links = f
        .finished
        .iter()
        .take(MAX_LINKS)
        .map(|(id, t, _)| Link {
            id: id.clone(),
            title: clip(t, MAX_TITLE),
        })
        .collect();
    Brief {
        title: "Daily brief".to_owned(),
        points,
        links,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids() -> Vec<String> {
        vec!["a".repeat(32)]
    }

    #[test]
    fn a_well_formed_answer_is_taken_as_is() {
        let a = format!(
            r#"{{"title":"Morning","points":["One","Two"],"links":[{{"id":"{}","title":"Run"}}]}}"#,
            "a".repeat(32)
        );
        let b = parse(&a, &ids()).unwrap_or_else(|| Brief {
            title: String::new(),
            points: vec![],
            links: vec![],
        });
        assert_eq!(b.title, "Morning");
        assert_eq!(b.points, vec!["One", "Two"]);
        assert_eq!(b.links.len(), 1);
    }

    #[test]
    fn anything_else_is_rejected_not_repaired() {
        let bad = [
            "",
            "not json",
            "```json\n{\"title\":\"x\",\"points\":[\"y\"]}\n```",
            r#"{"title":"x","points":["y"],"extra":1}"#,
            r#"{"title":"","points":["y"]}"#,
            r#"{"title":"x","points":[]}"#,
            r#"{"title":"x","points":["1","2","3","4","5","6","7"]}"#,
            r#"{"title":"x","points":["a\u0007b"]}"#,
            r#"{"title":"x","points":[1]}"#,
            r#"{"title":"x","points":["y"],"links":[{"id":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","title":"made up"}]}"#,
            r#"{"title":"x","points":["y"],"links":[{"id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","title":"t","url":"http://x"}]}"#,
            r#"["title","points"]"#,
        ];
        for a in bad {
            assert!(parse(a, &ids()).is_none(), "{a:?}");
        }
        let long = format!(
            r#"{{"title":"{}","points":["y"]}}"#,
            "t".repeat(MAX_TITLE + 1)
        );
        assert!(parse(&long, &ids()).is_none());
    }

    #[test]
    fn the_fallback_is_facts_only() {
        let f = Facts {
            finished: vec![("a".repeat(32), "QA run".into(), "done".into())],
            unread: 2,
            needs_you: 0,
            model: Some("qa-model".into()),
        };
        let b = fallback(&f);
        assert_eq!(b.title, "Daily brief");
        assert_eq!(b.points.len(), 3);
        assert!(b.points.iter().any(|p| p.contains("qa-model")));
        assert_eq!(b.links.len(), 1);
        assert!(b.points.len() <= MAX_POINTS);
    }
}
