"""Local TLS server tests for line_retry.py (rules 1-4, cases a-f)."""
import http.cookiejar
import os
import shutil
import socket
import ssl
import subprocess
import sys
import tempfile
import threading
import unittest
from pathlib import Path

VERIFIERS_DIR = Path(__file__).resolve().parent.parent
if str(VERIFIERS_DIR) not in sys.path:
    sys.path.insert(0, str(VERIFIERS_DIR))

import line_retry  # noqa: E402


def _make_self_signed_cert(tmp_dir: Path):
    cert = tmp_dir / "cert.pem"
    key = tmp_dir / "key.pem"
    subprocess.run(
        [
            "openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
            "-keyout", str(key),
            "-out", str(cert),
            "-days", "1",
            "-subj", "/CN=127.0.0.1",
            "-addext", "subjectAltName=IP:127.0.0.1,DNS:localhost",
        ],
        check=True,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    return cert, key


class ScriptedTlsServer:
    """Loopback server that can stall TLS handshakes, answer HTTP codes, or drop requests."""

    def __init__(self, cert: Path, key: Path, *, stall_handshakes=0, handler=None):
        self.stall_handshakes = stall_handshakes
        self.handler = handler
        self.lock = threading.Lock()
        self.accepted = 0
        self.requests_seen = []
        self._stop = threading.Event()
        self._held = []

        self.ssl_ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        self.ssl_ctx.load_cert_chain(certfile=str(cert), keyfile=str(key))

        self.sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self.sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.sock.bind(("127.0.0.1", 0))
        self.sock.listen(16)
        self.sock.settimeout(0.2)
        self.port = self.sock.getsockname()[1]
        self.url = f"https://127.0.0.1:{self.port}"
        self._thread = threading.Thread(target=self._serve, daemon=True)
        self._thread.start()

    def _serve(self):
        while not self._stop.is_set():
            try:
                conn, _ = self.sock.accept()
            except socket.timeout:
                continue
            except OSError:
                break
            t = threading.Thread(target=self._handle_conn, args=(conn,), daemon=True)
            t.start()

    def _handle_conn(self, raw_conn):
        with self.lock:
            self.accepted += 1
            idx = self.accepted
            stall = idx <= self.stall_handshakes
        if stall:
            # Accept TCP and never answer the TLS handshake until the client times out / closes.
            with self.lock:
                self._held.append(raw_conn)
            self._stop.wait(timeout=30)
            try:
                raw_conn.close()
            except OSError:
                pass
            return

        try:
            raw_conn.settimeout(5.0)
            tls_conn = self.ssl_ctx.wrap_socket(raw_conn, server_side=True)
        except Exception:
            try:
                raw_conn.close()
            except OSError:
                pass
            return

        try:
            data = b""
            while b"\r\n\r\n" not in data:
                chunk = tls_conn.recv(4096)
                if not chunk:
                    return
                data += chunk
            head, rest = data.split(b"\r\n\r\n", 1)
            lines = head.decode("utf-8", "replace").split("\r\n")
            req_line = lines[0].split(" ")
            method = req_line[0]
            target = req_line[1] if len(req_line) > 1 else "/"
            headers = {}
            for line in lines[1:]:
                if ":" in line:
                    k, v = line.split(":", 1)
                    headers[k.strip().lower()] = v.strip()
            content_len = int(headers.get("content-length", "0"))
            while len(rest) < content_len:
                chunk = tls_conn.recv(4096)
                if not chunk:
                    break
                rest += chunk
            with self.lock:
                self.requests_seen.append((method, target, rest))
                req_num = len(self.requests_seen)
            action = self.handler(req_num, method, target, headers, rest) if self.handler else ("respond", 200, {}, b"ok")
            if action[0] == "drop":
                # Drop immediately after receiving the full request, with no response bytes.
                tls_conn.close()
                return
            _, status, resp_hdrs, body = action
            hdr_lines = [f"HTTP/1.1 {status} Test", f"Content-Length: {len(body)}", "Connection: close"]
            for k, v in (resp_hdrs or {}).items():
                hdr_lines.append(f"{k}: {v}")
            payload = ("\r\n".join(hdr_lines) + "\r\n\r\n").encode("utf-8") + (body if method != "HEAD" else b"")
            tls_conn.sendall(payload)
        except Exception:
            pass
        finally:
            try:
                tls_conn.close()
            except Exception:
                pass

    def close(self):
        self._stop.set()
        try:
            self.sock.close()
        except OSError:
            pass
        with self.lock:
            held = list(self._held)
            self._held.clear()
        for c in held:
            try:
                c.close()
            except OSError:
                pass
        self._thread.join(timeout=2.0)


class LineRetryTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = Path(tempfile.mkdtemp(prefix="qa-line-retry-py-"))
        cls.cert, cls.key = _make_self_signed_cert(cls.tmp)
        cls.client_ctx = ssl.create_default_context(cafile=str(cls.cert))

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def _run_req(self, srv, method, path, *, body=None, headers=None, cookiejar=None):
        lines = []
        tracker = line_retry.RetryTracker(log=lines.append)
        sleeps = []
        res = line_retry.request_with_retry(
            srv.url + path,
            method,
            body=body,
            headers=headers,
            cookiejar=cookiejar,
            tracker=tracker,
            connect_timeout=0.3,
            read_timeout=2.0,
            backoffs=(0.02, 0.05),
            sleep_fn=sleeps.append,
            ssl_context=self.client_ctx,
        )
        tracker.print_summary()
        return res, lines, sleeps, tracker

    def test_defaults_match_spec(self):
        self.assertEqual(line_retry.DEFAULT_MAX_TRIES, 3)
        self.assertEqual(line_retry.DEFAULT_CONNECT_TIMEOUT, 10.0)
        self.assertEqual(line_retry.DEFAULT_BACKOFFS, (1.0, 3.0))

    def test_a_handshake_stalls_once_then_succeeds(self):
        srv = ScriptedTlsServer(self.cert, self.key, stall_handshakes=1)
        try:
            (st, _, txt), lines, sleeps, tracker = self._run_req(srv, "GET", "/api/ready?token=QUERY_SECRET")
            self.assertEqual(st, 200)
            self.assertEqual(txt, "ok")
            self.assertEqual(srv.accepted, 2)
            self.assertEqual(len(srv.requests_seen), 1)
            self.assertEqual(sleeps, [0.02])
            self.assertEqual(tracker.retries, 1)
            self.assertEqual(lines, [
                "line hiccup: TLS handshake timed out, try 2 of 3, /api/ready",
                "line hiccups retried: 1",
            ])
        finally:
            srv.close()

    def test_b_handshake_hangs_three_times_fails(self):
        srv = ScriptedTlsServer(self.cert, self.key, stall_handshakes=10)
        try:
            lines = []
            tracker = line_retry.RetryTracker(log=lines.append)
            sleeps = []
            with self.assertRaises((TimeoutError, OSError)):
                line_retry.request_with_retry(
                    srv.url + "/api/ready",
                    "GET",
                    tracker=tracker,
                    connect_timeout=0.25,
                    read_timeout=2.0,
                    backoffs=(0.02, 0.05),
                    sleep_fn=sleeps.append,
                    ssl_context=self.client_ctx,
                )
            tracker.print_summary()
            self.assertEqual(srv.accepted, 3)
            self.assertEqual(sleeps, [0.02, 0.05])
            self.assertEqual(lines, [
                "line hiccup: TLS handshake timed out, try 2 of 3, /api/ready",
                "line hiccup: TLS handshake timed out, try 3 of 3, /api/ready",
                "line hiccups retried: 2",
            ])
        finally:
            srv.close()

    def test_c_http_500_502_503_never_retried(self):
        for code in (500, 502, 503):
            with self.subTest(status=code):
                srv = ScriptedTlsServer(
                    self.cert,
                    self.key,
                    handler=lambda n, *_: ("respond", code if n == 1 else 200, {}, b"err"),
                )
                try:
                    (st, _, _), lines, sleeps, tracker = self._run_req(srv, "GET", "/api/ready")
                    self.assertEqual(st, code)
                    self.assertEqual(len(srv.requests_seen), 1)
                    self.assertEqual(tracker.retries, 0)
                    self.assertEqual(sleeps, [])
                    self.assertEqual(lines, [])
                finally:
                    srv.close()

    def test_d_post_dropped_after_receive_never_retried(self):
        srv = ScriptedTlsServer(
            self.cert,
            self.key,
            handler=lambda n, *_: ("drop",) if n == 1 else ("respond", 200, {}, b"ok"),
        )
        try:
            lines = []
            tracker = line_retry.RetryTracker(log=lines.append)
            with self.assertRaises(Exception):
                line_retry.request_with_retry(
                    srv.url + "/api/items",
                    "POST",
                    body=b'{"x":1}',
                    headers={"Content-Type": "application/json"},
                    tracker=tracker,
                    connect_timeout=0.3,
                    read_timeout=2.0,
                    backoffs=(0.02, 0.05),
                    sleep_fn=lambda _: None,
                    ssl_context=self.client_ctx,
                )
            tracker.print_summary()
            self.assertEqual(len(srv.requests_seen), 1)
            self.assertEqual(tracker.retries, 0)
            self.assertEqual(lines, [])
        finally:
            srv.close()

    def test_e_get_dropped_after_receive_retried_and_succeeds(self):
        srv = ScriptedTlsServer(
            self.cert,
            self.key,
            handler=lambda n, *_: ("drop",) if n == 1 else ("respond", 200, {}, b"ok"),
        )
        try:
            (st, _, txt), lines, sleeps, tracker = self._run_req(srv, "GET", "/api/data?a=1")
            self.assertEqual(st, 200)
            self.assertEqual(txt, "ok")
            self.assertEqual(len(srv.requests_seen), 2)
            self.assertEqual(sleeps, [0.02])
            self.assertEqual(tracker.retries, 1)
            self.assertEqual(lines, [
                "line hiccup: connection dropped, try 2 of 3, /api/data",
                "line hiccups retried: 1",
            ])
        finally:
            srv.close()

    def test_f_no_secrets_in_retry_output(self):
        srv = ScriptedTlsServer(self.cert, self.key, stall_handshakes=1)
        try:
            secrets = [
                "SECRET_BEARER_TOKEN_XYZ",
                "SECRET_COOKIE_VAL_XYZ",
                "SECRET_PROXY_KEY_XYZ",
                "SECRET_QUERY_VAL_XYZ",
            ]
            (st, _, _), lines, _, _ = self._run_req(
                srv,
                "POST",
                "/api/secret?token=SECRET_QUERY_VAL_XYZ",
                body=b'{"secret":"SECRET_BODY_XYZ"}',
                headers={
                    "Authorization": "Bearer SECRET_BEARER_TOKEN_XYZ",
                    "Cookie": "session=SECRET_COOKIE_VAL_XYZ",
                    "X-Noevia-Proxy-Token": "SECRET_PROXY_KEY_XYZ",
                },
            )
            self.assertEqual(st, 200)
            out = "\n".join(lines)
            self.assertIn("line hiccup: TLS handshake timed out, try 2 of 3, /api/secret", out)
            for s in (*secrets, "SECRET_BODY_XYZ"):
                self.assertNotIn(s, out)
        finally:
            srv.close()

    def test_connect_socket_retries_and_cookies_work(self):
        def handler(n, method, target, headers, body):
            if target == "/login":
                return ("respond", 200, {"Set-Cookie": "cowork_csrf=abc123; Path=/"}, b'{"ok":true}')
            if "cowork_csrf=abc123" in headers.get("cookie", ""):
                return ("respond", 200, {}, b"authed")
            return ("respond", 401, {}, b"no-cookie")

        srv = ScriptedTlsServer(self.cert, self.key, stall_handshakes=1, handler=handler)
        try:
            cj = http.cookiejar.CookieJar()
            (st1, _, _), lines1, _, _ = self._run_req(srv, "POST", "/login", body=b"{}", cookiejar=cj)
            self.assertEqual(st1, 200)
            self.assertIn("try 2 of 3, /login", "\n".join(lines1))
            (st2, _, txt2), _, _, _ = self._run_req(srv, "GET", "/me", cookiejar=cj)
            self.assertEqual(st2, 200)
            self.assertEqual(txt2, "authed")
        finally:
            srv.close()

    def test_verify_wave4_step_cli_with_default_timeout(self):
        """End-to-end check: real verify-wave4-step.py survives 1 stalled TLS handshake."""
        def handler(n, method, target, headers, body):
            if target == "/api/ready":
                return ("respond", 200, {}, b'{"ok":true}')
            if target == "/api/auth/login/password":
                return ("respond", 200, {"Set-Cookie": "sess=1; Path=/"}, b'{"ok":true}')
            if target == "/api/agents/memory":
                return ("respond", 404, {}, b"{}")
            return ("respond", 403, {}, b"{}")

        # Use immediate EOF drop before TLS finishes? No, test real TCP stall -> 10s connect timeout -> retry on try 2!
        srv = ScriptedTlsServer(self.cert, self.key, stall_handshakes=1, handler=handler)
        env_file = self.tmp / "qa.env"
        env_file.write_text("QA_MEMBER_USER=qa-m\nQA_MEMBER_PASSWORD=pw\nQA_ADMIN_USER=qa-a\nQA_ADMIN_PASSWORD=pw\n", encoding="utf-8")
        try:
            proc = subprocess.run(
                [sys.executable, str(VERIFIERS_DIR / "verify-wave4-step.py"), "step3b", "--base-url", srv.url, "--accounts-env", str(env_file)],
                env={**os.environ, "SSL_CERT_FILE": str(self.cert)},
                stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT,
                text=True,
                timeout=30,
            )
            self.assertIn("line hiccup: TLS handshake timed out, try 2 of 3, /api/ready", proc.stdout)
            self.assertIn("PASS: GET /api/ready st=200", proc.stdout)
            self.assertIn("line hiccups retried: 1", proc.stdout)
            self.assertEqual(srv.accepted, 2 + len(srv.requests_seen) - 1)
        finally:
            srv.close()


if __name__ == "__main__":
    unittest.main(verbosity=2)
