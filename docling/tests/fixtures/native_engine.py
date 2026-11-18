"""CI-only fixed fake engine behind engine.py's raw protocol (v2); actual HTTP and worker modules are unchanged."""
import os
import socket
from fake_converter import extract as fake

SUPPORTED = {".bmp", ".csv", ".docx", ".epub", ".htm", ".html", ".jpeg", ".jpg",
             ".odp", ".ods", ".odt", ".pdf", ".png", ".pptx", ".tif", ".tiff", ".xlsx"}

# The last conversion's page texts, for follow().
_texts = {}


def raw(path, name, figures=False, pages=None):
    # Fixed synthetic instrumentation proves conversion started before a disconnect.
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as notice:
        notice.sendto(b"started", ("127.0.0.1", 18931))
    result = fake(path, name)
    # The native policy answers pages only, so the worker's PID travels in the one page's text.
    _texts.clear()
    _texts.update({p["number"]: f'{p["text"]} pid={os.getpid()}' for p in result["pages"]})
    return {"page_count": result["total"], "converted_pages": [], "grouped_last": None,
            "pages": {str(n): {"length": len(text), "visible": sum(1 for c in text if not c.isspace())}
                      for n, text in _texts.items()},
            "native": None, "pictures": None}


def follow(request):
    if request == {"release": True}:
        _texts.clear()
        return None
    if set(request) == {"text", "chars"} and request["text"] in _texts and type(request["chars"]) is int:
        return {"text": _texts[request["text"]][:request["chars"]]}
    raise ValueError("no such request")
