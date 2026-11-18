//! The engine's raw results, for the worker that keeps only the engine in Python (noevia-services
//! docling/engine.py). The worker only measures and slices; this crate decides. Protocol v2, so that no
//! reply is larger than one page cap (or one picture), whatever the document:
//!
//! 1. `raw(path, name, figures, pages)` answers one [`RawConversion`] (every key as written by
//!    `json.dumps`): sizes, never text.
//!
//! ```text
//! {"page_count": int | null,            # the input's own page count (None when it reports none)
//!  "converted_pages": [int],            # document.pages
//!  "grouped_last": int | null,          # the highest page pages_from gave (any range), null = none
//!  "pages": {"<n>": {"length": int,     # the range's pages: characters of the joined text ...
//!                    "visible": int}},  # ... and how many of them are not whitespace
//!  "native": {"<n>": {"length": int,    # PDFs: the text layer's characters ...
//!                      "visible": int}} | null,   # ... and visible characters; null = failed
//!  "pictures": int | null}              # how many pictures (figures asked, not an image input)
//! ```
//!
//! 2. [`Plan`] then says which follow-up to send, one at a time ([`Ask`]); the worker keeps the texts, the
//!    text layers and the pictures of that conversion until `{"release": true}`:
//!
//! ```text
//! {"text": n, "chars": k}     -> {"text": the first k characters of page n's joined text}
//! {"native": n, "from": o, "chars": c}
//!                             -> {"text": page n's raw text layer [o:o+c], "whole": the slice reaches its end}
//! {"picture": i}              -> {"page": int, "image": bool, "caption": str, "text": str}
//!                                (caption and text already stripped and cut to CAPTION_CAP / FIGURE_TEXT_CAP)
//! {"png": i}                  -> {"png": base64 | null}      (null: too small or the encoding failed)
//! {"release": true}           -> null
//! ```
//!
//! The plan reproduces extract.py's `extract()` and `_figures()` decisions from the sizes (the extraction
//! policy stays here, in Rust) and asks for no more than the caps allow: at most one page cap of text per
//! page, [`TOTAL_TEXT_CAP`] in all (plus one character per page), and pictures only until the figure caps
//! are reached. The answer is the one `extract()` gives for the same engine. Conversion failures never
//! reach this type: the worker answers `{"error": true}` for them.

use crate::{
    page_numbers, pystr, NativeCleaner, suffix_of, ExtractError, Extracted, FigureSelector, Method,
    Page, Settings, Status, CAPTION_CAP, FIGURE_TEXT_CAP, IMAGE_SUFFIXES, NATIVE_FALLBACK_RATIO,
    OCR_TEXT_LAYER_MIN, PAGE_CAP, PAGE_TEXT_CAP, SUPPORTED, TOTAL_TEXT_CAP,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Characters of a page's raw text layer asked for at a time. A reply is at most this long, whatever the
/// layer: the plan reads the layer chunk by chunk until its cleaned text passes the page budget.
pub const NATIVE_CHUNK: usize = 262_144;

/// The reply of `raw(...)`: what the engine produced, as sizes.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RawConversion {
    pub page_count: Option<i64>,
    #[serde(default)]
    pub converted_pages: Vec<i64>,
    #[serde(default)]
    pub grouped_last: Option<i64>,
    /// `pages_from(document)` joined per page, only the pages of the range.
    pub pages: BTreeMap<i64, PageSize>,
    /// PDFs: the text layer of the range; `None` = the text layer could not be read.
    #[serde(default)]
    pub native: Option<BTreeMap<i64, NativeSize>>,
    /// The number of pictures the engine found; `None` = not asked for, an image input, or it failed.
    #[serde(default)]
    pub pictures: Option<usize>,
}

/// One page's joined engine text: `len(text)` and its non-whitespace characters (`_visible`).
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PageSize {
    pub length: usize,
    pub visible: usize,
}

/// One page's raw text layer: its characters and its non-whitespace characters.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct NativeSize {
    /// `len(text)` of the raw text layer.
    pub length: usize,
    pub visible: usize,
}

/// A raw part the worker marked as failed, or a reply that is not the shape asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Missing;

/// What the worker is asked next; [`Ask::request`] is the request line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// The first `chars` characters of page `page`'s joined engine text.
    Text { page: i64, chars: usize },
    /// Characters `from..from + chars` of page `page`'s raw text layer.
    Native {
        page: i64,
        from: usize,
        chars: usize,
    },
    /// Page, image flag, caption and text of picture `index`.
    Picture { index: usize },
    /// The PNG of picture `index`.
    Png { index: usize },
    /// Drop the conversion's cache.
    Release,
}

impl Ask {
    /// The request line's JSON object (a few dozen bytes).
    pub fn request(&self) -> Value {
        match self {
            Self::Text { page, chars } => json!({"text": page, "chars": chars}),
            Self::Native { page, from, chars } => {
                json!({"native": page, "from": from, "chars": chars})
            }
            Self::Picture { index } => json!({"picture": index}),
            Self::Png { index } => json!({"png": index}),
            Self::Release => json!({"release": true}),
        }
    }
}

/// What a [`Plan`] wants next.
#[derive(Debug)]
pub enum Step {
    /// Send this and give the worker's reply to [`Plan::answer`] (or [`Plan::fail`]).
    Need(Ask),
    /// The extraction, the same as `extract()` gives.
    Done(Extracted),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Pages,
    Pictures,
    Release,
    Done,
}

/// A picture's reply of `{"picture": i}`: caption and text already stripped and cut.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PictureMeta {
    page: i64,
    image: bool,
    caption: String,
    text: String,
}

/// The policy over a raw reply as a state machine: `next()` names the follow-up, `answer()` takes its
/// reply, until `next()` gives [`Step::Done`]. No I/O: the caller (the async service, or the sync
/// [`extract_raw`]) does the exchange.
#[derive(Debug)]
pub struct Plan {
    figures: bool,
    suffix: String,
    total: i64,
    last: i64,
    /// `first..=min(total, last)`, ascending.
    numbers: Vec<i64>,
    /// Characters of each page's joined engine text (absent = no text).
    lengths: BTreeMap<i64, usize>,
    /// Visible characters of each page's joined engine text.
    docling_visible: BTreeMap<i64, usize>,
    /// Visible characters of each text-layer page (empty when the layer is absent or failed).
    native_visible: BTreeMap<i64, usize>,
    /// Characters of each text-layer page.
    native_length: BTreeMap<i64, usize>,
    /// The cleaned text layer of the page being read, so far (see `answer`).
    native_acc: Option<NativeCleaner>,
    /// Pages whose text comes from the text layer (#700).
    fallback: BTreeSet<i64>,
    picture_count: usize,
    phase: Phase,
    pending: Option<Ask>,
    pages_out: Vec<Page>,
    remaining: usize,
    cursor: usize,
    scanned: BTreeSet<i64>,
    next_picture: usize,
    current: Option<PictureMeta>,
    selector: FigureSelector,
    out: Option<Extracted>,
}

impl Plan {
    /// The decisions extract.py's `extract()` takes before it reads any text: refusals, the total, the
    /// page numbers and which pages fall back to the text layer. A reply whose sizes contradict
    /// themselves (more visible characters than characters) is [`ExtractError::Engine`].
    pub fn new(
        raw: RawConversion,
        settings: &Settings,
        name: &str,
        figures: bool,
        pages: Option<(i64, i64)>,
    ) -> Result<Self, ExtractError<Missing>> {
        let suffix = suffix_of(name);
        if !SUPPORTED.contains(&suffix.as_str()) {
            return Err(ExtractError::Unsupported);
        }
        if pages.is_some() && suffix != ".pdf" {
            return Err(ExtractError::RangeNotPdf);
        }
        let native_inconsistent = raw
            .native
            .iter()
            .flat_map(BTreeMap::values)
            .any(|size| size.visible > size.length);
        if native_inconsistent || raw.pages.values().any(|size| size.visible > size.length) {
            return Err(ExtractError::Engine(Missing));
        }

        // The input's own page count first: the converted pages stop at the range (PAGE_CAP by default).
        let declared = match raw.page_count {
            Some(count) if count > 0 => count,
            _ if pages.is_some() => {
                // A range's converted pages are numbered absolutely (#1864): the highest is the most known.
                raw.converted_pages.iter().copied().max().unwrap_or(0)
            }
            _ => {
                let distinct: BTreeSet<i64> = raw.converted_pages.iter().copied().collect();
                i64::try_from(distinct.len()).unwrap_or(i64::MAX)
            }
        };
        // Python's `declared or (max(grouped) if grouped else 1)`: zero is the only falsy count.
        // `grouped_last` is the highest page of the unfiltered grouping; the range's pages are a subset.
        let total = if declared != 0 {
            declared
        } else {
            raw.grouped_last
                .into_iter()
                .chain(raw.pages.keys().next_back().copied())
                .max()
                .unwrap_or(1)
        };
        let (first, last) = pages.unwrap_or((1, PAGE_CAP));
        let numbers = page_numbers(first, total.min(last));

        let lengths: BTreeMap<i64, usize> = raw.pages.iter().map(|(n, s)| (*n, s.length)).collect();
        let docling_visible: BTreeMap<i64, usize> =
            raw.pages.iter().map(|(n, s)| (*n, s.visible)).collect();
        let native_visible: BTreeMap<i64, usize> =
            raw.native.as_ref().map_or_else(BTreeMap::new, |native| {
                native.iter().map(|(n, s)| (*n, s.visible)).collect()
            });

        let native_length: BTreeMap<i64, usize> =
            raw.native.as_ref().map_or_else(BTreeMap::new, |native| {
                native.iter().map(|(n, s)| (*n, s.length)).collect()
            });

        // Native-text fallback (#700), PDFs only: a page the engine left (near-)empty whose text layer has
        // real text gets that text instead, marked degraded. `visible(clean_native(text))` is
        // `visible(text)`: cleaning only removes or rewrites whitespace.
        let mut fallback = BTreeSet::new();
        if suffix == ".pdf" {
            let min = settings.native_fallback_min_chars;
            let below_min = |count: usize| i64::try_from(count).is_ok_and(|count| count < min);
            for &n in &numbers {
                let engine = docling_visible.get(&n).copied().unwrap_or(0);
                if !below_min(engine) {
                    continue;
                }
                let Some(&seen) = native_visible.get(&n) else {
                    continue;
                };
                if !below_min(seen) && (engine as f64) < (seen as f64) * NATIVE_FALLBACK_RATIO {
                    fallback.insert(n);
                }
            }
        }
        Ok(Self {
            figures,
            suffix,
            total,
            last,
            numbers,
            lengths,
            docling_visible,
            native_visible,
            native_length,
            native_acc: None,
            fallback,
            picture_count: raw.pictures.unwrap_or(0),
            phase: Phase::Pages,
            pending: None,
            pages_out: Vec::new(),
            remaining: TOTAL_TEXT_CAP,
            cursor: 0,
            scanned: BTreeSet::new(),
            next_picture: 0,
            current: None,
            selector: FigureSelector::default(),
            out: None,
        })
    }

    /// The characters the next page may still keep.
    fn budget(&self) -> usize {
        PAGE_TEXT_CAP.min(self.remaining)
    }

    fn ask(&mut self, ask: Ask) -> Step {
        self.pending = Some(ask.clone());
        Step::Need(ask)
    }

    /// The next follow-up. Until it is answered, the same one again. After [`Step::Done`] there is
    /// nothing more to ask.
    pub fn step(&mut self) -> Step {
        if let Some(ask) = &self.pending {
            return Step::Need(ask.clone());
        }
        loop {
            match self.phase {
                Phase::Pages => {
                    let Some(&number) = self.numbers.get(self.cursor) else {
                        self.end_pages();
                        continue;
                    };
                    let budget = self.budget();
                    if self.fallback.contains(&number) {
                        // The layer is read chunk by chunk, until its cleaned text passes the budget.
                        return self.ask(Ask::Native {
                            page: number,
                            from: 0,
                            chars: NATIVE_CHUNK,
                        });
                    }
                    let length = self.lengths.get(&number).copied().unwrap_or(0);
                    if length > 0 {
                        return self.ask(Ask::Text {
                            page: number,
                            chars: length.min(budget.saturating_add(1)),
                        });
                    }
                    // No engine text: an empty page, nothing to fetch.
                    self.push_page(number, String::new(), false, false);
                    self.cursor += 1;
                }
                Phase::Pictures => {
                    if self.selector.is_full() || self.next_picture >= self.picture_count {
                        self.phase = Phase::Release;
                        continue;
                    }
                    return self.ask(Ask::Picture {
                        index: self.next_picture,
                    });
                }
                Phase::Release => return self.ask(Ask::Release),
                Phase::Done => {
                    return Step::Done(self.out.take().unwrap_or_else(|| Extracted {
                        pages: Vec::new(),
                        total: self.total,
                        truncated_pages: self.total > self.last,
                        figures: None,
                    }))
                }
            }
        }
    }

    /// One page of the result; the budget is spent by what is kept.
    fn push_page(&mut self, number: i64, text: String, truncated: bool, degraded: bool) {
        let status = if degraded {
            // The words are right, but their order is the text layer's, not the engine's layout.
            Status::Degraded
        } else if truncated {
            Status::Truncated
        } else if !pystr::strip(&text).is_empty() {
            Status::Native
        } else {
            // "No text recovered", not "no content present": a handwritten scan arrives the same way.
            Status::Blank
        };
        self.remaining = self.remaining.saturating_sub(pystr::len(&text));
        self.pages_out.push(Page {
            number,
            text,
            status,
            method: if degraded {
                Method::Pdfium
            } else {
                Method::Docling
            },
            truncated,
            reason: degraded.then_some("native-fallback"),
            ocr: None,
        });
    }

    /// All pages are in: the OCR marks (`_figures`, when figures were asked for) and what comes next.
    fn end_pages(&mut self) {
        if !self.figures {
            self.phase = Phase::Release;
            return;
        }
        let image_input = IMAGE_SUFFIXES.contains(&self.suffix.as_str());
        let mut scanned: BTreeSet<i64> = BTreeSet::new();
        if image_input {
            scanned.extend(
                self.pages_out
                    .iter()
                    .filter(|p| !pystr::strip(&p.text).is_empty())
                    .map(|p| p.number),
            );
        } else if self.suffix == ".pdf" {
            for p in &self.pages_out {
                let n = p.number;
                let engine_text = self.docling_visible.get(&n).copied().unwrap_or(0);
                let layer_text = self.native_visible.get(&n).copied().unwrap_or(0);
                if !self.fallback.contains(&n) && engine_text > 0 && layer_text < OCR_TEXT_LAYER_MIN
                {
                    scanned.insert(n);
                }
            }
        }
        for p in &mut self.pages_out {
            p.ocr = Some(scanned.contains(&p.number));
        }
        self.scanned = scanned;
        if image_input {
            // An image input is itself the image: it has no figures.
            self.picture_count = 0;
        }
        self.phase = if self.picture_count > 0 {
            Phase::Pictures
        } else {
            Phase::Release
        };
    }

    /// The worker's reply (the `ok` value) to the ask [`Plan::step`] last gave. A reply that is not the
    /// shape asked for is [`Missing`], and the plan is finished.
    pub fn answer(&mut self, reply: Value) -> Result<(), Missing> {
        let ask = self.pending.take().ok_or(Missing)?;
        match ask {
            Ask::Text { page, chars } => {
                let text = only_string(reply, "text")?;
                if pystr::len(&text) != chars {
                    return Err(Missing);
                }
                let length = self.lengths.get(&page).copied().unwrap_or(0);
                let budget = self.budget();
                // `chars` was min(length, budget + 1): the slice is the whole text, or one more than kept.
                let truncated = length > budget;
                let kept = pystr::head(&text, budget).to_owned();
                self.push_page(page, kept, truncated, false);
                self.cursor += 1;
            }
            Ask::Native { page, from, chars } => {
                let Value::Object(mut object) = reply else {
                    return Err(Missing);
                };
                if object.len() != 2 {
                    return Err(Missing);
                }
                let (Some(Value::String(text)), Some(Value::Bool(whole))) =
                    (object.remove("text"), object.remove("whole"))
                else {
                    return Err(Missing);
                };
                // The slice has exactly the characters asked for, or it reaches the end of the layer
                // (whose length the raw reply gave).
                let total = self.native_length.get(&page).copied().ok_or(Missing)?;
                let got = pystr::len(&text);
                let end = from.checked_add(got).ok_or(Missing)?;
                if whole {
                    if end != total {
                        return Err(Missing);
                    }
                } else if got != chars || end >= total {
                    return Err(Missing);
                }
                // The layer is cleaned as it streams in, keeping one character more than the budget
                // (so a cut is seen): one pass, and nothing held beyond that, however much whitespace
                // the layer has. clean_native(prefix) is a prefix of clean_native(whole) for any cut
                // (see NativeCleaner), so once the cleaned prefix is longer than the budget the whole
                // layer's is too, and head() of either is the same.
                let budget = self.budget();
                let cleaner = self
                    .native_acc
                    .get_or_insert_with(|| NativeCleaner::new(budget.saturating_add(1)));
                cleaner.push(&text);
                let truncated = cleaner.full();
                if !whole && !truncated {
                    self.pending = Some(Ask::Native {
                        page,
                        from: end,
                        chars: NATIVE_CHUNK,
                    });
                    return Ok(());
                }
                let cleaner = self.native_acc.take().ok_or(Missing)?;
                if whole && self.native_visible.get(&page).copied() != Some(cleaner.visible()) {
                    return Err(Missing);
                }
                let kept = pystr::head(&cleaner.finish(), budget).to_owned();
                self.push_page(page, kept, truncated, true);
                self.cursor += 1;
            }
            Ask::Picture { index } => {
                let meta: PictureMeta = serde_json::from_value(reply).map_err(|_| Missing)?;
                // Already in the returned form, and cut: an uncut one is not what the worker sends.
                if pystr::len(&meta.caption) > CAPTION_CAP
                    || pystr::len(&meta.text) > FIGURE_TEXT_CAP
                {
                    return Err(Missing);
                }
                // `_figures` skips pictures without an image, off the converted range or on a page read
                // by OCR.
                if !meta.image
                    || self.numbers.binary_search(&meta.page).is_err()
                    || self.scanned.contains(&meta.page)
                {
                    self.next_picture += 1;
                } else {
                    self.current = Some(meta);
                    self.pending = Some(Ask::Png { index });
                }
            }
            Ask::Png { index } => {
                use base64::Engine as _;
                let Value::Object(mut object) = reply else {
                    return Err(Missing);
                };
                if object.len() != 1 {
                    return Err(Missing);
                }
                let png = match object.remove("png") {
                    Some(Value::Null) => None,
                    Some(Value::String(data)) => Some(
                        base64::engine::general_purpose::STANDARD
                            .decode(data)
                            .map_err(|_| Missing)?,
                    ),
                    _ => return Err(Missing),
                };
                let meta = self.current.take().ok_or(Missing)?;
                if let Some(png) = png {
                    self.selector
                        .offer_prepared(index, meta.page, &meta.caption, &meta.text, &png);
                }
                self.next_picture += 1;
            }
            Ask::Release => {
                if reply != Value::Null {
                    return Err(Missing);
                }
                let figures = if self.figures {
                    Some(std::mem::take(&mut self.selector).finish())
                } else {
                    None
                };
                self.out = Some(Extracted {
                    pages: std::mem::take(&mut self.pages_out),
                    total: self.total,
                    truncated_pages: self.total > self.last,
                    figures,
                });
                self.phase = Phase::Done;
            }
        }
        Ok(())
    }

    /// The worker answered `{"error": true}` to the pending ask. A PNG that could not be made is skipped
    /// (extract.py's `continue`); anything else is a failure ([`Missing`]).
    pub fn fail(&mut self) -> Result<(), Missing> {
        match self.pending.take() {
            Some(Ask::Png { .. }) => {
                self.current = None;
                self.next_picture += 1;
                Ok(())
            }
            _ => Err(Missing),
        }
    }
}

/// `{key: string}` and nothing else.
fn only_string(reply: Value, key: &str) -> Result<String, Missing> {
    let Value::Object(mut object) = reply else {
        return Err(Missing);
    };
    if object.len() != 1 {
        return Err(Missing);
    }
    match object.remove(key) {
        Some(Value::String(text)) => Ok(text),
        _ => Err(Missing),
    }
}

/// [`Plan`] driven synchronously: `exchange` answers each [`Ask`] with the worker's `ok` value, `None`
/// for `{"error": true}`. The answer `extract.py`'s `extract()` gives for the same engine.
pub fn extract_raw(
    raw: RawConversion,
    settings: &Settings,
    name: &str,
    figures: bool,
    pages: Option<(i64, i64)>,
    mut exchange: impl FnMut(&Ask) -> Option<Value>,
) -> Result<Extracted, ExtractError<Missing>> {
    let mut plan = Plan::new(raw, settings, name, figures, pages)?;
    loop {
        match plan.step() {
            Step::Done(out) => return Ok(out),
            Step::Need(ask) => match exchange(&ask) {
                Some(reply) => plan.answer(reply),
                None => plan.fail(),
            }
            .map_err(ExtractError::Engine)?,
        }
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod tests {
    use super::*;
    use crate::{clean_native, FIGURE_CAP};

    /// An in-memory worker: answers each [`Ask`] from its texts, text layers and pictures, the way
    /// engine.py's `follow` does, and logs every ask.
    #[derive(Default)]
    struct Worker {
        texts: BTreeMap<i64, String>,
        native: BTreeMap<i64, String>,
        pictures: Vec<Pic>,
        asked: Vec<Ask>,
    }

    /// A picture of the fake document: its page, whether an image was kept, and what the encoder gives.
    #[derive(Clone)]
    struct Pic {
        page: i64,
        image: bool,
        png: Option<Vec<u8>>,
    }

    impl Worker {
        fn raw(&self, page_count: Option<i64>, pdf: bool, figures: bool) -> RawConversion {
            RawConversion {
                page_count,
                grouped_last: self.texts.keys().next_back().copied(),
                pages: self
                    .texts
                    .iter()
                    .map(|(n, text)| {
                        (
                            *n,
                            PageSize {
                                length: pystr::len(text),
                                visible: pystr::visible(text),
                            },
                        )
                    })
                    .collect(),
                native: pdf.then(|| {
                    self.native
                        .iter()
                        .map(|(n, text)| {
                            (
                                *n,
                                NativeSize {
                                    length: pystr::len(text),
                                    visible: pystr::visible(text),
                                },
                            )
                        })
                        .collect()
                }),
                pictures: figures.then_some(self.pictures.len()),
                ..RawConversion::default()
            }
        }

        fn answer(&mut self, ask: &Ask) -> Option<Value> {
            self.asked.push(ask.clone());
            match ask {
                Ask::Text { page, chars } => {
                    let text: String = self.texts[page].chars().take(*chars).collect();
                    Some(json!({ "text": text }))
                }
                Ask::Native { page, from, chars } => {
                    let text = &self.native[page];
                    let slice: String = text.chars().skip(*from).take(*chars).collect();
                    let whole = from + chars >= pystr::len(text);
                    Some(json!({"text": slice, "whole": whole}))
                }
                Ask::Picture { index } => {
                    let Pic { page, image, .. } = &self.pictures[*index];
                    Some(json!({"page": page, "image": image, "caption": "", "text": ""}))
                }
                Ask::Png { index } => {
                    use base64::Engine as _;
                    let png = self.pictures[*index]
                        .png
                        .as_ref()
                        .map(|png| base64::engine::general_purpose::STANDARD.encode(png));
                    Some(json!({ "png": png }))
                }
                Ask::Release => Some(Value::Null),
            }
        }

        fn run(
            &mut self,
            raw: RawConversion,
            settings: &Settings,
            name: &str,
            figures: bool,
            pages: Option<(i64, i64)>,
        ) -> Extracted {
            let mut plan = Plan::new(raw, settings, name, figures, pages).ok().unwrap();
            loop {
                match plan.step() {
                    Step::Done(out) => return out,
                    Step::Need(ask) => {
                        let reply = self.answer(&ask).unwrap();
                        plan.answer(reply).unwrap();
                    }
                }
            }
        }

        fn chars_asked(&self) -> usize {
            self.asked
                .iter()
                .map(|ask| match ask {
                    Ask::Text { chars, .. } => *chars,
                    Ask::Native { chars, .. } => *chars,
                    _ => 0,
                })
                .sum()
        }

        fn count(&self, wanted: fn(&Ask) -> bool) -> usize {
            self.asked.iter().filter(|ask| wanted(ask)).count()
        }
    }

    fn picture(page: i64, image: bool) -> Pic {
        Pic {
            page,
            image,
            png: Some(vec![7]),
        }
    }

    #[test]
    fn reads_the_worker_shape() {
        let raw: RawConversion = serde_json::from_str(
            r#"{"page_count": null, "converted_pages": [1, 2],
                "pages": {"1": {"length": 3, "visible": 2}, "2": {"length": 1, "visible": 1}},
                "grouped_last": 2, "native": {"1": {"length": 40, "visible": 30}}, "pictures": 4}"#,
        )
        .unwrap_or_default();
        assert_eq!(raw.converted_pages, [1, 2]);
        assert_eq!(
            raw.pages.get(&1).map(|p| (p.length, p.visible)),
            Some((3, 2))
        );
        assert_eq!(raw.native.as_ref().map(BTreeMap::len), Some(1));
        assert_eq!(raw.pictures, Some(4));
        let null_native: RawConversion =
            serde_json::from_str(r#"{"page_count": 1, "pages": {}, "native": null}"#)
                .unwrap_or_default();
        assert_eq!(null_native.page_count, Some(1));
        assert!(serde_json::from_str::<RawConversion>(r#"{"pages": {}, "extra": 1}"#).is_err());
        assert!(serde_json::from_str::<RawConversion>(r#"{"page_count": 1}"#).is_err());
        assert!(
            serde_json::from_str::<RawConversion>(r#"{"pages": {"1": {"length": 1}}}"#).is_err()
        );
        assert!(serde_json::from_str::<RawConversion>(
            r#"{"pages": {"1": {"length": 1, "visible": 1, "x": 1}}}"#
        )
        .is_err());
        assert!(serde_json::from_str::<RawConversion>(r#"{"pages": {}, "grouped": {}}"#).is_err());
        assert!(
            serde_json::from_str::<RawConversion>(r#"{"pages": {}, "pictures": [1]}"#).is_err()
        );
    }

    #[test]
    fn requests_are_small_and_named_as_documented() {
        assert_eq!(
            Ask::Text { page: 3, chars: 9 }.request(),
            json!({"text": 3, "chars": 9})
        );
        assert_eq!(
            Ask::Native {
                page: 3,
                from: 4,
                chars: 9
            }
            .request(),
            json!({"native": 3, "from": 4, "chars": 9})
        );
        assert_eq!(Ask::Picture { index: 2 }.request(), json!({"picture": 2}));
        assert_eq!(Ask::Png { index: 2 }.request(), json!({"png": 2}));
        assert_eq!(Ask::Release.request(), json!({"release": true}));
    }

    #[test]
    fn a_whole_conversion_is_the_exact_sequence_of_asks() {
        let mut worker = Worker {
            texts: BTreeMap::from([(1, "Title\n\nBody".to_owned()), (2, " ".to_owned())]),
            native: BTreeMap::from([(2, "word ".repeat(60))]),
            pictures: vec![picture(1, true), picture(2, true)],
            ..Worker::default()
        };
        let raw = worker.raw(Some(2), true, true);
        let out = worker.run(raw, &Settings::default(), "a.pdf", true, None);
        // Page 1 has engine text and no text layer (read by OCR): its picture is looked at, not encoded.
        // Page 2's text came from the text layer: not scanned, so its picture is encoded.
        assert_eq!(
            worker.asked,
            [
                Ask::Text { page: 1, chars: 11 },
                Ask::Native {
                    page: 2,
                    from: 0,
                    chars: NATIVE_CHUNK
                },
                Ask::Picture { index: 0 },
                Ask::Picture { index: 1 },
                Ask::Png { index: 1 },
                Ask::Release,
            ]
        );
        assert_eq!(out.pages.len(), 2);
        assert_eq!(out.pages.first().and_then(|p| p.ocr), Some(true));
        assert_eq!(out.pages.get(1).map(|p| p.status), Some(Status::Degraded));
        assert_eq!(out.figures.map(|f| f.len()), Some(1));
    }

    #[test]
    fn native_fallback_text_is_the_cleaned_layer() {
        let mut worker = Worker {
            texts: BTreeMap::from([(1, "x".to_owned())]),
            native: BTreeMap::from([(1, "a b c d e f g h  \r\n\r\n\r\n i j k \r\n".to_owned())]),
            ..Worker::default()
        };
        let settings = Settings {
            native_fallback_min_chars: 5,
            ..Settings::default()
        };
        let raw = worker.raw(Some(1), true, false);
        let out = worker.run(raw, &settings, "a.pdf", false, None);
        let page = out.pages.first().unwrap();
        assert_eq!(page.text, "a b c d e f g h\n\n i j k");
        assert_eq!(
            (page.status, page.method, page.truncated),
            (Status::Degraded, Method::Pdfium, false)
        );
        assert_eq!(page.reason, Some("native-fallback"));
        assert!(out.figures.is_none() && page.ocr.is_none());
    }

    #[test]
    fn a_cut_text_layer_gives_the_head_of_the_whole_cleaned_layer() {
        // 200,005 visible characters, each on its own CRLF line with trailing blanks and blank runs.
        let layer = "a  \r\n\r\n\r\n".repeat(PAGE_TEXT_CAP + 5);
        let mut worker = Worker {
            texts: BTreeMap::from([(1, "x".to_owned())]),
            native: BTreeMap::from([(1, layer.clone())]),
            ..Worker::default()
        };
        let raw = worker.raw(Some(1), true, false);
        let out = worker.run(raw, &Settings::default(), "a.pdf", false, None);
        let page = out.pages.first().unwrap();
        assert_eq!(page.text, pystr::head(&clean_native(&layer), PAGE_TEXT_CAP));
        assert!(page.truncated);
        assert_eq!(page.status, Status::Degraded);
        assert_eq!(pystr::len(&page.text), PAGE_TEXT_CAP);
    }

    #[test]
    fn grouped_last_keeps_the_total_of_a_filtered_reply() {
        // No count, no converted pages: the total is the highest page the engine gave, even when the
        // worker sent only the range's pages.
        let mut worker = Worker {
            texts: BTreeMap::from([(1, "a".to_owned())]),
            ..Worker::default()
        };
        let mut raw = worker.raw(None, false, false);
        raw.grouped_last = Some(400);
        let out = worker.run(raw, &Settings::default(), "x.docx", false, None);
        assert_eq!(out.total, 400);
        assert_eq!(out.pages.len(), 300);
        assert!(out.truncated_pages);
        assert_eq!(worker.count(|a| matches!(a, Ask::Text { .. })), 1);
    }

    #[test]
    fn only_readable_pages_with_images_are_encoded_and_the_cap_stops_asking() {
        let many: Vec<_> = (0..200).map(|i| picture(1 + i % 3, i % 5 != 0)).collect();
        let base = Worker {
            texts: BTreeMap::from([(1, "x".to_owned()), (2, "y".to_owned())]),
            native: BTreeMap::new(),
            pictures: many,
            ..Worker::default()
        };
        // Both pages have engine text and no text layer: read by OCR, no PNG is asked for (but each
        // picture's page is looked at).
        let mut worker = Worker {
            texts: base.texts.clone(),
            pictures: base.pictures.clone(),
            ..Worker::default()
        };
        let raw = worker.raw(Some(2), true, true);
        let out = worker.run(raw, &Settings::default(), "a.pdf", true, None);
        assert_eq!(worker.count(|a| matches!(a, Ask::Png { .. })), 0);
        assert_eq!(worker.count(|a| matches!(a, Ask::Picture { .. })), 200);
        assert_eq!(out.figures.map(|f| f.len()), Some(0));
        // A docx has no text layer test: every picture with an image on pages 1-2 is a candidate, and the
        // selector stops asking at the figure cap.
        let mut worker = Worker {
            texts: base.texts,
            pictures: base.pictures,
            ..Worker::default()
        };
        let raw = worker.raw(Some(2), false, true);
        let out = worker.run(raw, &Settings::default(), "a.docx", true, None);
        let figures = out.figures.unwrap_or_default();
        assert_eq!(figures.len(), FIGURE_CAP);
        assert_eq!(worker.count(|a| matches!(a, Ask::Png { .. })), FIGURE_CAP);
        assert!(figures.iter().all(|f| f.page != 3 && f.index % 5 != 0));
    }

    #[test]
    fn an_image_input_has_no_figures_and_asks_for_no_pictures() {
        let mut worker = Worker {
            texts: BTreeMap::from([(1, " read ".to_owned())]),
            pictures: vec![picture(1, true)],
            ..Worker::default()
        };
        let raw = worker.raw(None, false, true);
        let out = worker.run(raw, &Settings::default(), "scan.png", true, None);
        assert_eq!(out.figures.as_ref().map(Vec::len), Some(0));
        assert_eq!(out.pages.first().and_then(|p| p.ocr), Some(true));
        assert_eq!(
            worker.count(|a| matches!(a, Ask::Picture { .. } | Ask::Png { .. })),
            0
        );
    }

    #[test]
    fn a_page_of_a_million_characters_asks_at_most_the_page_cap_plus_one() {
        let mut worker = Worker {
            texts: BTreeMap::from([(1, "x".repeat(1_000_000))]),
            ..Worker::default()
        };
        let raw = worker.raw(Some(1), false, false);
        let out = worker.run(raw, &Settings::default(), "big.docx", false, None);
        assert_eq!(
            worker.asked[0],
            Ask::Text {
                page: 1,
                chars: PAGE_TEXT_CAP + 1
            }
        );
        assert_eq!(worker.chars_asked(), PAGE_TEXT_CAP + 1);
        let page = out.pages.first().unwrap();
        assert!(page.truncated && page.status == Status::Truncated);
        assert_eq!(pystr::len(&page.text), PAGE_TEXT_CAP);
    }

    #[test]
    fn three_hundred_pages_ask_at_most_the_total_cap_plus_one_per_page() {
        let texts: BTreeMap<i64, String> = (1..=300).map(|n| (n, "y".repeat(10_000))).collect();
        let mut worker = Worker {
            texts,
            ..Worker::default()
        };
        let raw = worker.raw(Some(300), false, false);
        let out = worker.run(raw, &Settings::default(), "book.docx", false, None);
        assert!(
            worker.chars_asked() <= TOTAL_TEXT_CAP + 300,
            "{}",
            worker.chars_asked()
        );
        let kept: usize = out.pages.iter().map(|p| pystr::len(&p.text)).sum();
        assert_eq!(kept, TOTAL_TEXT_CAP);
        // The 201st page finds the budget spent: empty and truncated.
        let spent = out.pages.get(200).unwrap();
        assert!(spent.text.is_empty() && spent.truncated && spent.status == Status::Truncated);
        assert_eq!(out.pages.get(199).map(|p| p.truncated), Some(false));
    }

    #[test]
    fn ten_thousand_pictures_stop_being_asked_for_at_the_figure_cap() {
        let mut worker = Worker {
            texts: BTreeMap::from([(1, "x".to_owned())]),
            pictures: (0..10_000).map(|_| picture(1, true)).collect(),
            ..Worker::default()
        };
        let raw = worker.raw(Some(1), false, true);
        let out = worker.run(raw, &Settings::default(), "deck.pptx", true, None);
        assert_eq!(out.figures.map(|f| f.len()), Some(FIGURE_CAP));
        assert_eq!(worker.count(|a| matches!(a, Ask::Png { .. })), FIGURE_CAP);
        assert_eq!(
            worker.count(|a| matches!(a, Ask::Picture { .. })),
            FIGURE_CAP
        );
    }

    #[test]
    fn a_png_that_could_not_be_made_is_skipped_and_other_failures_fail() {
        let raw = RawConversion {
            page_count: Some(1),
            pages: BTreeMap::from([(
                1,
                PageSize {
                    length: 1,
                    visible: 1,
                },
            )]),
            pictures: Some(2),
            ..RawConversion::default()
        };
        let mut asked = Vec::new();
        let out = extract_raw(
            raw.clone(),
            &Settings::default(),
            "a.docx",
            true,
            None,
            |ask| {
                asked.push(ask.clone());
                match ask {
                    Ask::Text { .. } => Some(json!({"text": "x"})),
                    Ask::Picture { .. } => {
                        Some(json!({"page": 1, "image": true, "caption": "", "text": ""}))
                    }
                    Ask::Png { index: 0 } => None,
                    Ask::Png { .. } => Some(json!({"png": "AQID"})),
                    _ => Some(Value::Null),
                }
            },
        )
        .ok()
        .and_then(|o| o.figures)
        .unwrap_or_default();
        assert_eq!(out.len(), 1);
        assert_eq!(
            out.first().map(|f| (f.index, f.data.as_str())),
            Some((1, "AQID"))
        );
        assert_eq!(asked.last(), Some(&Ask::Release));
        // An error to a text ask is a failure.
        let failed = extract_raw(raw, &Settings::default(), "a.docx", true, None, |_| None);
        assert_eq!(failed.err(), Some(ExtractError::Engine(Missing)));
    }

    #[test]
    fn replies_of_the_wrong_shape_are_refused() {
        let raw = RawConversion {
            page_count: Some(1),
            pages: BTreeMap::from([(
                1,
                PageSize {
                    length: 3,
                    visible: 3,
                },
            )]),
            ..RawConversion::default()
        };
        let plan = || {
            Plan::new(raw.clone(), &Settings::default(), "a.docx", false, None)
                .ok()
                .unwrap()
        };
        for bad in [
            json!({"text": "ab"}),
            json!({"text": "abcd"}),
            json!({"text": 3}),
            json!({"text": "abc", "extra": 1}),
            json!("abc"),
            Value::Null,
        ] {
            let mut p = plan();
            assert!(matches!(
                p.step(),
                Step::Need(Ask::Text { page: 1, chars: 3 })
            ));
            assert_eq!(p.answer(bad.clone()), Err(Missing), "{bad}");
        }
        let mut p = plan();
        assert_eq!(
            p.answer(json!({"text": "abc"})),
            Err(Missing),
            "nothing was asked"
        );
        let mut p = plan();
        let _ = p.step();
        assert_eq!(p.answer(json!({"text": "abc"})), Ok(()));
        assert!(matches!(p.step(), Step::Need(Ask::Release)));
        assert_eq!(p.answer(json!({"ok": null})), Err(Missing));
        let mut p = plan();
        let _ = p.step();
        assert_eq!(p.fail(), Err(Missing));
    }

    #[test]
    fn a_text_layer_slice_must_match_what_was_asked() {
        let raw = RawConversion {
            page_count: Some(1),
            pages: BTreeMap::from([(
                1,
                PageSize {
                    length: 1,
                    visible: 1,
                },
            )]),
            native: Some(BTreeMap::from([(
                1,
                NativeSize {
                    length: 300,
                    visible: 300,
                },
            )])),
            ..RawConversion::default()
        };
        let settings = Settings::default();
        let plan = || {
            Plan::new(raw.clone(), &settings, "a.pdf", false, None)
                .ok()
                .unwrap()
        };
        for bad in [
            json!({"text": "abc", "whole": false}),
            json!({"text": "abc", "whole": true}),
            json!({"text": "abc"}),
            json!({"text": "abc", "whole": "yes"}),
        ] {
            let mut p = plan();
            assert!(matches!(
                p.step(),
                Step::Need(Ask::Native {
                    page: 1,
                    from: 0,
                    chars: NATIVE_CHUNK
                })
            ));
            assert_eq!(p.answer(bad.clone()), Err(Missing), "{bad}");
        }
        let mut p = plan();
        let _ = p.step();
        assert_eq!(
            p.answer(json!({"text": "x".repeat(300), "whole": true})),
            Ok(())
        );
    }

    #[test]
    fn a_layer_of_ten_million_blanks_is_read_in_chunks_and_cleans_like_the_whole() {
        for blank in ["\n", " "] {
            let layer = format!("a{}b", blank.repeat(10_000_000));
            let mut worker = Worker {
                native: BTreeMap::from([(1, layer.clone())]),
                ..Worker::default()
            };
            let settings = Settings {
                native_fallback_min_chars: 1,
                ..Settings::default()
            };
            let raw = worker.raw(Some(1), true, false);
            let out = worker.run(raw, &settings, "a.pdf", false, None);
            let page = out.pages.first().unwrap();
            let whole = clean_native(&layer);
            assert_eq!(page.text, pystr::head(&whole, PAGE_TEXT_CAP));
            assert_eq!(page.truncated, pystr::len(&whole) > PAGE_TEXT_CAP);
            assert_eq!(page.status, Status::Degraded);
            // Only chunk-sized slices, one chunk after the other. Both layers are read to their end: the
            // cleaned prefix of the newline layer stays short, and that of the blank one ("a", its
            // trailing blanks stripped) stays short until the last chunk brings the second word.
            let mut from = 0;
            for ask in worker
                .asked
                .iter()
                .take_while(|a| matches!(a, Ask::Native { .. }))
            {
                assert_eq!(
                    *ask,
                    Ask::Native {
                        page: 1,
                        from,
                        chars: NATIVE_CHUNK
                    }
                );
                from += NATIVE_CHUNK;
            }
            let chunks = worker.count(|a| matches!(a, Ask::Native { .. }));
            assert_eq!(chunks, (10_000_002usize).div_ceil(NATIVE_CHUNK));
        }
    }

    #[test]
    fn a_whitespace_heavy_layer_holds_no_more_than_the_page_cap() {
        // Words far apart: every chunk brings blanks the cleaner may have to keep, and the layer cleans
        // to far more than one page. What the plan holds between chunks stays bounded by the cap (it used
        // to be the whole prefix, rescanned on every chunk).
        let word = format!("w{}", " ".repeat(NATIVE_CHUNK / 3));
        let layer = word.repeat(40);
        let total = pystr::len(&layer);
        let raw = RawConversion {
            page_count: Some(1),
            pages: BTreeMap::from([(
                1,
                PageSize {
                    length: 0,
                    visible: 0,
                },
            )]),
            native: Some(BTreeMap::from([(
                1,
                NativeSize {
                    length: total,
                    visible: pystr::visible(&layer),
                },
            )])),
            ..RawConversion::default()
        };
        let settings = Settings {
            native_fallback_min_chars: 1,
            ..Settings::default()
        };
        let mut p = Plan::new(raw, &settings, "a.pdf", false, None)
            .ok()
            .unwrap();
        let cap_bytes = 4 * (PAGE_TEXT_CAP + 1);
        let mut chunks = 0;
        let out = loop {
            match p.step() {
                Step::Need(Ask::Native { page, from, chars }) => {
                    assert_eq!(page, 1);
                    let rest: String = layer.chars().skip(from).take(chars).collect();
                    let whole = from + pystr::len(&rest) == total;
                    p.answer(json!({"text": rest, "whole": whole})).unwrap();
                    chunks += 1;
                    if let Some(c) = &p.native_acc {
                        assert!(c.out.len() <= cap_bytes && c.pending.len() <= cap_bytes);
                    }
                }
                Step::Need(Ask::Release) => p.answer(Value::Null).unwrap(),
                Step::Need(other) => panic!("only the layer is read: {other:?}"),
                Step::Done(out) => break out,
            }
        };
        // The cleaned text passes the page cap well before the end: reading stops there.
        assert!(chunks < 40 / 3 * 2, "{chunks} chunks");
        let page = out.pages.first().unwrap();
        assert!(page.truncated);
        assert_eq!(page.text, pystr::head(&clean_native(&layer), PAGE_TEXT_CAP));
    }

    #[test]
    fn a_picture_caption_or_text_that_arrives_uncut_is_refused() {
        let raw = RawConversion {
            page_count: Some(1),
            pages: BTreeMap::from([(
                1,
                PageSize {
                    length: 1,
                    visible: 1,
                },
            )]),
            pictures: Some(1),
            ..RawConversion::default()
        };
        let plan = || {
            let mut p = Plan::new(raw.clone(), &Settings::default(), "a.docx", true, None)
                .ok()
                .unwrap();
            let _ = p.step();
            p.answer(json!({"text": "x"})).unwrap();
            assert!(matches!(p.step(), Step::Need(Ask::Picture { index: 0 })));
            p
        };
        let meta = |caption: String, text: String| json!({"page": 1, "image": true, "caption": caption, "text": text});
        assert_eq!(
            plan().answer(meta("c".repeat(1_000_000), String::new())),
            Err(Missing)
        );
        assert_eq!(
            plan().answer(meta("c".repeat(301), String::new())),
            Err(Missing)
        );
        assert_eq!(
            plan().answer(meta(String::new(), "t".repeat(4001))),
            Err(Missing)
        );
        // Cut ones are kept as they are: a cut text may end in blanks the reference kept.
        let mut p = plan();
        let text = format!("{} ", "t".repeat(3999));
        assert_eq!(p.answer(meta("c".repeat(300), text.clone())), Ok(()));
        assert!(matches!(p.step(), Step::Need(Ask::Png { index: 0 })));
        assert_eq!(p.answer(json!({"png": "AQID"})), Ok(()));
        let _ = p.step();
        assert_eq!(p.answer(Value::Null), Ok(()));
        let figure = match p.step() {
            Step::Done(out) => out.figures.unwrap().remove(0),
            Step::Need(_) => panic!("not done"),
        };
        assert_eq!(figure.text, Some(text));
        assert_eq!(figure.caption.map(|c| pystr::len(&c)), Some(300));
    }

    #[test]
    fn contradicting_sizes_and_refusals_are_errors() {
        let raw = RawConversion {
            pages: BTreeMap::from([(
                1,
                PageSize {
                    length: 1,
                    visible: 2,
                },
            )]),
            ..RawConversion::default()
        };
        assert_eq!(
            Plan::new(raw.clone(), &Settings::default(), "a.pdf", false, None).err(),
            Some(ExtractError::Engine(Missing))
        );
        let empty = RawConversion::default();
        assert_eq!(
            Plan::new(empty.clone(), &Settings::default(), "a.md", false, None).err(),
            Some(ExtractError::Unsupported)
        );
        assert_eq!(
            Plan::new(empty, &Settings::default(), "a.docx", false, Some((1, 2))).err(),
            Some(ExtractError::RangeNotPdf)
        );
    }
}
