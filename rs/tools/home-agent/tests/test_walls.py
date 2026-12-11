"""Offline tests of the two host-side filters: a fake router and fake name answers, no real network."""

import asyncio
import http.client
import http.server
import importlib.util
import io
import json
import os
import socket
import tempfile
import threading
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))


def load(name, file):
    spec = importlib.util.spec_from_file_location(name, os.path.join(HERE, "..", "walls", file))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


gate = load("model_gate", "model-gate.py")
egress = load("egress_proxy", "egress-proxy.py")


class FakeRouter(http.server.BaseHTTPRequestHandler):
    seen, loaded, busy = [], "model-a", False

    def log_message(self, *a):
        pass

    def send(self, obj):
        body = json.dumps(obj).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        FakeRouter.seen.append(("GET", self.path, None))
        if self.path == "/v1/models":
            return self.send({"data": [{"id": n, "status": {"value": "loaded" if n == FakeRouter.loaded else "unloaded",
                                                            "args": ["/secret/path"]}, "meta": {"n_ctx": 1000}}
                                       for n in ("model-a", "model-b")]})
        return self.send([{"is_processing": FakeRouter.busy}])

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        FakeRouter.seen.append(("POST", self.path, body))
        self.send({"choices": [{"message": {"content": "hi"}}]})


class UnixConn(http.client.HTTPConnection):
    def __init__(self, path):
        super().__init__("gate", timeout=20)
        self.path = path

    def connect(self):
        self.sock = socket.socket(socket.AF_UNIX)
        self.sock.settimeout(20)
        self.sock.connect(self.path)


class GateTests(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.router = http.server.ThreadingHTTPServer(("127.0.0.1", 0), FakeRouter)
        threading.Thread(target=self.router.serve_forever, daemon=True).start()
        self.pause = os.path.join(self.dir.name, "PAUSED")
        cfg = gate.Config({"GATE_SOCKET": os.path.join(self.dir.name, "g.sock"),
                           "GATE_UPSTREAM": "http://127.0.0.1:%d" % self.router.server_port,
                           "GATE_PAUSE_FILES": self.pause, "GATE_MAX_TOKENS": "100",
                           "GATE_BUSY_WAIT_S": "0.1", "GATE_DAILY_REQUESTS": "3"})
        self.server = gate.serve(cfg)
        self.sock = cfg.listen
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        FakeRouter.seen, FakeRouter.loaded, FakeRouter.busy = [], "model-a", False

    def tearDown(self):
        for server in (self.server, self.router):
            server.shutdown()
            server.server_close()
        self.dir.cleanup()

    def call(self, method, path, body=None):
        conn = UnixConn(self.sock)
        conn.request(method, path, json.dumps(body).encode() if body is not None else None)
        resp = conn.getresponse()
        data = resp.read()
        conn.close()
        return resp.status, json.loads(data) if data else None

    def chat(self, **extra):
        return self.call("POST", "/v1/chat/completions", {"messages": [{"role": "user", "content": "x"}], **extra})

    def posts(self):
        return [s for s in FakeRouter.seen if s[0] == "POST"]

    def test_management_paths_never_reach_the_router(self):
        for method, path in (("POST", "/models/load"), ("POST", "/models/unload"), ("POST", "/slots/0?action=erase"),
                             ("POST", "/v1/completions"), ("POST", "/props"), ("GET", "/slots"),
                             ("GET", "/models/load"), ("DELETE", "/v1/models"), ("POST", "/v1/chat/completions/x"),
                             ("GET", "/metrics")):
            status, _ = self.call(method, path, {} if method == "POST" else None)
            self.assertEqual(status, 403, (method, path))
        self.assertEqual(FakeRouter.seen, [])

    def test_refusal_waits_for_a_late_body(self):
        sock = socket.socket(socket.AF_UNIX)
        sock.settimeout(10)
        sock.connect(self.sock)
        sock.sendall(b"POST /models/unload HTTP/1.1\r\nHost: g\r\nContent-Length: 2\r\n\r\n")
        sock.settimeout(0.5)
        with self.assertRaises(TimeoutError):
            sock.recv(100)  # nothing yet: the gate is still reading
        sock.settimeout(10)
        sock.sendall(b"{}")
        self.assertIn(b" 403 ", sock.recv(100))
        sock.close()
        self.assertEqual(FakeRouter.seen, [])

    def test_model_name_is_replaced_and_knobs_dropped(self):
        status, _ = self.chat(model="home", id_slot=0, lora=[1], max_tokens=999999)
        self.assertEqual(status, 200)
        _, path, body = self.posts()[0]
        self.assertEqual(path, "/v1/chat/completions?autoload=false")
        self.assertEqual(body["model"], "model-a")
        self.assertEqual(body["max_tokens"], 100)
        self.assertNotIn("id_slot", body)
        self.assertNotIn("lora", body)

    def test_nothing_loaded_means_no_request(self):
        FakeRouter.loaded = None
        self.assertEqual(self.chat()[0], 503)
        self.assertEqual(self.posts(), [])

    def test_pause_file_stops_chat(self):
        open(self.pause, "w").close()
        self.assertEqual(self.chat()[0], 503)
        self.assertEqual(self.posts(), [])

    def test_waits_for_other_users_then_gives_up(self):
        FakeRouter.busy = True
        self.assertEqual(self.chat()[0], 503)
        self.assertEqual(self.posts(), [])

    def test_daily_cap(self):
        self.assertEqual([self.chat()[0] for _ in range(4)], [200, 200, 200, 429])

    def test_listing_shows_only_loaded_without_paths(self):
        status, data = self.call("GET", "/v1/models")
        self.assertEqual(status, 200)
        self.assertEqual([m["id"] for m in data["data"]], ["home", "model-a"])
        self.assertNotIn("secret", json.dumps(data))


class AddressTests(unittest.TestCase):
    def test_private_and_special_addresses_refused(self):
        denied = egress.networks("93.184.216.34/32")
        for bad in ("10.69.0.133", "10.69.0.130", "10.70.0.1", "172.18.0.2", "192.168.1.1", "127.0.0.1", "0.0.0.0",
                    "169.254.169.254", "100.64.0.1", "100.100.100.100", "224.0.0.1", "255.255.255.255",
                    "198.18.0.1", "::1", "fd66::1", "::ffff:10.0.0.1", "2606:4700::1111", "93.184.216.34", "x"):
            self.assertFalse(egress.public_address(bad, denied), bad)
        self.assertTrue(egress.public_address("1.1.1.1", denied))


class ProxyTests(unittest.IsolatedAsyncioTestCase):
    NAMES = {"evil.example": ["10.69.0.133"], "mixed.example": ["1.1.1.1", "127.0.0.1"], "ok.example": ["1.1.1.1"]}

    async def asyncSetUp(self):
        async def resolver(host, port):
            if host in self.NAMES:
                return self.NAMES[host]
            return [i[4][0] for i in socket.getaddrinfo(host, port, socket.AF_INET, flags=socket.AI_NUMERICHOST)]

        self.dir = tempfile.TemporaryDirectory()
        self.path = os.path.join(self.dir.name, "p.sock")
        self.proxy = egress.Proxy(resolver=resolver, log=io.StringIO(), deny_hosts="home.example")
        self.server = await asyncio.start_unix_server(self.proxy.handle, self.path)

    async def asyncTearDown(self):
        self.server.close()
        self.dir.cleanup()

    async def status(self, head):
        reader, writer = await asyncio.open_unix_connection(self.path)
        writer.write(head.encode() + b"\r\n\r\n")
        await writer.drain()
        line = await asyncio.wait_for(reader.readline(), 10)
        writer.close()
        return int(line.split()[1])

    async def test_refusals(self):
        for head in ("CONNECT 10.69.0.133:443 HTTP/1.1", "CONNECT evil.example:443 HTTP/1.1",
                     "CONNECT mixed.example:443 HTTP/1.1", "CONNECT ok.example:22 HTTP/1.1",
                     "CONNECT ok.example:18081 HTTP/1.1", "CONNECT [::1]:443 HTTP/1.1",
                     "CONNECT 2130706433:80 HTTP/1.1", "CONNECT 127.1:80 HTTP/1.1",
                     "CONNECT 0x7f000001:80 HTTP/1.1", "GET http://evil.example/ HTTP/1.1",
                     "GET http://169.254.169.254/latest/meta-data/ HTTP/1.1"):
            self.assertEqual(await self.status(head), 403, head)

    async def test_own_names_refused_even_when_public(self):
        for name in ("home.example", "App.Home.Example", "a.b.home.example."):
            self.NAMES[name.lower()] = self.NAMES[name] = ["1.1.1.1"]
            self.assertEqual(await self.status("CONNECT %s:443 HTTP/1.1" % name), 403, name)

    async def test_bad_requests(self):
        for head in ("GET /relative HTTP/1.1", "GET ftp://ok.example/ HTTP/1.1", "CONNECT ok.example HTTP/1.1",
                     "GET http://user@ok.example/ HTTP/1.1", "nonsense"):
            self.assertEqual(await self.status(head), 400, head)


if __name__ == "__main__":
    unittest.main()
