"""engine_raw.raw with the engine stubbed: the same refusals as extract(), and the raw shape the Rust policy
(noevia-rs crates/docling-extract raw.rs) reads. The policy itself is compared with extract() by that crate's
Python-oracle test."""
import base64

import engine_raw
import extract as extractor
import pytest


class Doc:
    pages = {1: object(), 2: object()}


def engine(native=None, pictures=None, png=b"\x89PNG"):
    calls = []

    def convert(path, figures=False, pages=None):
        calls.append(("convert", figures, pages))
        return extractor.Converted(Doc(), None)

    def native_text(path, numbers):
        calls.append(("native_text", list(numbers)))
        if native is None:
            raise RuntimeError("no layer")
        return {n: native[n] for n in numbers if n in native}

    def pictures_from(document):
        calls.append(("pictures_from",))
        if pictures is None:
            raise RuntimeError("no pictures")
        return pictures

    return calls, dict(convert=convert, pages_from=lambda d: {1: ["a"], 2: ["b"]}, native_text=native_text,
                       pictures_from=pictures_from, encode_png=lambda image: png if image != "small" else None)


@pytest.mark.parametrize("name, pages", [("notes.md", None), ("noext", None), ("a.docx", (1, 2))])
def test_refusals_match_extract(name, pages):
    calls, fns = engine()
    with pytest.raises(ValueError) as raw_error:
        engine_raw.raw("/t/x", name, pages=pages, **fns)
    with pytest.raises(ValueError) as extract_error:
        extractor.extract("/t/x", name, pages=pages, **fns)
    assert str(raw_error.value) == str(extract_error.value)
    assert calls == []


def test_pdf_reply_shape():
    calls, fns = engine(native={1: "layer", 2: None},
                        pictures=[(1, "img", "cap", "words"), (2, "small", None, None), (1, None, "", "")])
    out = engine_raw.raw("/t/input.pdf", "a.pdf", figures=True, **fns)
    assert out == {
        "page_count": None,
        "converted_pages": [1, 2],
        "grouped": {"1": ["a"], "2": ["b"]},  # one piece each: joined pieces stay one string
        "native": {"1": "layer", "2": ""},
        "pictures": [
            {"page": 1, "png": base64.b64encode(b"\x89PNG").decode(), "caption": "cap", "text": "words"},
            {"page": 2, "png": None, "caption": "", "text": ""},
            {"page": 1, "png": None, "caption": "", "text": ""},
        ],
    }
    # The text layer is read once, for the pages extract() could return (2 here, not PAGE_CAP).
    assert calls == [("convert", True, None), ("native_text", [1, 2]), ("pictures_from",)]


def test_failed_parts_are_null_and_images_have_no_pictures():
    calls, fns = engine()
    out = engine_raw.raw("/t/input.pdf", "a.pdf", figures=True, **fns)
    assert out["native"] is None and out["pictures"] is None
    calls, fns = engine(native={}, pictures=[])
    out = engine_raw.raw("/t/input.png", "scan.png", figures=True, **fns)
    assert out["native"] is None and out["pictures"] is None
    assert calls == [("convert", True, None)]
