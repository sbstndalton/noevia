//! The policy-level cases of noevia-services docling/test_extract.py, one Rust test per Python test
//! (same name in snake_case), so the Python file can go without losing a case.
//!
//! Not ported ("engine-level, kept in services test_engine.py"): the tests that need Docling item
//! classes or the real converter, pdfium or PIL:
//! - `_pages_from` with FakeText/FakeTable (the fakes here return the grouped pieces directly);
//! - `test_the_converted_document_is_never_mutated` (StrictDoc, a pydantic stand-in);
//! - `test_conversion_is_bounded_to_page_cap_and_the_document_is_not_touched` and
//!   `test_non_pdf_inputs_get_docling_admission_limits_and_pdfs_keep_theirs` (`_convert` against a
//!   fake converter object);
//! - `test_an_unreadable_file_yields_no_native_text` (`_native_page_text` on a missing file);
//! - `test_encode_png_downscales_and_skips_tiny_images` (PIL).
//!
//! Adaptations: Python's synthetic PDFs read by pdfium become a canned text layer in the fake;
//! monkeypatched module constants (PAGE_TEXT_CAP, FIGURE_TOTAL_CAP) become inputs that cross the
//! real constants.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use docling_extract::{
    env_int, extract, ConvertCall, Converted, Engine, ExtractError, Extracted, Method, Picture,
    Settings, Status, FIGURE_CAP, FIGURE_MIN_SIDE, FILE_SIZE_CAP, PAGE_CAP, PAGE_TEXT_CAP,
    SUPPORTED, TOTAL_TEXT_CAP,
};
use std::collections::BTreeMap;

/// A fake image: its size in pixels.
type Size = (u32, u32);
/// One picture row of a fake converted document: page, image, caption, text.
type PictureRow = (i64, Option<Size>, &'static str, &'static str);
type Encoder = fn(&Size) -> Option<Vec<u8>>;

struct Fake {
    page_count: Option<i64>,
    converted: Vec<i64>,
    grouped: BTreeMap<i64, Vec<String>>,
    /// The PDF's text layer; `None` makes the read fail.
    native: Option<BTreeMap<i64, String>>,
    pictures: Vec<PictureRow>,
    encode: Encoder,
    convert_calls: Vec<ConvertCall>,
    native_calls: Vec<Vec<i64>>,
}

impl Fake {
    /// No pages, an empty (readable) text layer, no pictures.
    fn new() -> Self {
        Self {
            page_count: None,
            converted: Vec::new(),
            grouped: BTreeMap::new(),
            native: Some(BTreeMap::new()),
            pictures: Vec::new(),
            encode: synthetic_png,
            convert_calls: Vec::new(),
            native_calls: Vec::new(),
        }
    }
}

impl Engine for Fake {
    type Document = ();
    type Image = Size;
    type Error = &'static str;

    fn convert(&mut self, _: &str, call: &ConvertCall) -> Result<Converted<()>, &'static str> {
        self.convert_calls.push(call.clone());
        Ok(Converted {
            document: (),
            page_count: self.page_count,
        })
    }
    fn pages_from(&mut self, _: &()) -> Result<BTreeMap<i64, Vec<String>>, &'static str> {
        Ok(self.grouped.clone())
    }
    fn converted_pages(&mut self, _: &()) -> Vec<i64> {
        self.converted.clone()
    }
    fn native_text(
        &mut self,
        _: &str,
        numbers: &[i64],
    ) -> Result<BTreeMap<i64, String>, &'static str> {
        self.native_calls.push(numbers.to_vec());
        let layer = self.native.as_ref().ok_or("pdfium exploded")?;
        Ok(layer
            .iter()
            .filter(|(n, _)| numbers.contains(n))
            .map(|(n, t)| (*n, t.clone()))
            .collect())
    }
    fn pictures_from(&mut self, _: &()) -> Result<Vec<Picture<Size>>, &'static str> {
        Ok(self
            .pictures
            .iter()
            .map(|(page, image, caption, text)| Picture {
                page: *page,
                image: *image,
                caption: (*caption).into(),
                text: (*text).into(),
            })
            .collect())
    }
    fn encode_png(&mut self, image: &Size) -> Result<Option<Vec<u8>>, &'static str> {
        Ok((self.encode)(image))
    }
}

/// The default encoder: a PNG-looking blob that names the image size.
fn synthetic_png(size: &Size) -> Option<Vec<u8>> {
    let mut data = b"\x89PNG synthetic ".to_vec();
    data.extend_from_slice(format!("{size:?}").as_bytes());
    Some(data)
}

/// Python's fake `_pages_from`: pieces stripped, blank ones dropped, grouped by page in order.
fn grouped(items: &[(i64, &str)]) -> BTreeMap<i64, Vec<String>> {
    let mut out: BTreeMap<i64, Vec<String>> = BTreeMap::new();
    for (page, piece) in items {
        if !piece.trim().is_empty() {
            out.entry(*page).or_default().push(piece.trim().to_owned());
        }
    }
    out
}

/// Python's `run` document: pages 1..=total converted, the items as the engine's pieces.
fn fake(items: &[(i64, &str)], total: i64) -> Fake {
    Fake {
        converted: (1..=total).collect(),
        grouped: grouped(items),
        ..Fake::new()
    }
}

/// Extract with default settings, no figures and no range.
fn run(fake: &mut Fake, name: &str) -> Extracted {
    extract(fake, &Settings::default(), "/unused", name, false, None).unwrap()
}

fn statuses(out: &Extracted) -> Vec<Status> {
    out.pages.iter().map(|p| p.status).collect()
}

fn numbers(out: &Extracted) -> Vec<i64> {
    out.pages.iter().map(|p| p.number).collect()
}

/// A page's worth of synthetic text-layer lines, numbered from `start`.
fn page_lines(start: usize) -> Vec<String> {
    (start..start + 14)
        .map(|n| format!("Stock list line {n}: pallets counted in aisle {n} of the warehouse"))
        .collect()
}

#[test]
fn test_unsupported_formats_are_refused_by_name_not_silently_empty() {
    for name in ["archive.zip", "firmware.bin", "noextension", "notes.md"] {
        let mut f = fake(&[], 1);
        assert_eq!(
            extract(&mut f, &Settings::default(), "/unused", name, false, None),
            Err(ExtractError::Unsupported),
            "{name}"
        );
        assert!(f.convert_calls.is_empty(), "{name}");
    }
}

#[test]
fn test_the_office_formats_that_previously_did_nothing_are_supported() {
    for suffix in [".docx", ".pptx", ".xlsx", ".odt", ".odp", ".ods", ".epub"] {
        assert!(SUPPORTED.contains(&suffix), "{suffix}");
    }
}

#[test]
fn test_items_are_grouped_by_page_and_joined_in_order() {
    let mut f = fake(&[(1, "first"), (1, "second"), (2, "later")], 2);
    let out = run(&mut f, "doc.pdf");
    assert_eq!(numbers(&out), [1, 2]);
    assert_eq!(out.pages[0].text, "first\n\nsecond");
    assert_eq!(out.pages[1].text, "later");
    assert!(out.pages.iter().all(|p| p.method == Method::Docling));
}

#[test]
fn test_a_table_survives_as_markdown_so_its_structure_reaches_the_model() {
    let table = "| a | b |\n| --- | --- |\n| 1 | 2 |";
    let mut f = fake(&[(1, "intro"), (1, table)], 1);
    let out = run(&mut f, "doc.pdf");
    assert!(out.pages[0].text.contains(table));
}

#[test]
fn test_a_page_with_no_text_is_blank_not_ocr_needed() {
    let mut f = fake(&[(1, "only page one")], 2);
    let out = run(&mut f, "doc.pdf");
    assert_eq!(out.pages[0].status, Status::Native);
    assert_eq!(out.pages[1].status, Status::Blank);
}

#[test]
fn test_an_oversized_page_is_capped_and_says_so() {
    let mut f = fake(&[], 1);
    f.grouped.insert(1, vec!["x".repeat(PAGE_TEXT_CAP + 500)]);
    let out = run(&mut f, "doc.pdf");
    let page = &out.pages[0];
    assert!(page.truncated);
    assert_eq!(page.status, Status::Truncated);
    assert_eq!(page.text.len(), PAGE_TEXT_CAP);
}

#[test]
fn test_the_whole_document_budget_is_shared_across_pages() {
    let wanted = i64::try_from(TOTAL_TEXT_CAP / PAGE_TEXT_CAP + 2).unwrap();
    let mut f = fake(&[], wanted);
    f.grouped = (1..=wanted)
        .map(|n| (n, vec!["y".repeat(PAGE_TEXT_CAP)]))
        .collect();
    let out = run(&mut f, "doc.pdf");
    let spent: usize = out.pages.iter().map(|p| p.text.len()).sum();
    assert!(spent <= TOTAL_TEXT_CAP);
    assert_eq!(
        out.pages.last().unwrap().text,
        "",
        "the budget runs out rather than being exceeded"
    );
}

#[test]
fn test_page_count_is_capped_and_the_overflow_is_reported() {
    let total = PAGE_CAP + 40;
    let mut f = fake(&[(1, "z")], total);
    let out = run(&mut f, "doc.pdf");
    assert_eq!(out.pages.len(), usize::try_from(PAGE_CAP).unwrap());
    assert!(out.truncated_pages);
    assert_eq!(out.total, total, "the real length is still reported");
}

#[test]
fn test_a_document_declaring_no_pages_still_reports_one() {
    let mut f = fake(&[(1, "body")], 0);
    let out = run(&mut f, "memo.docx");
    assert_eq!(out.total, 1);
    assert_eq!(out.pages[0].text, "body");
}

#[test]
fn test_the_true_length_is_read_from_the_input_not_the_converted_pages() {
    let mut f = fake(&[(1, "body")], PAGE_CAP);
    f.page_count = Some(334);
    let out = run(&mut f, "book.pdf");
    assert_eq!(
        out.total, 334,
        "the real length survives the conversion cap"
    );
    assert!(out.truncated_pages);
    assert_eq!(out.pages.len(), usize::try_from(PAGE_CAP).unwrap());
}

#[test]
fn test_a_page_count_that_is_absent_or_nonsense_falls_back_to_the_document() {
    // The engine boundary turns "many" and True into None; None, zero and negatives reach the policy.
    for bogus in [None, Some(0), Some(-5)] {
        let mut f = fake(&[(1, "body")], 2);
        f.page_count = bogus;
        let out = run(&mut f, "memo.docx");
        assert_eq!(out.total, 2, "fell back for {bogus:?}");
        assert!(!out.truncated_pages);
    }
}

#[test]
fn test_a_bare_document_without_a_page_count_still_works() {
    let mut f = fake(&[(1, "body")], 3);
    let out = run(&mut f, "doc.pdf");
    assert_eq!(out.total, 3);
}

// ── #700: a page with real text is never silently reported blank ─────────────

#[test]
fn test_text_inside_a_picture_region_falls_back_to_the_native_text_layer() {
    let lines = page_lines(1);
    let mut f = fake(&[], 1);
    f.native = Some([(1, lines.join("\n"))].into_iter().collect());
    let out = run(&mut f, "doc.pdf");
    let page = &out.pages[0];
    assert_eq!(page.status, Status::Degraded);
    assert_eq!(page.reason, Some("native-fallback"));
    assert_eq!(page.method, Method::Pdfium);
    assert!(page.text.contains(lines[0].as_str()));
    assert!(page.text.contains(lines.last().unwrap().as_str()));
}

#[test]
fn test_a_near_empty_docling_page_also_falls_back() {
    let mut f = fake(&[(1, "Figure 1")], 1);
    f.native = Some([(1, page_lines(1).join("\n"))].into_iter().collect());
    let out = run(&mut f, "doc.pdf");
    assert_eq!(out.pages[0].status, Status::Degraded);
    assert!(out.pages[0].text.contains("aisle 12"));
}

#[test]
fn test_a_text_page_docling_read_is_left_alone_and_pdfium_is_not_consulted() {
    let lines = page_lines(1);
    let joined = lines.join("\n");
    let mut f = fake(&[(1, joined.as_str())], 1);
    f.native = Some([(1, joined.clone())].into_iter().collect());
    let out = run(&mut f, "doc.pdf");
    let page = &out.pages[0];
    assert_eq!(page.status, Status::Native);
    assert_eq!(page.method, Method::Docling);
    assert!(page.reason.is_none());
    assert!(
        f.native_calls.is_empty(),
        "a page Docling read in full costs no second parse"
    );
}

#[test]
fn test_a_truly_blank_page_stays_blank() {
    let mut f = fake(&[], 1);
    let out = run(&mut f, "doc.pdf");
    assert_eq!(out.pages[0].status, Status::Blank);
    assert_eq!(out.pages[0].text, "");
}

#[test]
fn test_a_picture_with_no_text_layer_stays_blank() {
    let mut f = fake(&[], 1);
    f.native = Some([(1, String::new())].into_iter().collect());
    assert_eq!(run(&mut f, "doc.pdf").pages[0].status, Status::Blank);
}

#[test]
fn test_a_short_text_layer_below_the_threshold_is_not_promoted() {
    let mut f = fake(&[], 1);
    f.native = Some([(1, "Page 3 of 9".to_owned())].into_iter().collect());
    assert_eq!(run(&mut f, "doc.pdf").pages[0].status, Status::Blank);
}

#[test]
fn test_the_threshold_is_configurable() {
    let mut f = fake(&[], 1);
    f.native = Some([(1, "Page 3 of 9".to_owned())].into_iter().collect());
    let settings = Settings {
        native_fallback_min_chars: 5,
        ..Settings::default()
    };
    let out = extract(&mut f, &settings, "/unused", "doc.pdf", false, None).unwrap();
    assert_eq!(out.pages[0].status, Status::Degraded);
    assert_eq!(env_int(Some("350"), 200), 350);
    for bogus in ["", "lots", "0", "-4"] {
        assert_eq!(env_int(Some(bogus), 200), 200, "{bogus}");
    }
}

#[test]
fn test_a_mixed_document_reports_each_page_for_what_it_is() {
    let lines = page_lines(1);
    let joined = lines.join("\n");
    let mut f = fake(&[(1, joined.as_str())], 3);
    f.native = Some(
        [
            (1, joined.clone()),
            (2, page_lines(20).join("\n")),
            (3, String::new()),
        ]
        .into_iter()
        .collect(),
    );
    let out = run(&mut f, "doc.pdf");
    assert_eq!(
        statuses(&out),
        [Status::Native, Status::Degraded, Status::Blank]
    );
    assert!(out.pages[1].text.contains("aisle 20"));
}

#[test]
fn test_only_the_pages_docling_left_short_are_read_natively() {
    let long = "x".repeat(500);
    let mut f = fake(&[(1, long.as_str())], 2);
    run(&mut f, "doc.pdf");
    assert_eq!(f.native_calls, vec![vec![2]]);
}

#[test]
fn test_a_failing_text_layer_read_never_fails_the_conversion() {
    let mut f = fake(&[], 1);
    f.native = None;
    let out = run(&mut f, "doc.pdf");
    assert_eq!(out.pages[0].status, Status::Blank);
}

#[test]
fn test_non_pdf_formats_never_consult_the_pdf_text_layer() {
    let mut f = fake(&[], 1);
    let out = run(&mut f, "memo.docx");
    assert!(
        f.native_calls.is_empty(),
        "pdfium must not be asked about a DOCX"
    );
    assert_eq!(out.pages[0].status, Status::Blank);
}

#[test]
fn test_fallback_text_obeys_the_page_cap_and_stays_degraded() {
    // Python lowers PAGE_TEXT_CAP to 300; here the text layer is longer than the real cap.
    let mut f = fake(&[], 1);
    f.native = Some(
        [(1, "word ".repeat(PAGE_TEXT_CAP / 4))]
            .into_iter()
            .collect(),
    );
    let out = run(&mut f, "doc.pdf");
    let page = &out.pages[0];
    assert_eq!(page.status, Status::Degraded);
    assert!(page.truncated);
    assert_eq!(page.text.chars().count(), PAGE_TEXT_CAP);
}

// ── #1726: figures and the scanned-page marker (multimodal RAG) ──────────────

/// Python's `run_figures`: figures asked for, `layer` the PDF text layer, `encode` the PNG encoder.
fn run_figures(
    items: &[(i64, &str)],
    pictures: Vec<PictureRow>,
    name: &str,
    total: i64,
    layer: &[(i64, String)],
    encode: Encoder,
) -> (Extracted, Fake) {
    let mut f = fake(items, total);
    f.pictures = pictures;
    f.native = Some(layer.iter().cloned().collect());
    f.encode = encode;
    let out = extract(&mut f, &Settings::default(), "/unused", name, true, None).unwrap();
    (out, f)
}

fn real_layer() -> String {
    "A real text layer ".repeat(10)
}

#[test]
fn test_without_figures_the_result_has_no_figures_and_no_ocr_marker() {
    let mut f = fake(&[(1, "first")], 1);
    let out = run(&mut f, "doc.pdf");
    assert!(out.figures.is_none());
    assert!(out.pages.iter().all(|p| p.ocr.is_none()));
}

#[test]
fn test_figures_come_back_with_page_caption_and_text_and_the_converter_is_asked_for_them() {
    let layer = [(1, real_layer()), (2, real_layer())];
    let (out, f) = run_figures(
        &[(1, "intro"), (2, "more")],
        vec![
            (1, Some((400, 300)), "Figure 1: Orchard yield", "apples 40%"),
            (2, Some((400, 300)), "", ""),
        ],
        "doc.pdf",
        2,
        &layer,
        synthetic_png,
    );
    assert!(f.convert_calls[0].figures);
    let figures = out.figures.unwrap();
    let rows: Vec<_> = figures
        .iter()
        .map(|g| (g.page, g.index, g.caption.as_deref(), g.text.as_deref()))
        .collect();
    assert_eq!(
        rows,
        [
            (1, 0, Some("Figure 1: Orchard yield"), Some("apples 40%")),
            (2, 1, None, None)
        ]
    );
    assert_eq!(figures[0].mime, "image/png");
    // Base64 of the bytes 0x89 'P' 'N' (the PNG signature's start) is "iVBO".
    assert!(figures[0].data.starts_with("iVBO"));
    assert_eq!(
        out.pages.iter().map(|p| p.ocr).collect::<Vec<_>>(),
        [Some(false), Some(false)]
    );
}

#[test]
fn test_a_scanned_page_is_marked_and_its_figures_are_never_returned() {
    // Page 2 has no text layer, yet Docling returned text for it: that text came from OCR.
    let layer = [(1, real_layer()), (2, String::new())];
    let (out, _) = run_figures(
        &[(1, "intro"), (2, "words Tesseract read")],
        vec![(1, Some((400, 300)), "", ""), (2, Some((400, 300)), "", "")],
        "doc.pdf",
        2,
        &layer,
        synthetic_png,
    );
    assert_eq!(
        out.pages.iter().map(|p| p.ocr).collect::<Vec<_>>(),
        [Some(false), Some(true)]
    );
    let pages: Vec<i64> = out.figures.unwrap().iter().map(|g| g.page).collect();
    assert_eq!(pages, [1]);
}

#[test]
fn test_an_image_input_has_no_figures_of_its_own() {
    let (out, _) = run_figures(
        &[(1, "receipt text")],
        vec![(1, Some((400, 300)), "", "")],
        "photo.png",
        1,
        &[],
        synthetic_png,
    );
    assert_eq!(out.figures, Some(Vec::new()));
    assert_eq!(out.pages[0].ocr, Some(true));
}

/// Encoder that drops images under the minimum side, as the engine's does.
fn skip_tiny(size: &Size) -> Option<Vec<u8>> {
    if size.0 < FIGURE_MIN_SIDE {
        None
    } else {
        Some(b"\x89PNG x".to_vec())
    }
}

/// A PNG whose base64 is 8 MiB: a second one cannot fit FIGURE_TOTAL_CAP (12 MiB).
fn six_mebibytes(_: &Size) -> Option<Vec<u8>> {
    Some(vec![0; 6 * 1024 * 1024])
}

#[test]
fn test_figures_skip_missing_images_unknown_pages_tiny_images_and_respect_the_caps() {
    let layer = [(1, real_layer())];
    let mut pictures: Vec<PictureRow> = vec![
        (1, None, "", ""),
        (9, Some((400, 300)), "", ""),
        (1, Some((10, 10)), "", ""),
    ];
    pictures.extend((0..70).map(|_| (1, Some((400, 300)), "", "")));
    let (out, _) = run_figures(&[(1, "intro")], pictures, "doc.pdf", 1, &layer, skip_tiny);
    assert_eq!(out.figures.unwrap().len(), FIGURE_CAP);
    // Python lowers FIGURE_TOTAL_CAP to 30; here each figure is a large share of the real cap.
    let pictures: Vec<PictureRow> = (0..5).map(|_| (1, Some((400, 300)), "", "")).collect();
    let (out, _) = run_figures(
        &[(1, "intro")],
        pictures,
        "doc.pdf",
        1,
        &layer,
        six_mebibytes,
    );
    assert_eq!(
        out.figures.unwrap().len(),
        1,
        "the total size cap stops further figures"
    );
}

// ── #1864: page ranges ───────────────────────────────────────────────────────

#[test]
fn test_a_page_range_converts_and_returns_only_that_range_with_the_true_total() {
    let mut f = Fake::new();
    f.converted = (26..=50).collect();
    f.page_count = Some(1000);
    f.grouped = (26..=50)
        .map(|n| (n, vec![format!("SYN-RANGE-{n}")]))
        .collect();
    let out = extract(
        &mut f,
        &Settings::default(),
        "/unused",
        "big.pdf",
        false,
        Some((26, 50)),
    )
    .unwrap();
    assert_eq!(f.convert_calls.len(), 1);
    assert_eq!(f.convert_calls[0].pages, Some((26, 50)));
    assert_eq!(numbers(&out), (26..=50).collect::<Vec<i64>>());
    assert_eq!(out.pages[0].text, "SYN-RANGE-26");
    assert_eq!(out.total, 1000);
    assert!(out.truncated_pages);
}

#[test]
fn test_the_last_range_stops_at_the_document_end_and_says_nothing_follows() {
    let mut f = Fake::new();
    f.converted = (51..=60).collect();
    f.page_count = Some(60);
    f.grouped = grouped(&[(60, "end")]);
    let out = extract(
        &mut f,
        &Settings::default(),
        "/unused",
        "big.pdf",
        false,
        Some((51, 75)),
    )
    .unwrap();
    assert_eq!(numbers(&out), (51..=60).collect::<Vec<i64>>());
    assert_eq!(out.total, 60);
    assert!(!out.truncated_pages);
}

#[test]
fn test_a_range_without_a_known_total_counts_from_its_absolute_page_numbers() {
    let mut f = Fake::new();
    f.converted = (26..=30).collect();
    let out = extract(
        &mut f,
        &Settings::default(),
        "/unused",
        "big.pdf",
        false,
        Some((26, 30)),
    )
    .unwrap();
    assert_eq!(numbers(&out), (26..=30).collect::<Vec<i64>>());
}

#[test]
fn test_page_ranges_are_for_pdfs_only() {
    let mut f = Fake::new();
    assert_eq!(
        extract(
            &mut f,
            &Settings::default(),
            "/unused",
            "sheet.xlsx",
            false,
            Some((1, 2))
        ),
        Err(ExtractError::RangeNotPdf)
    );
    assert!(f.convert_calls.is_empty());
}

#[test]
fn test_a_ranged_conversion_passes_the_range_and_the_larger_file_cap() {
    let settings = Settings::default();
    let mut f = Fake::new();
    f.page_count = Some(900);
    let range = Some((301, 325));
    let out = extract(&mut f, &settings, "/x/big.pdf", "big.pdf", false, range).unwrap();
    assert_eq!(
        f.convert_calls,
        [ConvertCall {
            figures: false,
            pages: Some((301, 325)),
            page_range: (301, 325),
            max_file_size: settings.ranged_file_size_cap,
            max_num_pages: None,
        }]
    );
    assert_eq!(out.total, 900);
    assert!(settings.ranged_file_size_cap > FILE_SIZE_CAP);
}
