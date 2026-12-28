"""Shared HTTP/TLS line-hiccup retry helper for release verifiers.

Rules:
1. Failures before the request is sent (name lookup, connect, TLS handshake) are
   retried for every method: at most 3 tries total, ~10 s connect timeout per try,
   pauses 1 s and 3 s.
2. After the request is sent, only GET and HEAD may be retried on a dropped
   connection or a timeout without any answer (same limit of 3). POST, PUT,
   PATCH, DELETE are never retried after sending.
3. Any HTTP answer from the app (4xx, 5xx, 502, 503, wrong content) is never
   retried.
4. Every retry logs one line without tokens, cookies, headers, or query strings:
       line hiccup: <reason>, try <k> of <max>, <path without query>
   At the end of a run with retries, print_summary() logs the total count.
"""
import http.client
import socket
import ssl
import time
import urllib.parse
import urllib.request

DEFAULT_MAX_TRIES = 3
DEFAULT_CONNECT_TIMEOUT = 10.0
DEFAULT_BACKOFFS = (1.0, 3.0)
SAFE_RETRY_METHODS = frozenset({"GET", "HEAD"})


def safe_path(path_or_url):
    """Return path only, stripping scheme, host, query string, fragment, and CR/LF."""
    p = urllib.parse.urlsplit(str(path_or_url or "/")).path or "/"
    return p.replace("\r", "").replace("\n", "")


def _reason_before_send(exc, in_tls):
    if isinstance(exc, ssl.SSLCertVerificationError):
        return None
    if isinstance(exc, socket.gaierror):
        return "name lookup failed"
    msg = str(exc).lower()
    if isinstance(exc, (TimeoutError, socket.timeout)):
        if in_tls or "handshake" in msg:
            return "TLS handshake timed out"
        return "connect timed out"
    if isinstance(exc, ssl.SSLError):
        if "handshake" in msg and "timed out" in msg:
            return "TLS handshake timed out"
        return "TLS handshake failed"
    if isinstance(exc, ConnectionRefusedError):
        return "connection refused"
    if isinstance(exc, ConnectionResetError):
        return "TLS handshake failed" if in_tls else "connection reset"
    if isinstance(exc, OSError):
        return "TLS handshake failed" if in_tls else "connect failed"
    return None


def _reason_after_send(exc):
    if isinstance(exc, (TimeoutError, socket.timeout)):
        return "no answer before timeout"
    if isinstance(exc, (http.client.RemoteDisconnected, ConnectionResetError, BrokenPipeError, ssl.SSLError)):
        return "connection dropped"
    if isinstance(exc, http.client.BadStatusLine):
        return "invalid empty response"
    if isinstance(exc, OSError):
        return "connection dropped"
    return None


class _CookieResponseAdapter:
    def __init__(self, headers):
        self._headers = headers

    def info(self):
        return self._headers


class RetryTracker:
    """Tracks retry counts and timing for one verifier run."""

    def __init__(self, log=None):
        self.retries = 0
        self.retry_ms = 0
        self._summary_printed = False
        self._log = log or (lambda line: print(line, flush=True))

    def record_retry(self, reason, next_try, max_tries, path):
        self.retries += 1
        self._log(f"line hiccup: {reason}, try {next_try} of {max_tries}, {safe_path(path)}")

    def print_summary(self):
        if self.retries > 0 and not self._summary_printed:
            self._summary_printed = True
            self._log(f"line hiccups retried: {self.retries}")


def _connect_once(host, port, secure, connect_timeout, ssl_context):
    """Connect TCP and optionally finish TLS handshake.

    Returns (socket, None). On failure raises (exc, in_tls) via a tuple return
    or raises the original exception tagged? Returns (sock, None, False) on
    success, or (None, exc, in_tls) on failure.
    """
    in_tls = False
    raw = None
    try:
        raw = socket.create_connection((host, port), timeout=connect_timeout)
        if secure:
            in_tls = True
            ctx = ssl_context or ssl.create_default_context()
            wrapped = ctx.wrap_socket(raw, server_hostname=host)
            raw = None  # wrapped now owns the fd
            return wrapped, None, True
        return raw, None, False
    except Exception as exc:
        if raw is not None:
            try:
                raw.close()
            except OSError:
                pass
        return None, exc, in_tls


def _sleep_for(attempt, backoffs, sleep_fn):
    if not backoffs:
        return
    delay = backoffs[min(attempt - 1, len(backoffs) - 1)]
    if delay > 0:
        sleep_fn(delay)


def connect_socket_with_retry(
    host,
    port,
    secure,
    path,
    *,
    tracker=None,
    connect_timeout=DEFAULT_CONNECT_TIMEOUT,
    read_timeout=30.0,
    max_tries=DEFAULT_MAX_TRIES,
    backoffs=DEFAULT_BACKOFFS,
    sleep_fn=time.sleep,
    ssl_context=None,
):
    """Open a TCP (or TLS) socket applying rule 1 (before-send retries)."""
    t = tracker or RetryTracker()
    for attempt in range(1, max_tries + 1):
        t0 = time.monotonic()
        sock, exc, in_tls = _connect_once(host, port, secure, connect_timeout, ssl_context)
        if sock is not None:
            sock.settimeout(read_timeout)
            return sock
        reason = _reason_before_send(exc, in_tls)
        if reason is None or attempt >= max_tries:
            raise exc
        t.record_retry(reason, attempt + 1, max_tries, path)
        _sleep_for(attempt, backoffs, sleep_fn)
        t.retry_ms += int((time.monotonic() - t0) * 1000)


def _merge_cookie_header(url, method, headers, cookiejar):
    out = dict(headers or {})
    if cookiejar is None:
        return out, None
    ureq = urllib.request.Request(url, headers=out, method=method)
    cookiejar.add_cookie_header(ureq)
    cookie_val = ureq.get_header("Cookie")
    if cookie_val:
        out["Cookie"] = cookie_val
    return out, ureq


def request_with_retry(
    url,
    method="GET",
    *,
    body=None,
    headers=None,
    cookiejar=None,
    tracker=None,
    connect_timeout=DEFAULT_CONNECT_TIMEOUT,
    read_timeout=30.0,
    max_tries=DEFAULT_MAX_TRIES,
    backoffs=DEFAULT_BACKOFFS,
    sleep_fn=time.sleep,
    ssl_context=None,
    connect_only=False,
):
    """Execute one HTTP(S) request with strict before-send vs after-send retry rules.

    Returns (status_code, headers_dict, body_text).
    Never retries on any HTTP status code (including 4xx/5xx/502/503).
    """
    parsed = urllib.parse.urlsplit(url)
    if parsed.scheme not in ("http", "https"):
        raise ValueError(f"unsupported URL scheme: {parsed.scheme!r}")
    host = parsed.hostname
    if not host:
        raise ValueError(f"missing host in URL: {url!r}")
    secure = parsed.scheme == "https"
    port = parsed.port or (443 if secure else 80)
    target = parsed.path or "/"
    if parsed.query:
        target = f"{target}?{parsed.query}"
    disp_path = safe_path(parsed.path)
    method_u = method.upper()
    can_retry_after_send = (not connect_only) and (method_u in SAFE_RETRY_METHODS)
    t = tracker or RetryTracker()

    for attempt in range(1, max_tries + 1):
        t0 = time.monotonic()
        sock, exc, in_tls = _connect_once(host, port, secure, connect_timeout, ssl_context)
        if sock is None:
            reason = _reason_before_send(exc, in_tls)
            if reason is None or attempt >= max_tries:
                raise exc
            t.record_retry(reason, attempt + 1, max_tries, disp_path)
            _sleep_for(attempt, backoffs, sleep_fn)
            t.retry_ms += int((time.monotonic() - t0) * 1000)
            continue

        conn = http.client.HTTPConnection(host, port, timeout=read_timeout)
        conn.sock = sock
        sock.settimeout(read_timeout)
        req_hdrs, ureq = _merge_cookie_header(url, method_u, headers, cookiejar)

        try:
            conn.request(method_u, target, body=body, headers=req_hdrs)
            resp = conn.getresponse()
        except Exception as send_exc:
            try:
                conn.close()
            except OSError:
                pass
            if can_retry_after_send and attempt < max_tries:
                reason = _reason_after_send(send_exc)
                if reason is not None:
                    t.record_retry(reason, attempt + 1, max_tries, disp_path)
                    _sleep_for(attempt, backoffs, sleep_fn)
                    t.retry_ms += int((time.monotonic() - t0) * 1000)
                    continue
            raise

        # Response status line & headers received: NEVER retry from this point on.
        try:
            if cookiejar is not None and ureq is not None:
                cookiejar.extract_cookies(_CookieResponseAdapter(resp.headers), ureq)
            resp_hdrs = dict(resp.headers)
            resp_status = resp.status
            raw_body = resp.read()
        finally:
            try:
                conn.close()
            except OSError:
                pass
        return resp_status, resp_hdrs, raw_body.decode("utf-8", "replace")
