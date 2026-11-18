"""CI-only fixed fake engine behind engine.py's raw protocol; actual HTTP and worker modules are unchanged."""
import os
import socket
from fake_converter import extract as fake

SUPPORTED = {".bmp", ".csv", ".docx", ".epub", ".htm", ".html", ".jpeg", ".jpg",
             ".odp", ".ods", ".odt", ".pdf", ".png", ".pptx", ".tif", ".tiff", ".xlsx"}


def raw(path, name, figures=False, pages=None):
    # Fixed synthetic instrumentation proves conversion started before a disconnect.
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as notice:
        notice.sendto(b"started", ("127.0.0.1", 18931))
    result = fake(path, name)
    # The native policy answers pages only, so the worker's PID travels in the one page's text.
    return {"page_count": result["total"], "converted_pages": [],
            "grouped": {str(p["number"]): [f'{p["text"]} pid={os.getpid()}'] for p in result["pages"]},
            "grouped_last": None, "native": None, "pictures": None}


def picture(index):
    if index is not None:
        raise ValueError("no pictures")
