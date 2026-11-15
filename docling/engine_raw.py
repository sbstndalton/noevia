"""Engine-only half of extract.py, for a native parent that applies the extraction policy itself.

noevia-rs crates/docling-extract ports extract.py's policy (`extract()`, `_figures()`: page statuses, caps,
the #700 native-text fallback, the #1726 OCR marks and figure caps). This module answers with what the
five engine calls produced, and the Rust `extract_raw` turns that into exactly the reply `extract()` gives:

    python isolated_worker.py --stdout-replies engine_raw:raw

Not used yet: the image does not copy this file and noevia-docling still asks for `extract:extract`.

Reply (see raw.rs): {"page_count", "converted_pages", "grouped", "native", "pictures"}. Differences in
the work done, not in the answer: the PDF text layer is read for every page of the range (extract() reads
only the pages the fallback needs, and once more for the OCR marks), and every picture with an image is
encoded (extract() stops at the figure cap and skips pages read by OCR). Known limit: every picture is one
entry, so a document with about 2,000 pictures exceeds the native server's reply bound (422) where extract()
answers.
"""
import base64

import extract as ex


def raw(path, name, figures=False, pages=None, convert=ex._convert, pages_from=ex._pages_from,
        native_text=ex._native_page_text, pictures_from=ex._pictures_from, encode_png=ex._encode_png):
    suffix = "." + str(name).rsplit(".", 1)[-1].lower() if "." in str(name) else ""
    if suffix not in ex.SUPPORTED:
        raise ValueError("unsupported format")
    if pages and suffix != ".pdf":
        raise ValueError("page ranges are for PDFs only")

    kwargs = {**({"figures": True} if figures else {}), **({"pages": tuple(pages)} if pages else {})}
    converted = convert(path, **kwargs) if kwargs else convert(path)
    document = getattr(converted, "document", converted)
    count = getattr(converted, "page_count", None)
    if isinstance(count, bool) or not isinstance(count, int) or count <= 0:
        count = None
    grouped = pages_from(document)
    out = {
        "page_count": count,
        "converted_pages": [int(n) for n in (getattr(document, "pages", {}) or {})],
        # Joined here exactly as extract() joins them, so the reply stays one string per page: the native
        # server bounds a reply's JSON punctuation (20,000), and a long page can have hundreds of pieces.
        "grouped": {str(int(n)): ["\n\n".join(str(piece) for piece in pieces)] for n, pieces in grouped.items()},
        "native": None,
        "pictures": None,
    }
    if suffix == ".pdf":
        first, last = (int(pages[0]), int(pages[1])) if pages else (1, ex.PAGE_CAP)
        # extract()'s last page is min(total, last), and its total is one of these: never read past them.
        known = [count or 0, 1, len(out["converted_pages"]), *out["converted_pages"], *(int(n) for n in grouped)]
        stop = min(last, max(known))
        try:
            layer = native_text(path, list(range(first, stop + 1))) or {}
            out["native"] = {str(int(n)): str(text or "") for n, text in layer.items()}
        except Exception:
            pass
    if figures and suffix not in ex.IMAGE_SUFFIXES:
        try:
            found = pictures_from(document)
        except Exception:
            found = None
        if found is not None:
            out["pictures"] = [_picture(page, image, caption, text, encode_png)
                               for page, image, caption, text in found]
    return out


def _picture(page, image, caption, text, encode_png):
    data = None
    if image is not None:
        try:
            data = encode_png(image)
        except Exception:
            data = None
    return {"page": int(page), "png": base64.b64encode(data).decode("ascii") if data else None,
            "caption": str(caption or ""), "text": str(text or "")}
