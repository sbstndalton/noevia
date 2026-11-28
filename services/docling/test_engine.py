"""Tests for engine.py, the Docling engine calls and the raw()/follow() protocol (v2), with Docling stubbed.

The extraction policy lives in noevia-rs; here only the engine helpers and the engine's own reply shapes
are exercised. Standard library + pytest only: docling_core is stood in for by a fake module, and PIL is
used only under importorskip.
"""
import base64
import json
import os
import struct
import subprocess
import sys
import textwrap
import types

import engine
import pytest


class FakeProv:
    def __init__(self, page_no):
        self.page_no = page_no


class FakeText:
    def __init__(self, text, page):
        self.text = text
        self.prov = [FakeProv(page)]


class FakeTable:
    def __init__(self, markdown, page):
        self._markdown = markdown
        self.prov = [FakeProv(page)]

    def export_to_markdown(self, doc=None):
        return self._markdown


class FakeImage:
    def __init__(self, size=(400, 300)):
        self.size = size


class FakeDoc:
    """Iterates its items like DoclingDocument.iterate_items: (item, level) pairs."""

    def __init__(self, items, pages=None):
        self._items = items
        self.pages = pages if pages is not None else {}

    def iterate_items(self):
        return [(item, 0) for item in self._items]


@pytest.fixture
def fake_docling_core(monkeypatch):
    """_pages_from imports TableItem/TextItem from docling_core at call time; hand it the fakes."""
    core = types.ModuleType("docling_core")
    types_mod = types.ModuleType("docling_core.types")
    doc_mod = types.ModuleType("docling_core.types.doc")
    doc_mod.TableItem = FakeTable
    doc_mod.TextItem = FakeText
    core.types = types_mod
    types_mod.doc = doc_mod
    monkeypatch.setitem(sys.modules, "docling_core", core)
    monkeypatch.setitem(sys.modules, "docling_core.types", types_mod)
    monkeypatch.setitem(sys.modules, "docling_core.types.doc", doc_mod)


@pytest.fixture(autouse=True)
def clean_engine_state(monkeypatch):
    monkeypatch.setattr(engine, "_converter", None)
    monkeypatch.setattr(engine, "_figure_converter", None)
    monkeypatch.setattr(engine, "_cache", {})


class StrictDoc:
    """A stand-in for DoclingDocument, a pydantic model: setattr of an undeclared field raises.

    An earlier _convert stashed the page count on the document with setattr() and passed every test
    against a permissive stub; on the real type it raised after 454 s of conversion.
    """

    __slots__ = ("pages",)

    def __init__(self, pages):
        object.__setattr__(self, "pages", pages)

    def __setattr__(self, name, value):
        raise ValueError(f'"StrictDoc" object has no field "{name}"')


# ── ported: engine helpers ────────────────────────────────────────────────────────────────────────
def test_items_are_grouped_by_page_and_joined_in_order(fake_docling_core):
    document = FakeDoc([FakeText("first", 1), FakeText("second", 1), FakeText("later", 2)])
    pages = engine._pages_from(document)
    assert list(pages) == [1, 2]
    assert pages[1] == ["first", "second"]
    assert pages[2] == ["later"]
    out = engine.raw("/unused", "doc.pdf", convert=lambda _p: document, native_text=lambda *_: {})
    assert out["pages"] == {"1": {"length": 13, "visible": 11}, "2": {"length": 5, "visible": 5}}
    assert engine.follow({"text": 1, "chars": 100}) == {"text": "first\n\nsecond"}


def test_a_table_survives_as_markdown_so_its_structure_reaches_the_model(fake_docling_core):
    table = "| a | b |\n| --- | --- |\n| 1 | 2 |"
    pages = engine._pages_from(FakeDoc([FakeText("intro", 1), FakeTable(table, 1)]))
    assert pages[1] == ["intro", table]
    assert table in "\n\n".join(pages[1])


def test_the_converted_document_is_never_mutated(fake_docling_core):
    # Regression: _convert must not write to the document it returns, and raw must not either.
    document = StrictDoc({1: None})
    converted = engine.Converted(document, 12)
    out = engine.raw("/unused", "memo.docx", convert=lambda _p: converted,
                     pages_from=lambda _d: {1: ["body"]})
    assert out["page_count"] == 12
    assert out["pages"] == {"1": {"length": 4, "visible": 4}}


def test_conversion_is_bounded_to_page_cap_and_the_document_is_not_touched():
    seen = []
    document = StrictDoc({1: None})

    class FakeResult:
        def __init__(self):
            self.document = document
            self.input = type("In", (), {"page_count": 334})()

    class FakeConverter:
        def convert(self, path, **kwargs):
            seen.append(kwargs)
            return FakeResult()

    engine._converter = FakeConverter()
    converted = engine._convert("/unused.pdf")
    engine._convert("/unused.xlsx")
    pdf, other = seen
    assert pdf["page_range"] == other["page_range"] == (1, engine.PAGE_CAP)
    assert converted.document is document
    assert converted.page_count == 334


def test_non_pdf_inputs_get_docling_admission_limits_and_pdfs_keep_theirs():
    seen = {}

    class FakeConverter:
        def convert(self, path, **kwargs):
            seen[path] = kwargs
            return type("R", (), {"document": StrictDoc({}), "input": None})()

    engine._converter = FakeConverter()
    for name in ["a.pdf", "A.PDF", "a.xlsx", "a.html", "a.png", "a.tiff"]:
        engine._convert("/x/" + name)
    for name in ["a.pdf", "A.PDF"]:
        assert "max_num_pages" not in seen["/x/" + name]
    for name in ["a.xlsx", "a.html", "a.png", "a.tiff"]:
        assert seen["/x/" + name]["max_num_pages"] == engine.NON_PDF_MAX_PAGES
    assert all(call["max_file_size"] == engine.FILE_SIZE_CAP for call in seen.values())
    assert engine.NON_PDF_MAX_PAGES > engine.PAGE_CAP


def test_a_ranged_conversion_passes_the_range_and_the_larger_file_cap():
    seen = []

    class FakeConverter:
        def convert(self, path, **kwargs):
            seen.append(kwargs)
            return type("R", (), {"document": StrictDoc({}), "input": type("In", (), {"page_count": 900})()})()

    engine._converter = FakeConverter()
    converted = engine._convert("/x/big.pdf", pages=(301, 325))
    assert seen == [{"page_range": (301, 325), "max_file_size": engine.RANGED_FILE_SIZE_CAP}]
    assert converted.page_count == 900
    assert engine.RANGED_FILE_SIZE_CAP > engine.FILE_SIZE_CAP


def test_an_unreadable_file_yields_no_native_text():
    assert engine._native_page_text("/does/not/exist.pdf", [1]) == {}


def test_encode_png_downscales_and_skips_tiny_images():
    pil = pytest.importorskip("PIL.Image")
    big = pil.new("RGB", (3000, 1500), (200, 10, 10))
    data = engine._encode_png(big)
    import io
    again = pil.open(io.BytesIO(data))
    assert again.format == "PNG" and max(again.size) == engine.FIGURE_MAX_SIDE
    assert engine._encode_png(pil.new("RGB", (20, 400))) is None


def test_encode_png_skips_tiny_images_without_pil():
    assert engine._encode_png(FakeImage((20, 400))) is None
    assert engine._encode_png(FakeImage((400, 20))) is None


# ── raw() ─────────────────────────────────────────────────────────────────────────────────────────
def make_doc(pages=None):
    return type("Doc", (), {"pages": {n: None for n in (pages or [1])}})()


def run_raw(grouped=None, name="doc.pdf", count=None, doc_pages=None, **kwargs):
    document = make_doc(doc_pages)
    seen = {}

    def convert(path, **kw):
        seen["kwargs"] = kw
        return engine.Converted(document, count)

    kwargs.setdefault("native_text", lambda *_: {})
    out = engine.raw("/unused", name, convert=convert, pages_from=lambda _d: grouped or {}, **kwargs)
    return out, seen


def test_raw_refuses_unsupported_suffixes_by_name():
    for name in ["archive.zip", "firmware.bin", "noextension", "notes.md"]:
        with pytest.raises(ValueError, match="^unsupported format$"):
            run_raw(name=name)


def test_raw_page_ranges_are_for_pdfs_only():
    with pytest.raises(ValueError, match="^page ranges are for PDFs only$"):
        run_raw(name="sheet.xlsx", pages=(1, 2))


def test_raw_reply_has_exactly_the_documented_keys():
    out, _ = run_raw({1: ["a"]})
    assert set(out) == {"page_count", "converted_pages", "grouped_last", "pages", "native", "pictures"}
    json.dumps(out)


def test_raw_pages_are_sizes_of_the_joined_text_filtered_to_the_default_range():
    grouped = {1: ["a", "b c"], engine.PAGE_CAP: ["last"], engine.PAGE_CAP + 5: ["beyond"]}
    out, seen = run_raw(grouped)
    assert out["pages"] == {"1": {"length": 6, "visible": 3}, str(engine.PAGE_CAP): {"length": 4, "visible": 4}}
    assert out["grouped_last"] == engine.PAGE_CAP + 5, "the highest page of the unfiltered grouping"
    assert seen["kwargs"] == {}
    assert "a" not in json.dumps(out["pages"]), "no page text travels in the raw reply"


def test_raw_pages_hold_only_the_asked_range_and_pass_it_to_convert():
    grouped = {n: [f"p{n}"] for n in range(20, 40)}
    out, seen = run_raw(grouped, pages=[26, 30], doc_pages=range(26, 31))
    assert seen["kwargs"] == {"pages": (26, 30)}
    assert sorted(int(n) for n in out["pages"]) == [26, 27, 28, 29, 30]
    assert out["grouped_last"] == 39
    assert out["converted_pages"] == [26, 27, 28, 29, 30]
    with pytest.raises(ValueError):
        engine.follow({"text": 31, "chars": 1})


def test_raw_visible_counts_non_whitespace_by_str_isspace():
    text = " a\u00a0b\u3000\u001c\tc\r\n"
    out, _ = run_raw({1: [text]})
    assert out["pages"]["1"] == {"length": len(text), "visible": 3}


def test_raw_pages_empty_when_nothing_was_grouped():
    out, _ = run_raw({})
    assert out["pages"] == {} and out["grouped_last"] is None


def test_raw_page_count_is_none_for_absent_bool_or_non_positive_counts():
    for bogus in [None, True, False, 0, -5, "many"]:
        out, _ = run_raw({1: ["a"]}, count=bogus)
        assert out["page_count"] is None, bogus
    out, _ = run_raw({1: ["a"]}, count=334)
    assert out["page_count"] == 334


def test_raw_accepts_a_bare_document_without_a_page_count():
    document = make_doc([1, 2])
    out = engine.raw("/unused", "memo.docx", convert=lambda _p: document, pages_from=lambda _d: {1: ["x"]})
    assert out["page_count"] is None and out["converted_pages"] == [1, 2]


def test_raw_native_text_is_for_pdfs_only():
    def forbidden(_p, _n):
        raise AssertionError("pdfium must not be asked about a DOCX")
    out, _ = run_raw({1: ["a"]}, name="memo.docx", native_text=forbidden)
    assert out["native"] is None


def test_raw_native_text_covers_first_to_stop_and_stringifies():
    calls = []

    def native(path, numbers):
        calls.append((path, numbers))
        return {1: "one", 2: None, 3: "three"}

    out, _ = run_raw({1: ["a"]}, count=3, doc_pages=[1, 2, 3], native_text=native)
    assert calls == [("/unused", [1, 2, 3])]
    assert out["native"] == {"1": {"length": 3, "visible": 3}, "2": {"length": 0, "visible": 0},
                             "3": {"length": 5, "visible": 5}}
    assert engine.follow({"native": 3, "from": 0, "chars": 100}) == {"text": "three", "whole": True}


def test_raw_native_text_never_reads_past_the_range_or_the_known_total():
    calls = []
    run_raw({1: ["a"]}, count=500, pages=(10, 12), doc_pages=[10, 11, 12],
            native_text=lambda p, n: calls.append(n) or {})
    run_raw({1: ["a"]}, count=2, doc_pages=[1, 2], native_text=lambda p, n: calls.append(n) or {})
    run_raw({}, count=None, doc_pages=[1], native_text=lambda p, n: calls.append(n) or {})
    assert calls == [[10, 11, 12], [1, 2], [1]]


def test_raw_native_is_none_when_native_text_raises_and_the_rest_survives():
    def broken(_p, _n):
        raise RuntimeError("pdfium exploded")
    out, _ = run_raw({1: ["a"]}, native_text=broken)
    assert out["native"] is None
    assert out["pages"] == {"1": {"length": 1, "visible": 1}}
    with pytest.raises(ValueError):
        engine.follow({"native": 1, "from": 0, "chars": 1})


def test_raw_pictures_are_none_without_figures_and_for_image_inputs():
    def forbidden(_d):
        raise AssertionError("pictures_from must not be asked")
    out, _ = run_raw({1: ["a"]}, pictures_from=forbidden)
    assert out["pictures"] is None
    for name in ["photo.png", "scan.JPG", "x.tiff", "y.bmp"]:
        out, _ = run_raw({1: ["a"]}, name=name, figures=True, pictures_from=forbidden)
        assert out["pictures"] is None, name


def test_raw_pictures_are_none_when_pictures_from_raises():
    def broken(_d):
        raise RuntimeError("no pictures for you")
    out, seen = run_raw({1: ["a"]}, figures=True, pictures_from=broken)
    assert out["pictures"] is None
    assert seen["kwargs"] == {"figures": True}
    with pytest.raises(ValueError):
        engine.follow({"picture": 0})


def test_raw_pictures_is_a_count_and_picture_entries_carry_no_image_bytes():
    found = [(2, FakeImage(), "Figure 1", "apples 40%"), (3, None, None, None)]
    out, _ = run_raw({1: ["a"]}, figures=True, pictures_from=lambda _d: found)
    assert out["pictures"] == 2
    assert engine.follow({"picture": 0}) == {"page": 2, "image": True, "caption": "Figure 1", "text": "apples 40%"}
    assert engine.follow({"picture": 1}) == {"page": 3, "image": False, "caption": "", "text": ""}
    assert "PNG" not in json.dumps(out)


def test_picture_caption_and_text_come_back_stripped_and_cut():
    found = [(1, FakeImage(), "  " + "c" * 1000 + "  ", "\n" + "t " * 5000), (1, FakeImage(), " \t ", None)]
    run_raw({1: ["a"]}, figures=True, pictures_from=lambda _d: found)
    first = engine.follow({"picture": 0})
    assert first["caption"] == "c" * 300
    assert first["text"] == ("t " * 5000).strip()[:4000] and len(first["text"]) == 4000
    assert engine.follow({"picture": 1}) == {"page": 1, "image": True, "caption": "", "text": ""}


# ── follow() ──────────────────────────────────────────────────────────────────────────────────────
def test_follow_text_slices_the_joined_page_text_by_characters():
    run_raw({1: ["äb😀", "cd"], 2: []})
    assert engine.follow({"text": 1, "chars": 3}) == {"text": "äb😀"}
    assert engine.follow({"text": 1, "chars": 0}) == {"text": ""}
    assert engine.follow({"text": 1, "chars": 99}) == {"text": "äb😀\n\ncd"}
    assert engine.follow({"text": 2, "chars": 5}) == {"text": ""}


def test_follow_text_rejects_bad_pages_and_counts():
    run_raw({1: ["abc"]})
    for bad in [{"text": 2, "chars": 1}, {"text": 1, "chars": -1}, {"text": True, "chars": 1},
                {"text": 1, "chars": "1"}, {"text": 1}, {"text": 1, "chars": 1, "x": 1}, {"chars": 1}]:
        with pytest.raises(ValueError):
            engine.follow(bad)


def test_follow_native_is_a_raw_slice_of_the_layer_and_says_when_it_reaches_the_end():
    run_raw({1: ["a"]}, count=2, doc_pages=[1, 2], native_text=lambda p, n: {1: "  ab \n cd  ", 2: ""})
    assert engine.follow({"native": 1, "from": 0, "chars": 3}) == {"text": "  a", "whole": False}
    assert engine.follow({"native": 1, "from": 3, "chars": 5}) == {"text": "b \n c", "whole": False}
    assert engine.follow({"native": 1, "from": 8, "chars": 3}) == {"text": "d  ", "whole": True}
    assert engine.follow({"native": 1, "from": 0, "chars": 11}) == {"text": "  ab \n cd  ", "whole": True}
    assert engine.follow({"native": 1, "from": 20, "chars": 3}) == {"text": "", "whole": True}
    assert engine.follow({"native": 2, "from": 0, "chars": 4}) == {"text": "", "whole": True}
    for bad in [{"native": 1, "from": -1, "chars": 1}, {"native": 1, "from": 0, "chars": -1},
                {"native": 1, "from": True, "chars": 1}, {"native": 3, "from": 0, "chars": 1},
                {"native": 1, "visible": 1}, {"native": 1, "from": 0}]:
        with pytest.raises(ValueError):
            engine.follow(bad)


def test_raw_native_reports_length_and_visible_characters():
    out, _ = run_raw({1: ["a"]}, native_text=lambda p, n: {1: "  ab \n cd  "})
    assert out["native"] == {"1": {"length": 11, "visible": 4}}


def test_follow_native_slice_is_at_most_the_asked_chunk():
    run_raw({1: ["a"]}, native_text=lambda p, n: {1: " " * 1_000_000})
    reply = engine.follow({"native": 1, "from": 10, "chars": 262_144})
    assert len(reply["text"]) == 262_144 and reply["whole"] is False


def test_follow_native_without_a_layer_raises():
    run_raw({1: ["a"]}, name="memo.docx")
    with pytest.raises(ValueError):
        engine.follow({"native": 1, "from": 0, "chars": 1})


def test_a_large_page_is_never_sent_whole():
    run_raw({1: ["x" * 1_000_000]})
    assert len(engine.follow({"text": 1, "chars": 200_001})["text"]) == 200_001


def with_pictures(images, encode=None):
    found = [(1, image, "", "") for image in images]
    encode = encode or (lambda image: b"\x89PNG " + str(image.size).encode())
    return run_raw({1: ["a"]}, figures=True, pictures_from=lambda _d: found, encode_png=encode)


def test_png_returns_base64_from_the_injected_encoder():
    with_pictures([FakeImage((400, 300)), FakeImage((500, 100))])
    reply = engine.follow({"png": 1})
    assert set(reply) == {"png"}
    assert base64.b64decode(reply["png"]) == b"\x89PNG (500, 100)"
    assert base64.b64decode(engine.follow({"png": 0})["png"]) == b"\x89PNG (400, 300)"


def test_png_is_none_when_the_encoder_returns_none_or_raises():
    with_pictures([FakeImage()], encode=lambda _i: None)
    assert engine.follow({"png": 0}) == {"png": None}

    def broken(_i):
        raise RuntimeError("encode failed")
    with_pictures([FakeImage()], encode=broken)
    assert engine.follow({"png": 0}) == {"png": None}
    with_pictures([FakeImage()], encode=lambda _i: b"")
    assert engine.follow({"png": 0}) == {"png": None}


def test_png_rejects_out_of_range_non_int_and_imageless_pictures():
    with_pictures([FakeImage(), None])
    for bad in [-1, 2, 99, "0", 0.0, 1.5, True, [0], {}]:
        with pytest.raises(ValueError):
            engine.follow({"png": bad})
    with pytest.raises(ValueError):
        engine.follow({"png": 1})  # in range, but no image was kept
    assert engine.follow({"png": 0})["png"] is not None


def test_follow_with_nothing_converted_raises():
    with pytest.raises(Exception):
        engine.follow({"png": 0})
    with pytest.raises(Exception):
        engine.follow({"text": 1, "chars": 1})


def test_follow_rejects_unknown_or_malformed_requests():
    run_raw({1: ["a"]})
    for bad in [None, [], "text", {}, {"unknown": 1}, {"release": False}, {"release": 1}, {"picture": None}]:
        with pytest.raises(ValueError):
            engine.follow(bad)


def test_release_drops_the_cache():
    with_pictures([FakeImage()])
    assert engine.follow({"png": 0})["png"] is not None
    assert engine.follow({"release": True}) is None
    with pytest.raises(Exception):
        engine.follow({"png": 0})
    with pytest.raises(Exception):
        engine.follow({"text": 1, "chars": 1})


def test_a_new_raw_call_replaces_the_previous_cache():
    with_pictures([FakeImage((111, 111)), FakeImage((222, 222))])
    with_pictures([FakeImage((333, 333))])
    assert base64.b64decode(engine.follow({"png": 0})["png"]) == b"\x89PNG (333, 333)"
    with pytest.raises(ValueError):
        engine.follow({"png": 1})
    # a conversion without figures drops them too
    run_raw({1: ["a"]})
    with pytest.raises(ValueError):
        engine.follow({"png": 0})


# ── isolated_worker.py: requests without a path go to follow() ─────────────────────────────────────────
WORKER = os.path.join(os.path.dirname(os.path.abspath(__file__)), "isolated_worker.py")

FAKE_MODULE = textwrap.dedent('''
    def raw(path, name, **extra):
        return {"path": path, "name": name, "extra": {k: list(v) if isinstance(v, tuple) else v for k, v in extra.items()}}

    def follow(request):
        if request == {"release": True}:
            return None
        if request != {"png": 0}:
            raise ValueError("no such picture")
        return {"png": "UE5H"}
''')

NO_FOLLOW_MODULE = "def raw(path, name, **extra):\n    return {'name': name}\n"


class Framed:
    """Reads 4-byte big-endian length + JSON frames from a child's stdout, every read bounded."""

    def __init__(self, proc, timeout=20):
        import selectors
        self.proc, self.timeout, self.buffer = proc, timeout, b""
        self.selector = selectors.DefaultSelector()
        self.selector.register(proc.stdout, selectors.EVENT_READ)

    def _fill(self, n):
        import time
        deadline = time.monotonic() + self.timeout
        while len(self.buffer) < n:
            left = deadline - time.monotonic()
            if left <= 0 or not self.selector.select(left):
                raise AssertionError(f"timed out waiting for {n} bytes (have {len(self.buffer)})")
            chunk = os.read(self.proc.stdout.fileno(), 65536)
            if not chunk:
                raise AssertionError("child closed its reply pipe")
            self.buffer += chunk

    def frame(self):
        self._fill(4)
        (length,) = struct.unpack(">I", self.buffer[:4])
        self._fill(4 + length)
        body, self.buffer = self.buffer[4:4 + length], self.buffer[4 + length:]
        return json.loads(body)

    def request(self, payload):
        self.proc.stdin.write(json.dumps(payload).encode() + b"\n")
        self.proc.stdin.flush()
        return self.frame()


def spawn_worker(directory, source, target="mod:raw"):
    (directory / "mod.py").write_text(source)
    with open(WORKER, "rb") as src:
        (directory / "isolated_worker.py").write_bytes(src.read())
    return subprocess.Popen([sys.executable, "isolated_worker.py", "--stdout-replies", target],
                            cwd=str(directory), stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                            stderr=subprocess.DEVNULL, env={**os.environ, "PYTHONDONTWRITEBYTECODE": "1"})


def test_worker_answers_raw_and_follow_requests_with_framed_replies(tmp_path):
    proc = spawn_worker(tmp_path, FAKE_MODULE)
    try:
        frames = Framed(proc)
        assert frames.frame() == {"ready": True}
        assert frames.request({"path": "/p.pdf", "name": "p.pdf", "pages": [2, 3], "figures": True}) == {
            "ok": {"path": "/p.pdf", "name": "p.pdf", "extra": {"figures": True, "pages": [2, 3]}}}
        assert frames.request({"png": 0}) == {"ok": {"png": "UE5H"}}
        assert frames.request({"png": 7}) == {"error": True}
        assert frames.request({"release": True}) == {"ok": None}
        assert frames.request([1]) == {"error": True}
        # still alive after the error
        assert frames.request({"path": "/q", "name": "q.pdf"}) == {"ok": {"path": "/q", "name": "q.pdf", "extra": {}}}
    finally:
        proc.kill()
        proc.wait(timeout=10)
        proc.stdin.close()
        proc.stdout.close()


def test_worker_without_a_follow_function_answers_error_to_follow_requests(tmp_path):
    proc = spawn_worker(tmp_path, NO_FOLLOW_MODULE)
    try:
        frames = Framed(proc)
        assert frames.frame() == {"ready": True}
        assert frames.request({"png": 0}) == {"error": True}
        assert frames.request({"release": True}) == {"error": True}
        assert frames.request({"path": "/q", "name": "q.pdf"}) == {"ok": {"name": "q.pdf"}}
    finally:
        proc.kill()
        proc.wait(timeout=10)
        proc.stdin.close()
        proc.stdout.close()
