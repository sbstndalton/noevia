//! Pure Diary corpus rendering, marker, edit and month-append transforms.
//!
//! These functions mirror the format-level Python corpus helpers. They do no
//! filesystem, journal, authorization, service, or model work. Callers retain
//! consent, duplicate protection and write durability responsibilities.
use chrono::{Datelike, NaiveDate, NaiveTime, Weekday};
use sha2::{Digest, Sha256};

mod unicode;

fn py_space(c: char) -> bool {
    matches!(c, '\u{0009}'..='\u{000d}' | '\u{001c}'..='\u{0020}' | '\u{0085}' | '\u{00a0}'
        | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}')
}

fn py_strip(s: &str) -> &str {
    s.trim_matches(py_space)
}

fn line_break(c: char) -> bool {
    matches!(
        c,
        '\r' | '\n'
            | '\u{000b}'
            | '\u{000c}'
            | '\u{001c}'
            | '\u{001d}'
            | '\u{001e}'
            | '\u{0085}'
            | '\u{2028}'
            | '\u{2029}'
    )
}

fn line_break_runs_to_space(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_break = false;
    for c in s.chars() {
        if line_break(c) {
            if !in_break {
                out.push(' ');
            }
            in_break = true;
        } else {
            out.push(c);
            in_break = false;
        }
    }
    out
}

fn py_splitlines_keepends(s: &str) -> Vec<&str> {
    let mut result = Vec::new();
    let mut start = 0;
    let mut iter = s.char_indices().peekable();
    while let Some((index, c)) = iter.next() {
        if line_break(c) {
            let mut end = index + c.len_utf8();
            if c == '\r' && iter.peek().is_some_and(|(_, next)| *next == '\n') {
                iter.next();
                end += 1;
            }
            if let Some(line) = s.get(start..end) {
                result.push(line);
            }
            start = end;
        }
    }
    if let Some(last) = s.get(start..) {
        if !last.is_empty() {
            result.push(last);
        }
    }
    result
}

fn heading_line(body: &str) -> bool {
    let hashes = body.bytes().take_while(|b| *b == b'#').count();
    (1..=6).contains(&hashes)
        && body
            .as_bytes()
            .get(hashes)
            .is_none_or(|b| matches!(b, b' ' | b'\t'))
}

fn role_line(body: &str) -> bool {
    ["**Me:**", "**Assistant:**", "**Claude:**", "**Novie:**"]
        .iter()
        .any(|prefix| body.starts_with(prefix))
}

fn marker_open_end(s: &str, at: usize) -> Option<usize> {
    let after_open = at.checked_add(4)?;
    if s.get(at..after_open)? != "<!--" {
        return None;
    }
    let tail = s.get(after_open..)?;
    let mut rest = tail;
    while let Some(c) = rest.chars().next() {
        if !py_space(c) {
            break;
        }
        rest = rest.get(c.len_utf8()..)?;
    }
    if rest.starts_with("xid:") {
        Some(after_open)
    } else {
        None
    }
}

fn escape_marker_open(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut offset = 0;
    while let Some(relative) = s.get(offset..).and_then(|tail| tail.find("<!--")) {
        let Some(at) = offset.checked_add(relative) else {
            break;
        };
        if let Some(before) = s.get(offset..at) {
            out.push_str(before);
        }
        if marker_open_end(s, at).is_some() {
            out.push_str("<\\!--");
        } else {
            out.push_str("<!--");
        }
        offset = at + 4;
    }
    if let Some(tail) = s.get(offset..) {
        out.push_str(tail);
    }
    out
}

/// Prefix structural Markdown lines and escape xid comment openers in prose.
/// Matching uses Python 3.12 `str.splitlines(keepends=True)` and `str.strip` rules.
pub fn escape_entry_text(text: &str) -> String {
    let text = escape_marker_open(text);
    let mut out = String::with_capacity(text.len());
    for (index, line) in py_splitlines_keepends(&text).into_iter().enumerate() {
        let body = line.trim_end_matches(line_break);
        let end = line.get(body.len()..).unwrap_or_default();
        if index > 0 && heading_line(body) {
            out.push('\\');
            out.push_str(body);
        } else if role_line(body) {
            out.push_str("\\*\\*");
            out.push_str(body.get(2..).unwrap_or_default());
        } else {
            out.push_str(body);
        }
        out.push_str(end);
    }
    out
}

fn weekday_name(day: Weekday) -> &'static str {
    match day {
        Weekday::Mon => "Monday",
        Weekday::Tue => "Tuesday",
        Weekday::Wed => "Wednesday",
        Weekday::Thu => "Thursday",
        Weekday::Fri => "Friday",
        Weekday::Sat => "Saturday",
        Weekday::Sun => "Sunday",
    }
}

fn month_name(month: u32) -> Option<&'static str> {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    MONTHS.get(month.checked_sub(1)? as usize).copied()
}

/// Canonical English header for a Python-representable date (years 1..=9999).
/// `None` rejects `chrono` dates outside Python's `datetime.date` range.
pub fn canonical_day_header(day: NaiveDate) -> Option<String> {
    if !(1..=9999).contains(&day.year()) {
        return None;
    }
    Some(format!(
        "## {}, {} {}, {}",
        weekday_name(day.weekday()),
        month_name(day.month())?,
        day.day(),
        day.year()
    ))
}

/// Render a fixed-time subsection header; the caller supplies `now`.
pub fn render_subsection_header(now: NaiveTime, topic: &str) -> String {
    let topic = line_break_runs_to_space(topic);
    let topic = py_strip(&topic);
    if topic.is_empty() {
        format!("### {}", now.format("%H:%M"))
    } else {
        format!("### {} — {}", now.format("%H:%M"), topic)
    }
}

/// Render one exchange with the canonical hidden marker.
pub fn render_exchange(me: &str, claude: &str, xid: &str) -> String {
    format!(
        "**Me:** {}\n\n**Assistant:** {}\n\n<!-- xid:{} -->\n",
        escape_entry_text(py_strip(me)),
        escape_entry_text(py_strip(claude)),
        xid
    )
}

pub fn render_subsection_block(header: &str, body: &str) -> String {
    format!("### {}\n\n{}\n", py_strip(header), py_strip(body))
}

fn marker_match_end(s: &str, at: usize) -> Option<usize> {
    let after_open = marker_open_end(s, at)?;
    let mut rest = s.get(after_open..)?;
    let mut consumed = after_open;
    while let Some(c) = rest.chars().next() {
        if !py_space(c) {
            break;
        }
        consumed += c.len_utf8();
        rest = rest.get(c.len_utf8()..)?;
    }
    rest = rest.strip_prefix("xid:")?;
    consumed += 4;
    let xid_len = rest
        .bytes()
        .take_while(|b| b.is_ascii_hexdigit() || *b == b'-')
        .count();
    if xid_len == 0 {
        return None;
    }
    // Without a space before it the closing "--" is read as part of the id: Python's pattern gives
    // it back.
    if xid_len > 2 && rest.get(..xid_len)?.ends_with("--") && rest.get(xid_len..)?.starts_with('>')
    {
        return Some(consumed + xid_len + 1);
    }
    consumed += xid_len;
    rest = rest.get(xid_len..)?;
    while let Some(c) = rest.chars().next() {
        if !py_space(c) {
            break;
        }
        consumed += c.len_utf8();
        rest = rest.get(c.len_utf8()..)?;
    }
    if rest.starts_with("-->") {
        Some(consumed + 3)
    } else {
        None
    }
}

/// Remove every Python `MARKER_RE` match, retaining all surrounding bytes.
pub fn strip_markers(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut offset = 0;
    while let Some(relative) = text.get(offset..).and_then(|tail| tail.find("<!--")) {
        let Some(at) = offset.checked_add(relative) else {
            break;
        };
        if let Some(before) = text.get(offset..at) {
            out.push_str(before);
        }
        if let Some(end) = marker_match_end(text, at) {
            offset = end;
        } else {
            out.push_str("<!--");
            offset = at + 4;
        }
    }
    if let Some(tail) = text.get(offset..) {
        out.push_str(tail);
    }
    out
}

/// `MARKER_RE.search(line)`: the mark of any exchange, however its spaces are written.
fn any_marker(line: &str) -> bool {
    line.match_indices("<!--")
        .any(|(at, _)| marker_match_end(line, at).is_some())
}

/// Python's `[^\W\d_]`: a letter of any language.
fn letter(c: char) -> bool {
    c.is_alphanumeric() && unicode::decimal(c).is_none()
}

/// `s` after `min` to `max` ASCII digits, as many as there are.
fn after_digits(s: &str, min: usize, max: usize) -> Option<&str> {
    let count = s.bytes().take(max).take_while(u8::is_ascii_digit).count();
    if count < min {
        return None;
    }
    s.get(count..)
}

/// Whether a date begins here: `2030-05-04` or `May 4, 2030`, and no word goes on behind it.
fn date_begins(s: &str) -> bool {
    let iso = || {
        let rest = after_digits(s, 4, 4)?.strip_prefix('-')?;
        after_digits(after_digits(rest, 2, 2)?.strip_prefix('-')?, 2, 2)
    };
    let named = || {
        let rest = s.trim_start_matches(letter);
        if rest.len() == s.len() {
            return None;
        }
        let rest = after_digits(rest.strip_prefix(' ')?, 1, 2)?;
        after_digits(rest.strip_prefix(", ")?, 4, 4)
    };
    iso().or_else(named).is_some_and(|rest| {
        !rest
            .chars()
            .next()
            .is_some_and(|c| c.is_alphanumeric() || c == '_')
    })
}

/// Python's `_DAY_TITLE_RE`: a heading with one `#` that is a date, with one word before it or none.
fn day_title(line: &str) -> bool {
    let Some(rest) = line.strip_prefix("# ") else {
        return false;
    };
    let rest = rest.trim_start_matches(' ');
    if date_begins(rest) {
        return true;
    }
    let word = rest.trim_start_matches(letter);
    if word.len() == rest.len() {
        return false;
    }
    let word = word.strip_prefix('.').unwrap_or(word);
    let word = word.strip_prefix(',').unwrap_or(word);
    let date = word.trim_start_matches(' ');
    date.len() < word.len() && date_begins(date)
}

pub fn has_marker(text: &str, xid: &str) -> bool {
    text.contains(&format!("<!-- xid:{xid} -->"))
}

fn exchange_bounds<'a>(text: &'a str, xid: &str) -> Option<(Vec<&'a str>, usize, usize)> {
    let marker = format!("<!-- xid:{xid} -->");
    if !text.contains(&marker) {
        return None;
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let marker_idx = lines.iter().position(|line| line.contains(&marker))?;
    let mut noted = false;
    for index in (0..marker_idx).rev() {
        let line = lines.get(index)?;
        // The exchange above ends at its mark, also when that stands on the line of its opener.
        if any_marker(line) {
            return None;
        }
        // One exchange has one note, an empty line before its label. Two of them are two exchanges,
        // the upper one without a mark. Labels inside saved words are escaped; in an entry from
        // before that, one right under a line of words is still taken for words.
        let label = ["**Assistant:**", "**Claude:**", "**Novie:**"]
            .iter()
            .any(|prefix| line.starts_with(prefix))
            && index
                .checked_sub(1)
                .and_then(|above| lines.get(above))
                .is_some_and(|above| py_strip(above).is_empty());
        if label && noted {
            return None;
        }
        noted |= label;
        if line.starts_with("**Me:**") {
            return Some((lines, index, marker_idx));
        }
        // Another day begins at its title: the next opener on the way up is not this one's.
        if line.starts_with("## ") || line.starts_with("### ") || day_title(line) {
            return None;
        }
    }
    None
}

/// The exact block hashed for optimistic diary edits. Duplicate markers select
/// the first line containing the exact marker, matching the Python helper.
pub fn exchange_text(text: Option<&str>, xid: &str) -> Option<String> {
    let (lines, start, end) = exchange_bounds(text?, xid)?;
    Some(py_strip(&lines.get(start..end)?.join("\n")).to_owned())
}

/// What a day already holds next to an import (noevia#2978).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct DayMatch {
    /// The xid of an entry saved with exactly the compared text.
    pub exact: Option<String>,
    /// The day holds something else too.
    pub differs: bool,
    /// The xids of those other entries.
    pub others: Vec<String>,
}

/// Anything but blank lines and headings.
fn written(lines: &[&str]) -> bool {
    lines.iter().any(|line| {
        let rest = line.trim_start_matches('#');
        let heading = (1..=6).contains(&(line.len() - rest.len()))
            && (rest.is_empty() || rest.starts_with([' ', '\t']));
        !py_strip(line).is_empty() && !heading
    })
}

/// Python `compare_day`: `text` against `me`/`claude` for `day`. `whole` is for a document that
/// belongs to one day: text above any day header counts too. Only line endings are normalised.
pub fn compare_day(text: &str, day: NaiveDate, me: &str, claude: &str, whole: bool) -> DayMatch {
    let unix = |v: &str| v.replace("\r\n", "\n").replace('\r', "\n");
    let probe = "00000000";
    let block = exchange_text(
        Some(&render_exchange(&unix(me), &unix(claude), probe)),
        probe,
    );
    // An edit writes an entry with no reply without the Assistant label.
    let bare = block
        .as_deref()
        .filter(|_| py_strip(claude).is_empty())
        .and_then(|b| b.rfind("**Assistant:**").and_then(|at| b.get(..at)))
        .map(|s| py_strip(s).to_owned());
    let header = canonical_day_header(day);
    let text = unix(text);
    let mut found = DayMatch::default();
    let mut section: Vec<&str> = Vec::new();
    let mut inside = whole;
    for line in text.split('\n') {
        if day_header_line(line) {
            found.differs |= written(&section);
            inside = header.as_deref() == Some(line.trim_end());
            section.clear();
            continue;
        }
        if !inside {
            continue;
        }
        section.push(line);
        let Some(xid) = line
            .split_once("<!-- xid:")
            .and_then(|(_, rest)| rest.split_once(" -->"))
            .map(|(xid, _)| xid)
        else {
            continue;
        };
        let start = section
            .iter()
            .rposition(|l| l.starts_with("**Me:**"))
            .unwrap_or(0);
        found.differs |= written(section.get(..start).unwrap_or_default());
        let saved = exchange_text(Some(&section.join("\n")), xid);
        if saved.is_some() && (saved == block || saved == bare) {
            found.exact.get_or_insert_with(|| xid.to_owned());
        } else {
            found.differs = true;
            found.others.push(xid.to_owned());
        }
        section.clear();
    }
    found.differs |= written(&section);
    found
}

pub fn exchange_hash(text: Option<&str>, xid: &str) -> Option<String> {
    let block = exchange_text(text, xid)?;
    Some(format!("{:x}", Sha256::digest(block.as_bytes())))
}

/// The label the answer of one exchange stands under (its lines from `**Me:**` to the marker); `Assistant` where there is
/// none yet. Python `answered_by`: an older label goes before `**Novie:**`, which an older release did not escape.
fn answered_by(lines: &[&str]) -> &'static str {
    let first = lines.first().and_then(|l| l.strip_prefix("**Me:**"));
    let first = first.map(|l| l.strip_prefix([' ', '\t']).unwrap_or(l));
    let has = |label: &str| {
        first
            .into_iter()
            .chain(lines.iter().skip(1).copied())
            .position(|l| l.starts_with(label))
    };
    match (has("**Assistant:**"), has("**Claude:**")) {
        (Some(a), Some(c)) if c < a => "Claude",
        (None, Some(_)) => "Claude",
        (Some(_), _) => "Assistant",
        (None, None) if has("**Novie:**").is_some() => "Novie",
        (None, None) => "Assistant",
    }
}

/// Rewrite exactly the first marker's bounded exchange. `None` means missing
/// or malformed. A no-op edit still follows Python's render path.
pub fn replace_exchange_text(
    text: &str,
    xid: &str,
    new_me: &str,
    new_claude: &str,
) -> Option<String> {
    let (lines, start, marker_idx) = exchange_bounds(text, xid)?;
    let me = escape_entry_text(py_strip(new_me));
    let claude = escape_entry_text(py_strip(new_claude));
    let mut result = lines.get(..start)?.join("\n");
    if start > 0 {
        result.push('\n');
    }
    result.push_str("**Me:** ");
    result.push_str(&me);
    if !claude.is_empty() {
        // Who answered stays who answered: a corrected entry keeps its label.
        result.push_str("\n\n**");
        result.push_str(answered_by(lines.get(start..marker_idx)?));
        result.push_str(":** ");
        result.push_str(&claude);
    }
    result.push_str("\n\n<!-- xid:");
    result.push_str(xid);
    result.push_str(" -->");
    for line in lines.get(marker_idx + 1..)? {
        result.push('\n');
        result.push_str(line);
    }
    Some(result)
}

fn ascii_letters(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphabetic())
}

fn decimal_digits(s: &str, min: usize, max: usize) -> bool {
    let count = s.chars().count();
    (min..=max).contains(&count) && s.chars().all(|c| unicode::decimal(c).is_some())
}

/// Syntactic `DAY_HEADER_RE` check. Python allows a malformed calendar date
/// (and Unicode decimal digits) to terminate a subsection during insertion.
fn day_header_line(line: &str) -> bool {
    let Some(mut rest) = line.strip_prefix("## ") else {
        return false;
    };
    rest = rest.trim_end_matches(py_space);
    if let Some((dow, tail)) = rest.split_once(", ") {
        if ascii_letters(dow) {
            rest = tail;
        }
    }
    let Some((month, tail)) = rest.split_once(' ') else {
        return false;
    };
    if !ascii_letters(month) {
        return false;
    }
    let Some((day, year)) = tail.split_once(", ") else {
        return false;
    };
    decimal_digits(day, 1, 2) && decimal_digits(year, 4, 4)
}

fn drop_trailing_blank_lines(lines: &mut Vec<String>) {
    while lines.last().is_some_and(|line| py_strip(line).is_empty()) {
        lines.pop();
    }
}

/// Append a subsection inside the last exact matching day, or add a new day.
/// This is only the string transform: journal and marker checks stay upstream.
pub fn append_to_month_text(
    month_text: Option<&str>,
    day: NaiveDate,
    sub_header: &str,
    body: &str,
) -> Option<String> {
    let header = canonical_day_header(day)?;
    let block = render_subsection_block(sub_header, body);
    let block_lines: Vec<&str> = block.trim_end_matches('\n').split('\n').collect();
    let Some(month_text) = month_text.filter(|s| !py_strip(s).is_empty()) else {
        return Some(format!("{header}\n\n{}\n", block_lines.join("\n")));
    };
    let mut lines: Vec<String> = month_text
        .trim_end_matches('\n')
        .split('\n')
        .map(str::to_owned)
        .collect();
    if month_text.contains(&header) {
        if let Some(start) = lines.iter().rposition(|line| py_strip(line) == header) {
            let end = lines
                .iter()
                .enumerate()
                .skip(start + 1)
                .find(|(_, line)| day_header_line(line))
                .map_or(lines.len(), |(index, _)| index);
            let mut tail = lines.split_off(end);
            drop_trailing_blank_lines(&mut lines);
            lines.push(String::new());
            lines.extend(block_lines.iter().map(|line| (*line).to_owned()));
            lines.append(&mut tail);
            return Some(format!("{}\n", lines.join("\n").trim_end_matches('\n')));
        }
    }
    drop_trailing_blank_lines(&mut lines);
    lines.extend([String::new(), header, String::new()]);
    lines.extend(block_lines.iter().map(|line| (*line).to_owned()));
    Some(format!("{}\n", lines.join("\n").trim_end_matches('\n')))
}
