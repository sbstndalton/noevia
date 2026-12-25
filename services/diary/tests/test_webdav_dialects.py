"""The corpus WebDAV client against two server dialects (track S1, sbstndalton/noevia#2751).

A synthetic in-memory WebDAV server plays either the user home at /remote.php/dav/files/<user>/
(If-None-Match: * on PUT answers 412 when something exists) or a personal space at
/dav/spaces/<storage>$<space>/, whose WebDAV layer ignores If-None-Match on PUT (a create-only PUT
overwrites, 204), writes hrefs as an escaped URL path ('$' raw, '!' as %21, '&' as &amp;) and
property values with raw quotes, and answers MKCOL 405/409 like the other. Synthetic names only.
"""
from __future__ import annotations

from urllib.parse import quote, unquote, urlparse

import httpx

from agent.webdav import WebDAVCorpusBackend

SPACE = "1284d238-aa92-42ce-bdc4-0b0000009157$4c510ada-c86b-4815-8820-42cdf82c3d51"
FILES_HOME = "/remote.php/dav/files/qa-user/"
SPACE_HOME = f"/dav/spaces/{SPACE}/"


class Dav:
    def __init__(self, home: str, spaces: bool):
        self.home, self.spaces = home, spaces
        self.files: dict[str, tuple[bytes, int]] = {}
        self.dirs: set[str] = {""}
        self.next = 0
        self.seen: list[tuple[str, str]] = []
        self.processing: set[str] = set()
        self.too_early: dict[str, int] = {}  # GETs of a key still to be answered 425
        self.put_answers: list[int] = []
        self.on_put_answer = None

    def etag(self, n: int) -> str:
        return f'"qa{n:04d}"'

    def href(self, key: str, is_dir: bool) -> str:
        safe = "/$&+,:;=@" if self.spaces else "/"
        h = quote(self.home + key, safe=safe) + ("/" if is_dir and key else "")
        return h.replace("&", "&amp;")

    def block(self, key: str, is_dir: bool, status: str = "200 OK") -> str:
        etag = self.etag(self.files[key][1]) if not is_dir else '"qa-dir"'
        value = etag if self.spaces else etag.replace('"', "&quot;")
        rt = "<d:collection/>" if is_dir else ""
        return (f"<d:response><d:href>{self.href(key, is_dir)}</d:href><d:propstat><d:prop>"
                f"<d:getetag>{value}</d:getetag><d:resourcetype>{rt}</d:resourcetype>"
                "<d:getlastmodified>Sat, 14 Nov 2026 12:00:00 GMT</d:getlastmodified>"
                f"</d:prop><d:status>HTTP/1.1 {status}</d:status></d:propstat></d:response>")

    def __call__(self, request: httpx.Request) -> httpx.Response:
        path = request.url.raw_path.decode().split("?", 1)[0]
        self.seen.append((request.method, path))
        if request.headers.get("authorization") != "Basic cWEtdXNlcjpxYS10b2tlbg==":  # qa-user:qa-token
            return httpx.Response(401)
        raw_home = self.home.replace("$", "%24")
        if path.startswith(self.home):
            rest = path[len(self.home):]
        elif path.startswith(raw_home):
            rest = path[len(raw_home):]
        else:
            return httpx.Response(404)
        key = unquote(rest).strip("/")
        parent = key.rsplit("/", 1)[0] if "/" in key else ""
        if request.method == "MKCOL":
            if key in self.dirs or key in self.files:
                return httpx.Response(405)
            if parent not in self.dirs:
                return httpx.Response(409)
            self.dirs.add(key)
            return httpx.Response(201)
        if request.method == "HEAD" and key in self.processing:
            return httpx.Response(425)
        if request.method == "GET" and self.too_early.get(key, 0) > 0:
            self.too_early[key] -= 1
            return httpx.Response(425)
        if request.method in ("GET", "HEAD"):
            if key in self.files:
                body, n = self.files[key]
                return httpx.Response(200, headers={"ETag": self.etag(n)}, content=b"" if request.method == "HEAD" else body)
            if key in self.dirs:
                return httpx.Response(200)
            return httpx.Response(404)
        if request.method == "PUT":
            if self.put_answers:
                status = self.put_answers.pop(0)
                if self.on_put_answer:
                    self.on_put_answer()
                return httpx.Response(status)
            if parent not in self.dirs:
                return httpx.Response(409)
            existing = self.files.get(key)
            if_match = request.headers.get("if-match")
            if if_match is not None and (existing is None or self.etag(existing[1]) != if_match):
                return httpx.Response(412)
            if not self.spaces and request.headers.get("if-none-match") == "*" and existing is not None:
                return httpx.Response(412)
            self.next += 1
            self.files[key] = (request.read(), self.next)
            return httpx.Response(204 if existing else 201, headers={"ETag": self.etag(self.next), "OC-ETag": self.etag(self.next)})
        if request.method == "PROPFIND":
            if key not in self.dirs:
                return httpx.Response(404)
            blocks = [self.block(key, True)]
            for d in sorted(self.dirs):
                if d and (d.rsplit("/", 1)[0] if "/" in d else "") == key:
                    blocks.append(self.block(d, True))
            for f in sorted(self.files):
                if (f.rsplit("/", 1)[0] if "/" in f else "") == key:
                    blocks.append(self.block(f, False, "425 TOO EARLY" if f in self.processing else "200 OK"))
            xml = '<d:multistatus xmlns:d="DAV:" xmlns:oc="http://owncloud.org/ns">' + "".join(blocks) + "</d:multistatus>"
            return httpx.Response(207, content=xml.encode())
        return httpx.Response(405)


def backend(dav: Dav, configured_home: str) -> WebDAVCorpusBackend:
    return WebDAVCorpusBackend(f"https://qa-cloud.invalid{configured_home}", "qa-user", "qa-token",
                               timeout_s=5, transport=httpx.MockTransport(dav))


def addresses():
    yield "files home", Dav(FILES_HOME, spaces=False), FILES_HOME
    yield "space, raw id", Dav(SPACE_HOME, spaces=True), SPACE_HOME
    yield "space, encoded id", Dav(SPACE_HOME, spaces=True), SPACE_HOME.replace("$", "%24")


def walk(b: WebDAVCorpusBackend) -> list:
    out = []
    out.append(("create", b.put("2026/11/qa a&b's #1!.md", b"QA one")[0::2]))
    out.append(("create again", b.put("2026/11/qa a&b's #1!.md", b"QA two", max_retries=1)[0::2]))
    data, etag = b.get("2026/11/qa a&b's #1!.md")
    out.append(("content", data))
    out.append(("replace", b.put("2026/11/qa a&b's #1!.md", b"QA three", if_match=etag)[0::2]))
    out.append(("stale", b.put("2026/11/qa a&b's #1!.md", b"QA four", if_match=etag, max_retries=1)[0::2]))
    listing = b.list_dir("2026/11")
    out.append(("list", [(e["name"], e["is_dir"], e["etag"] is not None) for e in listing]))
    out.append(("missing", b.get("2026/12/qa.md")))
    return out


def test_every_address_gives_the_same_answers():
    answers = {}
    for what, dav, home in addresses():
        answers[what] = walk(backend(dav, home))
        assert dav.files["2026/11/qa a&b's #1!.md"][0] == b"QA three", what
    first = answers.pop("files home")
    for what, got in answers.items():
        assert got == first, what
    assert first == [
        ("create", (True, 201)),
        ("create again", (False, 412)),
        ("content", b"QA one"),
        ("replace", (True, 204)),
        ("stale", (False, 412)),
        ("list", [("qa a&b's #1!.md", False, True)]),
        ("missing", (None, None)),
    ]


def test_only_a_space_address_checks_first():
    dav = Dav(SPACE_HOME, spaces=True)
    space = backend(dav, SPACE_HOME)
    assert space.checks_first
    assert not backend(Dav(FILES_HOME, spaces=False), FILES_HOME).checks_first
    space.put("qa.md", b"QA one")
    dav.seen.clear()
    assert space.put("qa.md", b"QA two", max_retries=1)[0::2] == (False, 412)
    assert [m for m, _ in dav.seen] == ["HEAD"], "no PUT is sent over an existing file"
    assert dav.files["qa.md"][0] == b"QA one"
    # The same server at an address without the check: today's single PUT, which it does not hold to.
    legacy_dav = Dav(FILES_HOME, spaces=True)
    legacy = backend(legacy_dav, FILES_HOME)
    assert not legacy.checks_first
    legacy.put("qa.md", b"QA one")
    assert legacy.put("qa.md", b"QA two", max_retries=1)[0::2] == (True, 204)
    assert legacy_dav.files["qa.md"][0] == b"QA two"


def test_space_hrefs_with_raw_dollar_and_escaped_ampersand_stay_under_the_root():
    dav = Dav(SPACE_HOME, spaces=True)
    b = backend(dav, SPACE_HOME)
    b.put("qa/x&y.md", b"QA")
    b.put("qa/sub/z.md", b"QA")
    names = sorted((e["name"], e["is_dir"]) for e in b.list_dir("qa"))
    assert names == [("sub", True), ("x&y.md", False)]
    assert urlparse(b.base_url).path == SPACE_HOME


def test_a_file_still_processing_counts_as_there():
    dav = Dav(SPACE_HOME, spaces=True)
    b = backend(dav, SPACE_HOME)
    dav.processing.add("qa.md")
    assert b.put("qa.md", b"QA", max_retries=1)[0::2] == (False, 412)
    assert [m for m, _ in dav.seen] == ["HEAD"]


def test_a_retry_on_a_space_address_checks_again():
    dav = Dav(SPACE_HOME, spaces=True)
    b = backend(dav, SPACE_HOME)
    # The first PUT answers 409 (a lock, say); meanwhile another writer creates the file.
    dav.put_answers.append(409)

    def created_meanwhile():
        dav.next += 1
        dav.files["qa.md"] = (b"QA other writer", dav.next)

    dav.on_put_answer = created_meanwhile
    assert b.put("qa.md", b"QA mine", max_retries=3)[0::2] == (False, 412)
    assert [m for m, _ in dav.seen] == ["HEAD", "PUT", "HEAD"]
    assert dav.files["qa.md"][0] == b"QA other writer"


def test_a_listing_with_a_file_still_processing_lists_it():
    dav = Dav(SPACE_HOME, spaces=True)
    b = backend(dav, SPACE_HOME)
    b.put("qa/a.md", b"QA a")
    b.put("qa/b.md", b"QA b")
    dav.processing.add("qa/b.md")
    listing = sorted((e["name"], e["etag"]) for e in b.list_dir("qa"))
    assert listing == [("a.md", '"qa0001"'), ("b.md", '"qa0002"')]


# ---- noevia#2775: a GET of a file the server is still processing answers 425


def month_of_three(monkeypatch, tmp_path, early: dict):
    """A made-up month of three daily files in a space; `early`: how many GETs of a day answer 425."""
    from agent import webdav
    from agent.config import Config
    from agent.corpus_store import CorpusStore
    from agent.journal import Journal

    slept: list[float] = []
    monkeypatch.setattr(webdav.time, "sleep", slept.append)
    dav = Dav(SPACE_HOME, spaces=True)
    dav.dirs |= {"Entries", "Entries/2026", "Entries/2026/September"}
    for day in (1, 2, 3):
        key = f"Entries/2026/September/September {day}, 2026.md"
        dav.next += 1
        dav.files[key] = (f"## September {day}, 2026\n\nSynthetic day {day}.\n".encode(), dav.next)
        dav.too_early[key] = early.get(day, 0)
    cfg = Config({"corpus": {"root": "", "entry_layout": "daily", "entries_prefix": "Entries", "index_enabled": False}})
    store = CorpusStore(cfg, backend(dav, SPACE_HOME), Journal(tmp_path / "journal.db"))
    return store, dav, slept


def test_a_file_still_processing_is_asked_for_again_and_no_day_is_missed(monkeypatch, tmp_path):
    store, _dav, slept = month_of_three(monkeypatch, tmp_path, {2: 2})
    text, waiting = store.read_month_days(2026, 9)
    assert [f"Synthetic day {d}." in text for d in (1, 2, 3)] == [True, True, True]
    assert waiting == 0
    assert slept == [0.3, 0.7]


def test_a_file_that_stays_in_processing_is_counted_and_the_other_days_are_kept(monkeypatch, tmp_path):
    store, dav, slept = month_of_three(monkeypatch, tmp_path, {2: 99})
    text, waiting = store.read_month_days(2026, 9)
    assert [f"Synthetic day {d}." in text for d in (1, 2, 3)] == [True, False, True]
    assert waiting == 1
    assert slept == [0.3, 0.7, 1.0], "asked four times, never without end"
    assert sum(m == "GET" and "2%2C%202026" in p.replace(",", "%2C") for m, p in dav.seen) == 4


def test_a_queued_note_waits_out_a_425_and_is_never_set_aside():
    from agent.corpus_store import is_transient_failure
    request = httpx.Request("GET", "https://qa-cloud.invalid/x")
    for status, transient in ((425, True), (429, True), (503, True), (403, False), (404, False)):
        exc = httpx.HTTPStatusError("synthetic", request=request, response=httpx.Response(status, request=request))
        assert is_transient_failure(exc) is transient, status
