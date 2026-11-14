"""The native fixture writer equals synthetic_pdfs.py byte for byte (noevia-rs docling-service
`synthetic`, reached as `noevia-docling synthetic-pdf(s)`), so the Python generator can go once
the image and these tests read the binary. Runs when NOEVIA_DOCLING_BIN names the binary;
NOEVIA_DOCLING_BIN_REQUIRED=1 makes a missing binary a failure instead of a skip.
"""
import os
import subprocess

import pytest

import synthetic_pdfs

BIN = os.environ.get("NOEVIA_DOCLING_BIN", "")

pytestmark = pytest.mark.skipif(
    not BIN and os.environ.get("NOEVIA_DOCLING_BIN_REQUIRED") != "1",
    reason="NOEVIA_DOCLING_BIN unset",
)


def native(*args):
    assert BIN, "NOEVIA_DOCLING_BIN_REQUIRED=1 but NOEVIA_DOCLING_BIN is unset"
    return subprocess.run([BIN, *args], capture_output=True, timeout=30, check=False)


def test_default_set_equals_running_the_module(tmp_path):
    assert native("synthetic-pdfs", str(tmp_path)).returncode == 0
    expected = {
        "synthetic-picture-text.pdf": [("picture-text", synthetic_pdfs.page_lines())],
        "synthetic-text.pdf": [("text", synthetic_pdfs.page_lines())],
        "synthetic-blank.pdf": [("blank", [])],
    }
    assert sorted(p.name for p in tmp_path.iterdir()) == sorted(expected)
    for name, pages in expected.items():
        assert (tmp_path / name).read_bytes() == synthetic_pdfs.build(pages), name


# Every page shape test_extract.py builds, as page specs.
SHAPES = [
    (["picture-text"], [("picture-text", synthetic_pdfs.page_lines())]),
    (["text"], [("text", synthetic_pdfs.page_lines())]),
    (["blank"], [("blank", [])]),
    (["picture"], [("picture", [])]),
    (["picture-text=Page 3 of 9"], [("picture-text", ["Page 3 of 9"])]),
    (["text", "picture-text:20", "blank"],
     [("text", synthetic_pdfs.page_lines()), ("picture-text", synthetic_pdfs.page_lines(start=20)), ("blank", [])]),
    (["text", "blank"], [("text", synthetic_pdfs.page_lines()), ("blank", [])]),
    (["text:3:2", "text=a\\b(c)d"], [("text", synthetic_pdfs.page_lines(2, 3)), ("text", ["a\\b(c)d"])]),
]


@pytest.mark.parametrize("specs,pages", SHAPES)
def test_documents_equal_the_module(tmp_path, specs, pages):
    out = tmp_path / "doc.pdf"
    assert native("synthetic-pdf", str(out), *specs).returncode == 0
    assert out.read_bytes() == synthetic_pdfs.build(pages)


def test_bad_spec_and_non_latin1_are_refused(tmp_path):
    out = tmp_path / "doc.pdf"
    assert native("synthetic-pdf", str(out), "text:x").returncode == 2
    assert native("synthetic-pdf", str(out), "text=—").returncode == 1
    with pytest.raises(UnicodeEncodeError):
        synthetic_pdfs.build([("text", ["—"])])
