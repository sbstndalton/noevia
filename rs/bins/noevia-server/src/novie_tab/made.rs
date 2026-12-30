//! Files she made and gave him (`GET /api/novie-tab/made`, section 16 of her door's format).
//!
//! Whatever is in one, it leaves here as something to save: `attachment`, `nosniff`, a policy that lets nothing run or
//! load, and a `Content-Type` from the short list in [`served_as`], told by the bytes themselves. A web page or a
//! drawing of hers is plain text in that list, never `text/html` and never `image/svg+xml`: the page draws those behind
//! its wall. Nothing of a file is written to a disk here, and no log line has a name, an id or a size.

use super::door::{self, Ask, Code, Event, Id, Pass, Picture, Refusal};
use super::{bad_request, need, place, Reply, Settings, FILE_HEADER};
use crate::reply;
use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, Response};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::time::Duration;

/// Under one message.
pub const MOST: usize = 10;
/// Her door refuses a larger one when she attaches it, so more than this is no file of hers.
pub const LARGEST: usize = 5 * 1024 * 1024;
/// The longest name, its ending included. Her door gives at most 161 bytes.
const NAME: usize = 200;
/// How much of that an ending may be, with its dot.
const ENDING: usize = 16;
/// The longest one file may take.
const WHOLE: Duration = Duration::from_secs(60);

/// What her door says is in a file. Anything that isn't on this list is just a file.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    #[serde(rename = "image/png")]
    Png,
    #[serde(rename = "image/jpeg")]
    Jpeg,
    #[serde(rename = "image/gif")]
    Gif,
    #[serde(rename = "image/webp")]
    Webp,
    #[serde(rename = "application/pdf")]
    Pdf,
    #[serde(rename = "image/svg+xml")]
    Svg,
    #[serde(rename = "text/html")]
    Html,
    #[serde(rename = "text/markdown")]
    Markdown,
    #[serde(rename = "text/plain")]
    Text,
    #[serde(rename = "application/octet-stream", other)]
    Other,
}

/// The name of a file as it may stand on the page and in a header: the rules for his own files (`Named` in
/// novie_tab.rs), but what breaks them is taken out, for the file is there and has to be called something.
#[derive(Clone, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub struct FileName(String);

impl From<String> for FileName {
    fn from(said: String) -> Self {
        let last = said.split(['/', '\\']).next_back().unwrap_or_default();
        let hidden = |c: &char| {
            c.is_control() || door::is_invisible(*c) || matches!(c, '\u{2028}' | '\u{2029}')
        };
        let mut name: String = last.chars().filter(|c| !hidden(c)).collect();
        while name.contains("..") {
            name = name.replace("..", ".");
        }
        let name = name.trim();
        if name.is_empty() || name == "." {
            return FileName("file".into());
        }
        let long = name.chars().count();
        if long <= NAME {
            return FileName(name.into());
        }
        // Cut in the middle: how it ends says what opens it.
        let ending = name
            .rfind('.')
            .and_then(|at| name.get(at..))
            .filter(|e| e.chars().count() <= ENDING)
            .unwrap_or_default();
        let room = NAME - ending.chars().count();
        let start: String = name.chars().take(room).collect();
        FileName(format!("{}{ending}", start.trim_end_matches(['.', ' '])))
    }
}

impl From<FileName> for String {
    fn from(v: FileName) -> String {
        v.0
    }
}

impl FileName {
    /// `attachment` with the name twice: in plain letters, and whole in the way every browser of today reads.
    fn to_save(&self) -> String {
        let simple = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ');
        let plain: String = self
            .0
            .chars()
            .map(|c| if simple(c) { c } else { '_' })
            .collect();
        let mut whole = String::new();
        for b in self.0.bytes() {
            if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_') {
                whole.push(char::from(b));
            } else {
                let _ = write!(whole, "%{b:02X}");
            }
        }
        format!("attachment; filename=\"{plain}\"; filename*=UTF-8''{whole}")
    }
}

/// One file under a message of hers.
#[derive(Clone, Serialize, Deserialize)]
pub struct Made {
    made: Id,
    name: FileName,
    #[serde(rename = "type")]
    kind: Kind,
    size: u64,
}

/// What stands under one message, in her order. An entry that can't be read, or that is there twice, is left out and
/// the others count.
#[derive(Clone, Serialize, Deserialize)]
#[serde(from = "Vec<Value>")]
pub struct List(Vec<Made>);

impl From<Vec<Value>> for List {
    fn from(said: Vec<Value>) -> Self {
        List(read(said, MOST))
    }
}

/// Every entry that can be read, each once, at most `most`.
pub fn read(said: Vec<Value>, most: usize) -> Vec<Made> {
    let mut list: Vec<Made> = Vec::new();
    for one in said {
        let Ok(one) = serde_json::from_value::<Made>(one) else {
            continue;
        };
        if list.len() < most && list.iter().all(|m| m.made != one.made) {
            list.push(one);
        }
    }
    list
}

/// Puts `made` into what the page is told, when there is something in it.
pub fn tell(list: Option<&List>, told: &mut Value) {
    if let (Some(list), Some(o)) = (list.filter(|l| !l.0.is_empty()), told.as_object_mut()) {
        o.insert("made".into(), json!(list));
    }
}

/// The only types a file of hers leaves with. Her words about it, its name and what the page believes don't count.
pub fn served_as(bytes: &[u8]) -> &'static str {
    if let Some(picture) = Picture::of(bytes) {
        return picture.word();
    }
    if bytes.starts_with(b"%PDF-") {
        return "application/pdf";
    }
    if !bytes.contains(&0) && std::str::from_utf8(bytes).is_ok() {
        return "text/plain; charset=utf-8";
    }
    "application/octet-stream"
}

/// The name for saving, which the page repeats in a header: her door says only the bytes, and in an address it could
/// end up in a log.
fn named(headers: &HeaderMap) -> FileName {
    let said = headers.get(FILE_HEADER).and_then(|v| v.to_str().ok());
    let name = url::form_urlencoded::parse(said.unwrap_or_default().as_bytes())
        .find(|(k, _)| k == "name")
        .map(|(_, v)| v.into_owned());
    FileName::from(name.unwrap_or_default())
}

/// The whole of one file, or why not. Counted as it comes: a door that goes on and on is hung up on.
async fn whole(settings: &Settings, ask: Ask) -> Result<Vec<u8>, Refusal> {
    let mut answer = door::open(settings, ask).await?;
    let mut bytes: Vec<u8> = Vec::new();
    loop {
        match answer.next(door::SHORT).await? {
            Event::Piece { at, data } if at == bytes.len() as u64 => {
                let piece = door::bytes_of(&data).ok_or(Refusal::Odd)?;
                if bytes.len() + piece.len() > LARGEST {
                    return Err(Refusal::code(Code::TooLarge));
                }
                bytes.extend(piece);
            }
            Event::End => return Ok(bytes),
            Event::Error {
                code,
                retry_after,
                run,
                left,
                ..
            } => {
                return Err(Refusal::Door {
                    code,
                    retry_after,
                    run,
                    left,
                })
            }
            _ => return Err(Refusal::Odd),
        }
    }
}

/// A file of hers, by the id her door gave it and by nothing else.
pub async fn get(
    settings: &Settings,
    pass: Option<Pass>,
    query: &str,
    headers: &HeaderMap,
) -> Reply {
    let pass = need(pass)?;
    let mut asked = url::form_urlencoded::parse(query.as_bytes());
    let id = match (asked.next(), asked.next()) {
        (Some((name, id)), None) if name == "made" => {
            Id::try_from(id.into_owned()).map_err(|_| bad_request())?
        }
        _ => return Err(bad_request()),
    };
    let _place = place(&settings.made).await?;
    let ask = Ask::new("made", json!({"pass": pass.secret(), "made": id}));
    let bytes = tokio::time::timeout(WHOLE, whole(settings, ask))
        .await
        .unwrap_or(Err(Refusal::Lost))?;
    let kind = served_as(&bytes);
    let to_save = HeaderValue::from_str(&named(headers).to_save()).map_err(|_| Refusal::Odd)?;
    let mut res = Response::new(Body::from(bytes));
    let h = res.headers_mut();
    reply::security_headers(h, true);
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    h.insert(header::CONTENT_DISPOSITION, to_save);
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    Ok(res)
}
