"""The Docling engine, and nothing else, for the native server (noevia-rs bins/noevia-docling).

noevia-rs crates/docling-extract applies the extraction policy (page statuses, text caps, the #700
native-text fallback, the #1726 OCR marks and figure caps); this module only runs the engine calls and
answers with what they produced. It is the target of isolated_worker.py:

    python isolated_worker.py --stdout-replies engine:raw

Two kinds of request (shapes in noevia-rs crates/docling-extract/src/raw.rs):
  * `raw(path, name, figures, pages)`: one conversion. Reply {"page_count", "converted_pages",
    "grouped" (the range's pages only), "grouped_last", "native" (PDFs: the text layer of the range),
    "pictures" (page, whether an image was kept, caption, text; no image bytes)}.
  * `picture(index)`: the PNG of one picture of the last conversion, {"png": base64 | null};
    `picture(None)` drops the last conversion's pictures. The native server asks only for the
    pictures its figure caps still allow, one per reply, so no reply carries more than one image.

Everything that touches Docling's API lives in `_convert`, `_pages_from` and `_pictures_from`.
"""

import base64
import io
import os
from collections import namedtuple

# What `_convert` hands back. A plain tuple rather than an attribute stashed on the document:
# DoclingDocument is a pydantic model with strict fields, so setattr raises, and only AFTER the
# conversion has been paid for.
Converted = namedtuple("Converted", "document page_count")

# Pages converted when no range is asked for. Without `page_range` Docling converts every page: a
# 334-page PDF was OOM-killed (exit 137) against a 4 GB limit after 520 s.
PAGE_CAP = 300
# Docling's own admission limits (#854), passed to convert(). The server refuses bodies over 25 MB
# already, so FILE_SIZE_CAP is defence in depth. The page limit applies to non-PDF inputs only:
# Docling counts sheets, slides and frames as pages there and rejects a document over it outright.
FILE_SIZE_CAP = 25 * 1024 * 1024
NON_PDF_MAX_PAGES = 1000
# #1864: a page-range conversion of a PDF may come from a larger file (the native server's ranged cap,
# same variable, same default).
RANGED_FILE_SIZE_CAP = 96 * 1024 * 1024


def _env_int(name, default):
    try:
        value = int(os.environ.get(name, ""))
    except ValueError:
        return default
    return value if value > 0 else default


RANGED_FILE_SIZE_CAP = _env_int("DOCLING_RANGED_MAX_BYTES", RANGED_FILE_SIZE_CAP)

# The formats the native server sends. Anything else is refused by name (the policy refuses it too).
SUPPORTED = {
    ".pdf", ".docx", ".pptx", ".xlsx", ".odt", ".odp", ".ods",
    ".html", ".htm", ".epub", ".csv", ".png", ".jpg", ".jpeg", ".tiff", ".tif", ".bmp",
}
# An image input is itself the image: it has no figures.
IMAGE_SUFFIXES = {".png", ".jpg", ".jpeg", ".tiff", ".tif", ".bmp"}

# #1726: a figure is a PNG at most FIGURE_MAX_SIDE pixels on its longer side; smaller than
# FIGURE_MIN_SIDE on either side (bullets, rules, logos) is not encoded. FIGURE_IMAGES_SCALE is
# Docling's render scale for PDF crops (1.0 = 72 dpi).
FIGURE_MAX_SIDE = 1024
FIGURE_MIN_SIDE = 64
FIGURE_IMAGES_SCALE = 2.0

_converter = None
_figure_converter = None
# The last conversion's pictures (PIL images) and the encoder they go through, for picture().
_pictures = []
_encoder = None


def _build_converter(figures=False):
    """One converter, reused. Construction loads the layout and table models.

    The figures variant also renders each picture's crop (generate_picture_images); it is a second
    converter, built the first time figures are asked for.
    """
    from docling.datamodel.base_models import InputFormat
    from docling.datamodel.pipeline_options import PdfPipelineOptions, TesseractCliOcrOptions
    from docling.document_converter import DocumentConverter, PdfFormatOption

    options = PdfPipelineOptions()
    options.do_ocr = True
    options.do_table_structure = True
    options.table_structure_options.do_cell_matching = True
    # Tesseract, not EasyOCR (~13 s/page on CPU). Languages match noevia-ocr.
    options.ocr_options = TesseractCliOcrOptions(lang=["eng", "deu"])
    if figures:
        options.generate_picture_images = True
        options.images_scale = FIGURE_IMAGES_SCALE
    # Charts are deliberately not enabled: chart extraction loads a separate vision model.
    return DocumentConverter(format_options={InputFormat.PDF: PdfFormatOption(pipeline_options=options)})


def _convert(path, figures=False, pages=None):
    """Convert, bounded to PAGE_CAP pages (or the asked range) of actual work; the input's own page
    count is reported so the policy's `truncatedPages` stays honest."""
    global _converter, _figure_converter
    if figures:
        if _figure_converter is None:
            _figure_converter = _build_converter(figures=True)
        converter = _figure_converter
    else:
        if _converter is None:
            _converter = _build_converter()
        converter = _converter
    limits = {"max_file_size": RANGED_FILE_SIZE_CAP if pages else FILE_SIZE_CAP}
    if not str(path).lower().endswith(".pdf"):
        limits["max_num_pages"] = NON_PDF_MAX_PAGES
    result = converter.convert(path, page_range=tuple(pages) if pages else (1, PAGE_CAP), **limits)
    source_pages = getattr(getattr(result, "input", None), "page_count", None)
    if not isinstance(source_pages, bool) and isinstance(source_pages, int) and source_pages > 0:
        return Converted(result.document, source_pages)
    return Converted(result.document, None)


def _pages_from(document):
    """The converted document's items as per-page pieces, in Docling's reading order; tables as
    Markdown so their structure survives into the chunker."""
    from docling_core.types.doc import TableItem, TextItem

    pages = {}
    for item, _level in document.iterate_items():
        page_no = None
        prov = getattr(item, "prov", None)
        if prov:
            page_no = getattr(prov[0], "page_no", None)
        if page_no is None:
            page_no = 1
        if isinstance(item, TableItem):
            piece = item.export_to_markdown(doc=document)
        elif isinstance(item, TextItem):
            piece = item.text
        else:
            continue
        if piece and piece.strip():
            pages.setdefault(int(page_no), []).append(piece.strip())
    return pages


def _pictures_from(document):
    """(page, image, caption, text) for each picture Docling found, in document order (#1726)."""
    out = []
    for picture in getattr(document, "pictures", None) or []:
        prov = getattr(picture, "prov", None)
        page_no = getattr(prov[0], "page_no", None) if prov else None
        try:
            image = picture.get_image(document)
        except Exception:
            image = None
        try:
            caption = picture.caption_text(document) or ""
        except Exception:
            caption = ""
        words = []
        for ref in getattr(picture, "children", None) or []:
            try:
                item = ref.resolve(document)
            except Exception:
                continue
            text = getattr(item, "text", None)
            if isinstance(text, str) and text.strip():
                words.append(text.strip())
        out.append((int(page_no) if page_no else 1, image, caption, "\n".join(words)))
    return out


def _encode_png(image):
    """A PIL image as PNG bytes, at most FIGURE_MAX_SIDE on its longer side; None when too small."""
    width, height = getattr(image, "size", (0, 0))
    if width < FIGURE_MIN_SIDE or height < FIGURE_MIN_SIDE:
        return None
    if image.mode not in ("RGB", "RGBA", "L"):
        image = image.convert("RGB")
    image = image.copy()
    image.thumbnail((FIGURE_MAX_SIDE, FIGURE_MAX_SIDE))
    buffer = io.BytesIO()
    image.save(buffer, format="PNG", optimize=True)
    return buffer.getvalue()


def _native_page_text(path, numbers):
    """The PDF's own text layer for the given 1-based pages, via pypdfium2 (text layer only: no
    layout, no OCR). Any failure returns what was read so far."""
    import pypdfium2 as pdfium

    texts = {}
    try:
        document = pdfium.PdfDocument(path)
    except Exception:
        return texts
    try:
        count = len(document)
        for number in numbers:
            if not 1 <= number <= count:
                continue
            try:
                page = document[number - 1]
                textpage = page.get_textpage()
                try:
                    texts[number] = textpage.get_text_range()
                finally:
                    textpage.close()
                    page.close()
            except Exception:
                continue
    finally:
        document.close()
    return texts


def raw(path, name, figures=False, pages=None, convert=_convert, pages_from=_pages_from,
        native_text=_native_page_text, pictures_from=_pictures_from, encode_png=_encode_png):
    """One conversion's engine results. The engine calls are injectable for tests."""
    global _pictures, _encoder
    _pictures, _encoder = [], None
    suffix = "." + str(name).rsplit(".", 1)[-1].lower() if "." in str(name) else ""
    if suffix not in SUPPORTED:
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
    first, last = (int(pages[0]), int(pages[1])) if pages else (1, PAGE_CAP)
    converted_pages = [int(n) for n in (getattr(document, "pages", {}) or {})]
    out = {
        "page_count": count,
        "converted_pages": converted_pages,
        # Only the range's pages are read by the policy, joined as one string per page; the highest page
        # still counts for a document that reports no page count.
        "grouped": {str(int(n)): ["\n\n".join(str(piece) for piece in pieces)]
                    for n, pieces in grouped.items() if first <= int(n) <= last},
        "grouped_last": max((int(n) for n in grouped), default=None),
        "native": None,
        "pictures": None,
    }
    if suffix == ".pdf":
        # The policy's last page is min(total, last), and its total is one of these: never read past them.
        known = [count or 0, 1, len(converted_pages), *converted_pages, *(int(n) for n in grouped)]
        stop = min(last, max(known))
        try:
            layer = native_text(path, list(range(first, stop + 1))) or {}
            out["native"] = {str(int(n)): str(text or "") for n, text in layer.items()}
        except Exception:
            pass
    if figures and suffix not in IMAGE_SUFFIXES:
        try:
            found = pictures_from(document)
        except Exception:
            found = None
        if found is not None:
            _pictures, _encoder = [image for _page, image, _caption, _text in found], encode_png
            out["pictures"] = [{"page": int(page), "image": image is not None,
                                "caption": str(caption or ""), "text": str(text or "")}
                               for page, image, caption, text in found]
    return out


def picture(index):
    """The PNG of picture `index` of the last conversion ({"png": base64 | null}); None drops them."""
    global _pictures, _encoder
    if index is None:
        _pictures, _encoder = [], None
        return None
    if type(index) is not int or not 0 <= index < len(_pictures) or _pictures[index] is None:
        raise ValueError("no such picture")
    try:
        data = _encoder(_pictures[index])
    except Exception:
        data = None
    return {"png": base64.b64encode(data).decode("ascii") if data else None}
