//! The engine's raw results, for the worker that keeps only the engine in Python (noevia-services
//! docling/engine.py). The worker answers with what the engine calls produced and this crate applies
//! the policy, in two stages so that no reply carries more than one picture:
//!
//! 1. `raw(path, name, figures, pages)` answers one [`RawConversion`] (every key as written by
//!    `json.dumps`):
//!
//! ```text
//! {"page_count": int | null,            # the input's own page count (None when it reports none)
//!  "converted_pages": [int],            # document.pages
//!  "grouped": {"<page>": [str]},        # pages_from(document), only the pages of the range
//!  "grouped_last": int | null,          # the highest page pages_from gave (any range), null = none
//!  "native": {"<page>": str} | null,    # PDFs: the text layer of every page of the range; null = failed
//!  "pictures": [{"page": int, "image": bool, "caption": str, "text": str}] | null}
//! ```
//!
//! 2. For each picture the policy would encode, in order, `{"picture": <index>}` answers
//!    `{"png": base64 | null}` (null: too small or the encoding failed, the same `continue` in
//!    extract.py), and `{"picture": null}` drops the document's pictures afterwards.
//!
//! [`stage`] gives the pages (and OCR marks) at once plus the pictures to ask for; a
//! [`crate::FigureSelector`] applies the figure caps to the answers as they arrive, so the engine
//! encodes exactly the pictures extract.py's `_figures` would have encoded, and every reply stays small
//! however many pictures a document has (a scanned book has one per page). Conversion failures never
//! reach this type: the worker answers `{"error": true}` for them.

use crate::{
    extract, suffix_of, ConvertCall, Converted, Engine, ExtractError, Extracted, FigureSelector,
    Picture, Settings, IMAGE_SUFFIXES,
};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RawConversion {
    pub page_count: Option<i64>,
    #[serde(default)]
    pub converted_pages: Vec<i64>,
    pub grouped: BTreeMap<i64, Vec<String>>,
    #[serde(default)]
    pub grouped_last: Option<i64>,
    #[serde(default)]
    pub native: Option<BTreeMap<i64, String>>,
    #[serde(default)]
    pub pictures: Option<Vec<RawPicture>>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RawPicture {
    pub page: i64,
    /// The engine kept an image for it (extract.py's `image is not None`).
    pub image: bool,
    #[serde(default)]
    pub caption: String,
    #[serde(default)]
    pub text: String,
}

/// A raw part the worker marked as failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Missing;

/// [`Engine`] over one [`RawConversion`], without pictures: [`stage`] handles those.
struct RawEngine {
    raw: RawConversion,
}

impl Engine for RawEngine {
    type Document = ();
    type Image = ();
    type Error = Missing;

    fn convert(&mut self, _: &str, _: &ConvertCall) -> Result<Converted<()>, Missing> {
        Ok(Converted {
            document: (),
            page_count: self.raw.page_count.filter(|&count| count > 0),
        })
    }

    fn pages_from(&mut self, _: &()) -> Result<BTreeMap<i64, Vec<String>>, Missing> {
        let mut grouped = self.raw.grouped.clone();
        // The policy reads only the range's pages, and the highest page for a document that reports no
        // count: an empty entry there gives the same total and no text.
        if let Some(last) = self.raw.grouped_last {
            grouped.entry(last).or_default();
        }
        Ok(grouped)
    }

    fn converted_pages(&mut self, _: &()) -> Vec<i64> {
        self.raw.converted_pages.clone()
    }

    fn native_text(&mut self, _: &str, numbers: &[i64]) -> Result<BTreeMap<i64, String>, Missing> {
        let native = self.raw.native.as_ref().ok_or(Missing)?;
        Ok(numbers
            .iter()
            .filter_map(|n| native.get(n).map(|text| (*n, text.clone())))
            .collect())
    }

    fn pictures_from(&mut self, _: &()) -> Result<Vec<Picture<()>>, Missing> {
        Ok(Vec::new())
    }

    fn encode_png(&mut self, _: &()) -> Result<Option<Vec<u8>>, Missing> {
        Ok(None)
    }
}

/// A picture the policy encodes if the figure caps still allow it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    /// Position among all the engine's pictures: what `{"picture": index}` asks for.
    pub index: usize,
    pub page: i64,
    pub caption: String,
    pub text: String,
}

/// The pages are done; the figures wait for the PNGs of [`Staged::candidates`].
#[derive(Debug)]
pub struct Staged {
    out: Extracted,
    candidates: Vec<Candidate>,
}

impl Staged {
    /// In document order. Empty when figures were not asked for, for image inputs and when the engine
    /// could not list the pictures.
    pub fn candidates(&self) -> &[Candidate] {
        &self.candidates
    }

    /// The answer, with the selector's figures when figures were asked for.
    pub fn complete(mut self, selector: FigureSelector) -> Extracted {
        if self.out.figures.is_some() {
            self.out.figures = Some(selector.finish());
        }
        self.out
    }
}

/// The policy over a raw reply, up to the figures: pages, totals and OCR marks are final.
pub fn stage(
    raw: RawConversion,
    settings: &Settings,
    path: &str,
    name: &str,
    figures: bool,
    pages: Option<(i64, i64)>,
) -> Result<Staged, ExtractError<Missing>> {
    let pictures = raw.pictures.clone();
    let out = extract(&mut RawEngine { raw }, settings, path, name, figures, pages)?;
    let mut candidates = Vec::new();
    if figures && !IMAGE_SUFFIXES.contains(&suffix_of(name).as_str()) {
        // `_figures` skips pictures without an image, off the converted range or on a page read by OCR;
        // the OCR marks are the scanned set.
        let readable: BTreeSet<i64> = out
            .pages
            .iter()
            .filter(|p| p.ocr != Some(true))
            .map(|p| p.number)
            .collect();
        for (index, picture) in pictures.unwrap_or_default().into_iter().enumerate() {
            if picture.image && readable.contains(&picture.page) {
                candidates.push(Candidate {
                    index,
                    page: picture.page,
                    caption: picture.caption,
                    text: picture.text,
                });
            }
        }
    }
    Ok(Staged { out, candidates })
}

/// [`stage`], then each candidate's PNG from `encode` (`None` = skipped) until the caps are reached:
/// the same answer extract.py's `extract()` gives for the same engine.
pub fn extract_raw(
    raw: RawConversion,
    settings: &Settings,
    path: &str,
    name: &str,
    figures: bool,
    pages: Option<(i64, i64)>,
    mut encode: impl FnMut(usize) -> Option<Vec<u8>>,
) -> Result<Extracted, ExtractError<Missing>> {
    let staged = stage(raw, settings, path, name, figures, pages)?;
    let mut selector = FigureSelector::default();
    for candidate in staged.candidates() {
        if selector.is_full() {
            break;
        }
        if let Some(png) = encode(candidate.index) {
            selector.offer(
                candidate.index,
                candidate.page,
                &candidate.caption,
                &candidate.text,
                &png,
            );
        }
    }
    Ok(staged.complete(selector))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_worker_shape() {
        let raw: RawConversion = serde_json::from_str(
            r#"{"page_count": null, "converted_pages": [1, 2], "grouped": {"1": ["a"], "2": ["b"]},
                "grouped_last": 2, "native": {"1": "layer text that is long enough"},
                "pictures": [{"page": 1, "image": true, "caption": "c", "text": ""}]}"#,
        )
        .unwrap_or_default();
        assert_eq!(raw.converted_pages, [1, 2]);
        assert_eq!(raw.grouped.get(&2).map(Vec::len), Some(1));
        let mut asked = Vec::new();
        let out = extract_raw(
            raw,
            &Settings::default(),
            "/t/input.pdf",
            "a.pdf",
            true,
            None,
            |i| {
                asked.push(i);
                Some(vec![1, 2, 3])
            },
        );
        let figures = out.ok().and_then(|out| out.figures).unwrap_or_default();
        assert_eq!(asked, [0]);
        assert_eq!(figures.len(), 1);
        assert_eq!(figures.first().map(|f| f.data.as_str()), Some("AQID"));
        assert!(serde_json::from_str::<RawConversion>(r#"{"grouped": {}, "extra": 1}"#).is_err());
        assert!(serde_json::from_str::<RawConversion>(r#"{"page_count": 1}"#).is_err());
        assert!(serde_json::from_str::<RawPicture>(r#"{"page": 1, "png": "AQID"}"#).is_err());
    }

    #[test]
    fn grouped_last_keeps_the_total_of_a_filtered_reply() {
        // No count, no converted pages: the total is the highest page the engine gave, even when the
        // worker sent only the range's pages.
        let raw = RawConversion {
            grouped: BTreeMap::from([(1, vec!["a".to_owned()])]),
            grouped_last: Some(400),
            ..RawConversion::default()
        };
        let out = extract_raw(
            raw,
            &Settings::default(),
            "/t/x.docx",
            "x.docx",
            false,
            None,
            |_| None,
        )
        .ok();
        assert_eq!(out.as_ref().map(|o| o.total), Some(400));
        assert_eq!(out.as_ref().map(|o| o.pages.len()), Some(300));
        assert_eq!(out.map(|o| o.truncated_pages), Some(true));
    }

    #[test]
    fn only_readable_pages_with_images_are_asked_for_and_the_cap_stops_asking() {
        let many: Vec<RawPicture> = (0..200)
            .map(|i| RawPicture {
                page: 1 + i % 3,
                image: i % 5 != 0,
                caption: String::new(),
                text: String::new(),
            })
            .collect();
        let raw = RawConversion {
            page_count: Some(2),
            grouped: BTreeMap::from([(1, vec!["x".to_owned()]), (2, vec!["y".to_owned()])]),
            native: Some(BTreeMap::new()),
            pictures: Some(many),
            ..RawConversion::default()
        };
        // Both pages have engine text and no text layer: read by OCR, nothing is asked for.
        let staged = stage(
            raw.clone(),
            &Settings::default(),
            "/t/a.pdf",
            "a.pdf",
            true,
            None,
        )
        .ok();
        assert_eq!(staged.map(|s| s.candidates().len()), Some(0));
        // A docx has no text layer test: every picture with an image on pages 1-2 is a candidate, and the
        // selector stops asking at the figure cap.
        let mut asked = 0;
        let out = extract_raw(
            raw,
            &Settings::default(),
            "/t/a.docx",
            "a.docx",
            true,
            None,
            |_| {
                asked += 1;
                Some(vec![7])
            },
        )
        .ok()
        .and_then(|o| o.figures)
        .unwrap_or_default();
        assert_eq!(out.len(), crate::FIGURE_CAP);
        assert_eq!(asked, crate::FIGURE_CAP);
        assert!(out.iter().all(|f| f.page != 3 && f.index % 5 != 0));
    }
}
