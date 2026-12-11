"""One group per finding of the security review of a03f40f9, for both kinds of install (the VM test bed and the
bare-metal board). Offline: fake router, fake names, fake upstream. Needs bash and openssl; the install checks
run the installers dry, which changes nothing."""

import asyncio
import hashlib
import http.client
import http.server
import importlib.util
import io
import json
import os
import re
import shutil
import socket
import ssl
import subprocess
import tempfile
import threading
import time
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)


def load(name, *parts):
    spec = importlib.util.spec_from_file_location(name, os.path.join(ROOT, *parts))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


gate = load("model_gate_f", "walls", "model-gate.py")
egress = load("egress_proxy_f", "walls", "egress-proxy.py")


def optional(name, *parts):
    return load(name, *parts) if os.path.exists(os.path.join(ROOT, *parts)) else None


wan = optional("wan_update", "walls", "wan-update.py")
serial_log = optional("serial_log", "pi5-referee", "serial-log.py")


def read(*parts):
    with open(os.path.join(ROOT, *parts), encoding="utf-8") as fh:
        return fh.read()


def profile(name):
    """The profile's values as a shell sees them."""
    out = subprocess.run(["bash", "-c", 'set -a; . "$1"; env -0', "-", os.path.join(ROOT, "conf", name + ".conf")],
                         capture_output=True, text=True, env={"PATH": os.environ["PATH"]})
    if out.returncode:
        raise AssertionError("no profile %s" % name)
    return dict(p.split("=", 1) for p in out.stdout.split("\0") if "=" in p)


# ---- F1: the server name inside TLS ---------------------------------------------------------------------------

def client_hello(name):
    """A real ClientHello made by this Python's TLS library."""
    context = ssl.create_default_context()
    context.check_hostname = False
    context.verify_mode = ssl.CERT_NONE
    inbound, outbound = ssl.MemoryBIO(), ssl.MemoryBIO()
    tls = context.wrap_bio(inbound, outbound, server_hostname=name)
    try:
        tls.do_handshake()
    except ssl.SSLWantReadError:
        pass
    return outbound.read()


def block(width, data):
    return len(data).to_bytes(width, "big") + data


def sni_extension(name):
    return b"\x00\x00" + block(2, block(2, b"\x00" + block(2, name.encode())))


def crafted_hello(*extensions, pieces=1):
    body = b"\x03\x03" + b"r" * 32 + block(1, b"") + block(2, b"\x13\x01") + block(1, b"\x00") \
        + block(2, b"".join(extensions))
    message = b"\x01" + block(3, body)
    step = -(-len(message) // pieces)
    return b"".join(b"\x16\x03\x01" + block(2, message[i:i + step]) for i in range(0, len(message), step))


def server_hello(retry):
    random = hashlib.sha256(b"HelloRetryRequest").digest() if retry else b"s" * 32
    body = b"\x03\x03" + random + block(1, b"") + b"\x13\x01\x00" + block(2, b"")
    return b"\x16\x03\x03" + block(2, b"\x02" + block(3, body))


class ProxyCase(unittest.IsolatedAsyncioTestCase):
    """The proxy with every name answering 1.1.1.1, and a fake server standing where 1.1.1.1 would be."""
    options = {"deny_hosts": "home.example"}

    async def asyncSetUp(self):
        self.received, self.answers = bytearray(), [server_hello(False)]

        async def upstream(reader, writer):
            try:
                first = True
                while True:
                    data = await reader.read(65536)
                    if not data:
                        break
                    self.received.extend(data)
                    if first or len(self.answers) > 0:
                        first = False
                        if self.answers:
                            writer.write(self.answers.pop(0))
                            await writer.drain()
            except OSError:
                pass
            writer.close()

        self.upstream = await asyncio.start_server(upstream, "127.0.0.1", 0)
        port = self.upstream.sockets[0].getsockname()[1]
        real = asyncio.open_connection

        async def to_fake(host, _port, *a, **k):
            return await real("127.0.0.1", port)

        patcher = mock.patch.object(egress.asyncio, "open_connection", to_fake)
        patcher.start()
        self.addCleanup(patcher.stop)

        async def resolver(host, _port):
            return [host] if re.fullmatch(r"[\d.]+", host) else ["1.1.1.1"]

        self.dir = tempfile.TemporaryDirectory()
        self.path = os.path.join(self.dir.name, "p.sock")
        self.log = io.StringIO()
        self.proxy = egress.Proxy(resolver=resolver, log=self.log, **self.make_options())
        self.server = await asyncio.start_unix_server(self.proxy.handle, self.path)

    def make_options(self):
        return dict(self.options)

    async def asyncTearDown(self):
        self.server.close()
        self.upstream.close()
        self.dir.cleanup()

    async def tunnel(self, host, *sends):
        """CONNECT, then send each chunk. Returns what came back through the tunnel."""
        reader, writer = await asyncio.open_unix_connection(self.path)
        writer.write(("CONNECT %s:443 HTTP/1.1\r\n\r\n" % host).encode())
        head = await asyncio.wait_for(reader.readuntil(b"\r\n\r\n"), 10)
        if b" 200 " not in head:
            writer.close()
            return head
        back = b""
        for chunk in sends:
            writer.write(chunk)
            try:
                await writer.drain()
                back += await asyncio.wait_for(reader.read(65536), 1)
            except (OSError, asyncio.TimeoutError):
                pass
        writer.close()
        await asyncio.sleep(0.1)
        return back


class F1ServerName(ProxyCase):
    async def test_the_checked_name_passes(self):
        hello = client_hello("front.example")
        back = await self.tunnel("front.example", hello, b"\x17\x03\x03\x00\x01x")
        self.assertEqual(back, server_hello(False))
        self.assertEqual(bytes(self.received), hello + b"\x17\x03\x03\x00\x01x")

    async def test_split_hello_passes(self):
        hello = crafted_hello(sni_extension("front.example"), pieces=3)
        await self.tunnel("front.example", hello)
        self.assertEqual(bytes(self.received), hello)

    async def cut(self, host, first):
        back = await self.tunnel(host, first)
        self.assertEqual(back, b"", self.log.getvalue())
        self.assertEqual(bytes(self.received), b"", "bytes reached the server")

    async def test_another_name_is_cut(self):
        await self.cut("front.example", client_hello("other.example"))

    async def test_home_name_is_cut(self):
        await self.cut("front.example", client_hello("noevia.home.example"))
        self.assertIn("sni-own-name", self.log.getvalue())

    async def test_split_hello_with_home_name_is_cut(self):
        await self.cut("front.example", crafted_hello(sni_extension("app.home.example"), pieces=5))

    async def test_no_name_is_cut(self):
        await self.cut("front.example", client_hello(None))

    async def test_two_names_are_cut(self):
        await self.cut("front.example", crafted_hello(sni_extension("front.example"), sni_extension("home.example")))

    async def test_encrypted_hello_is_cut(self):
        await self.cut("front.example", crafted_hello(sni_extension("front.example"), b"\xfe\x0d" + block(2, b"xx")))
        self.assertIn("ech", self.log.getvalue())

    async def test_not_tls_is_cut(self):
        await self.cut("front.example", b"GET / HTTP/1.1\r\nHost: noevia.home.example\r\n\r\n")

    async def test_tunnel_to_a_bare_address_is_refused(self):
        self.assertIn(b" 403 ", await self.tunnel("1.1.1.1"))

    async def test_second_hello_is_checked_even_when_sent_early(self):
        self.answers = [server_hello(True), server_hello(False)]
        good = crafted_hello(sni_extension("front.example"))
        bad = crafted_hello(sni_extension("noevia.home.example"))
        await self.tunnel("front.example", good + bad, b"")
        self.assertEqual(bytes(self.received), good)

    async def test_honest_second_hello_passes(self):
        self.answers = [server_hello(True), server_hello(False)]
        good = crafted_hello(sni_extension("front.example"))
        await self.tunnel("front.example", good, b"\x14\x03\x03\x00\x01\x01" + good)
        self.assertEqual(bytes(self.received), good + b"\x14\x03\x03\x00\x01\x01" + good)

    async def plain(self, request):
        self.answers = [b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n"]
        reader, writer = await asyncio.open_unix_connection(self.path)
        writer.write(request)
        try:
            line = await asyncio.wait_for(reader.readline(), 5)
        except asyncio.TimeoutError:
            line = b""
        writer.close()
        await asyncio.sleep(0.1)
        return line

    async def test_nothing_follows_a_plain_request(self):
        second = b"GET / HTTP/1.1\r\nHost: noevia.home.example\r\n\r\n"
        await self.plain(b"POST http://front.example/a HTTP/1.1\r\nContent-Length: 2\r\n\r\nhi" + second)
        self.assertNotIn(b"noevia", bytes(self.received))
        self.assertTrue(bytes(self.received).endswith(b"\r\n\r\nhi"))

    async def test_smuggled_host_header_is_refused(self):
        line = await self.plain(b"GET http://front.example/ HTTP/1.1\r\nX: a\nHost: noevia.home.example\r\n\r\n")
        self.assertIn(b" 400 ", line)
        self.assertEqual(bytes(self.received), b"")


# ---- F2: the home's WAN address -------------------------------------------------------------------------------

class F2WanInProxy(ProxyCase):
    def make_options(self):
        self.wan = os.path.join(self.dir.name, "wan-deny")
        with open(self.wan, "w") as fh:
            fh.write("# test\n93.184.216.34\n")
        return {"wan_file": self.wan, "wan_max_age": 600}

    async def status(self, line):
        reader, writer = await asyncio.open_unix_connection(self.path)
        writer.write(line.encode() + b"\r\n\r\n")
        head = await asyncio.wait_for(reader.readuntil(b"\r\n\r\n"), 5)
        writer.close()
        return int(head.split()[1])

    async def test_wan_address_refused_by_address_and_by_name(self):
        async def resolver(_host, _port):
            return ["93.184.216.34"]
        for line in ("CONNECT 93.184.216.34:443 HTTP/1.1", "GET http://93.184.216.34/ HTTP/1.1"):
            self.assertEqual(await self.status(line), 403, line)
        self.proxy.resolver = resolver
        self.assertEqual(await self.status("CONNECT ddns.example:443 HTTP/1.1"), 403)

    async def test_door_closes_when_the_address_is_unknown(self):
        self.assertEqual(await self.status("CONNECT front.example:443 HTTP/1.1"), 200)
        old = time.time() - 3600
        os.utime(self.wan, (old, old))
        self.assertEqual(await self.status("CONNECT front.example:443 HTTP/1.1"), 403)
        with open(self.wan, "w") as fh:
            fh.write("# nothing\n")
        self.assertEqual(await self.status("CONNECT front.example:443 HTTP/1.1"), 403)
        os.remove(self.wan)
        self.assertEqual(await self.status("CONNECT front.example:443 HTTP/1.1"), 403)


class F2Updater(unittest.TestCase):
    def setUp(self):
        self.assertIsNotNone(wan, "no WAN updater")
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        self.env = {"HA_WAN_FILE": os.path.join(self.dir.name, "w"), "HA_WAN_SOURCES": "https://a https://b"}
        self.scripts = []

    def update(self, answers):
        def fetcher(url):
            value = answers[url]
            if isinstance(value, Exception):
                raise value
            return value
        return wan.update(self.env, fetcher=fetcher, nft=lambda s: self.scripts.append(s) or 0)

    def blocked(self):
        return wan.remembered(self.env["HA_WAN_FILE"])

    def test_both_locks_get_the_address_and_old_ones_stay(self):
        self.assertEqual(self.update({"https://a": "fl=1\nip=93.184.216.34\n", "https://b": OSError()}), 0)
        self.assertEqual(self.update({"https://a": "93.184.216.35\n", "https://b": "93.184.216.35"}), 0)
        self.assertEqual(self.blocked(), ["93.184.216.35", "93.184.216.34"])
        self.assertIn("add element inet home_agent home_wan { 93.184.216.35, 93.184.216.34 }", self.scripts[-1])
        self.assertIn("web_open { 80 timeout 960s, 443 timeout 960s }", self.scripts[-1])

    def test_unknown_changes_nothing(self):
        for answers in ({"https://a": OSError(), "https://b": "10.0.0.1"}, {"https://a": "<html>", "https://b": ""}):
            self.assertEqual(self.update(answers), 1)
        self.assertEqual(self.scripts, [])
        self.assertFalse(os.path.exists(self.env["HA_WAN_FILE"]))

    def test_no_address_is_written_in_the_repository_settings(self):
        for name in ("ms02", "rock5b"):
            values = profile(name)
            self.assertEqual(values["HA_DENY_EXTRA"], "")
            self.assertTrue(values["HA_WAN_SOURCES"])


# ---- install, dry ---------------------------------------------------------------------------------------------

SITE = "HA_GATE_IP=10.77.0.1\nHA_WG_ENDPOINT=192.168.1.10:51820\n"  # example values for the board


def parse_files(stdout):
    files, current = {}, None
    for line in stdout.split("\n"):
        if line.startswith("+ write "):
            current = line.split()[2].rsplit("/", 1)[-1]
            files[current] = []
        elif line.startswith("    | ") and current:
            files[current].append(line[6:])
        else:
            current = None
    return {k: "\n".join(v) for k, v in files.items()}


def installer(script, *args):
    out = subprocess.run(["bash", os.path.join(ROOT, "root", script), *args], capture_output=True, text=True,
                         timeout=120, env={"PATH": os.environ["PATH"] + ":/usr/sbin:/sbin", "HA_SHOW_FILES": "1",
                                           "SUDO_USER": os.environ.get("USER", "root")})
    return out, parse_files(out.stdout)


def dry_install(name, site=""):
    with tempfile.TemporaryDirectory() as folder:
        path = os.path.join(folder, "site.conf")
        with open(path, "w") as fh:
            fh.write(site)
        return installer("install.sh", "--profile", name, "--site", path, "install")


def edge_gate(*args):
    return installer("install-gate.sh", *(args or ("--listen", "10.77.0.1:18098", "--board", "10.77.0.2")), "install")


class F2Install(unittest.TestCase):
    def test_firewall_blocks_the_wan_set_before_the_accept_and_the_door_expires(self):
        for name, site in (("ms02", ""), ("rock5b", SITE)):
            out, files = dry_install(name, site)
            self.assertEqual(out.returncode, 0, out.stderr)
            rules = files["walls.nft"]
            reject = rules.index('meta skuid "ha-proxy" ip daddr @home_wan counter reject')
            accept = rules.index('meta skuid "ha-proxy" tcp dport @web_open accept')
            self.assertLess(reject, accept)
            self.assertNotIn("tcp dport { 80, 443 } accept", rules)
            self.assertIn("OnUnitActiveSec=5min", files["home-agent-wan.timer"])
            self.assertIn("PROXY_WAN_FILE=", files["home-agent-proxy.service"])

    def test_board_also_keeps_roots_own_traffic_from_the_wan_address(self):
        _, files = dry_install("rock5b", SITE)
        everyone = files["walls.nft"].split('meta skuid "ha-proxy" counter reject')[1]
        self.assertIn("ip daddr @home_wan counter reject", everyone)
        self.assertIn("ip daddr @special4 counter reject", everyone)


# ---- F3: qemu-img never as root, format never guessed ---------------------------------------------------------

class F3QemuImg(unittest.TestCase):
    def snap(self, uid, disk_is_link=False, args="-c pre-x"):
        with tempfile.TemporaryDirectory() as folder:
            disk = os.path.join(folder, "disk.qcow2")
            if disk_is_link:
                os.symlink("/etc/passwd", disk)
            else:
                open(disk, "w").close()
            tool = os.path.join(folder, "qemu-img")
            with open(tool, "w") as fh:
                fh.write('#!/bin/sh\necho "TOOL $*"\n')
            os.chmod(tool, 0o755)
            script = ('. "%s/host/lib.sh"; id() { echo %d; }; runuser() { shift 3; echo "AS-VM-USER"; "$@"; }; snap %s'
                      % (ROOT, uid, args))
            return subprocess.run(["bash", "-c", script], capture_output=True, text=True,
                                  env={"PATH": os.environ["PATH"], "HA_ENV": "/nonexistent", "HA_STATE": folder,
                                       "HA_QEMU_IMG": tool})

    def test_root_drops_to_the_vm_user_and_pins_qcow2(self):
        out = self.snap(0)
        self.assertIn("AS-VM-USER", out.stdout, out.stderr)
        self.assertRegex(out.stdout, r"TOOL snapshot --image-opts -c pre-x driver=qcow2,file\.driver=file,")

    def test_symlinked_disk_is_refused(self):
        out = self.snap(1000, disk_is_link=True)
        self.assertNotEqual(out.returncode, 0)
        self.assertNotIn("TOOL", out.stdout)

    def test_no_unpinned_or_direct_call_is_left(self):
        for parts in (("host", "ha"), ("loop", "improve.py"), ("root", "install.sh")):
            self.assertNotRegex(read(*parts), r'QEMU_IMG"?\s+snapshot|qemu-img",?\s*"?snapshot', parts)
        mkvm = read("host", "mkvm.sh")
        self.assertIn("convert -f qcow2 -O qcow2", mkvm)
        self.assertIn("resize -f qcow2", mkvm)

    def test_improve_unit_is_hardened(self):
        _, files = dry_install("ms02")
        unit = files["home-agent-improve.service"]
        for line in ("NoNewPrivileges=yes", "ProtectSystem=strict", "ProtectHome=yes",
                     "CapabilityBoundingSet=CAP_SETUID CAP_SETGID", "ReadWritePaths=/var/lib/home-agent"):
            self.assertIn(line, unit)
        self.assertIn("HA_VM_USER=ha-vm", files["home-agent.env"])

    @unittest.skipUnless(shutil.which(os.environ.get("HA_QEMU_IMG", "qemu-img")), "no qemu-img here")
    def test_real_qemu_img_refuses_a_disk_that_is_not_qcow2(self):
        tool = os.environ.get("HA_QEMU_IMG", "qemu-img")
        with tempfile.TemporaryDirectory() as folder:
            disk = os.path.join(folder, "disk.qcow2")
            with open(disk, "wb") as fh:
                fh.write(b"\0" * 1048576)
            script = '. "%s/host/lib.sh"; id() { echo 1000; }; snap -l' % ROOT
            env = {**os.environ, "HA_ENV": "/nonexistent", "HA_STATE": folder, "HA_QEMU_IMG": tool}
            out = subprocess.run(["bash", "-c", script], capture_output=True, text=True, env=env)
            self.assertNotEqual(out.returncode, 0)
            self.assertIn("not in qcow2", out.stderr)

    def test_receipts_lose_invisible_and_direction_characters(self):
        improve = load("improve_f3", "loop", "improve.py")
        self.assertEqual(improve.clean("a‮b​c⁦d﻿e\x1bf\ng"), "abcdef\ng")


# ---- F4: pauses reach the agent wherever it runs, and doubt means paused --------------------------------------

class Router(http.server.BaseHTTPRequestHandler):
    slots, seen = [{"is_processing": False}], []

    def log_message(self, *a):
        pass

    def send(self, obj, status=200):
        body = json.dumps(obj).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        Router.seen.append((self.path, dict(self.headers)))
        if self.path == "/v1/models":
            return self.send({"data": [{"id": "m", "status": {"value": "loaded"}}]})
        if Router.slots is None:
            return self.send({"error": "no"}, 500)
        return self.send(Router.slots)

    def do_POST(self):
        self.rfile.read(int(self.headers["Content-Length"]))
        Router.seen.append((self.path, dict(self.headers)))
        self.send({"choices": [{"message": {"content": "hi"}}]})


KEY = "k-" + "0123456789abcdef" * 2           # the router's
BOARD_KEY = "b" + "fedcba9876543210" * 2      # the board's own


class GateCase(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        Router.slots, Router.seen = [{"is_processing": False}], []
        self.router = self.start(http.server.ThreadingHTTPServer(("127.0.0.1", 0), Router))

    def start(self, server):
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        return server

    def key_file(self, name, key):
        path = os.path.join(self.dir.name, name)
        with open(path, "w") as fh:
            fh.write(key + "\n")
        return path

    def settings(self, **env):
        settings = {"GATE_SOCKET": os.path.join(self.dir.name, "g.sock"),
                    "GATE_UPSTREAM": "http://127.0.0.1:%d" % self.router.server_port, "GATE_BUSY_WAIT_S": "0.1"}
        settings.update(env)
        return settings

    def make_gate(self, **env):
        config = gate.Config(self.settings(**env))
        server = self.start(gate.serve(config))
        self.where = server.server_address

    def board_gate(self, **env):
        """The gate as the router host runs it for a board: a TCP address and the board's key."""
        self.make_gate(GATE_LISTEN="127.0.0.1:0", GATE_CLIENT_KEY_FILE=self.key_file("client.key", BOARD_KEY), **env)

    def call(self, method="POST", path="/v1/chat/completions", headers=None):
        conn = http.client.HTTPConnection("gate", timeout=20)
        if isinstance(self.where, str):
            conn.sock = socket.socket(socket.AF_UNIX)
            conn.sock.settimeout(20)
            conn.sock.connect(self.where)
        else:
            conn.sock = socket.create_connection(self.where, timeout=20)
        conn.request(method, path, json.dumps({"messages": []}) if method == "POST" else None, headers or {})
        response = conn.getresponse()
        self.last = (str(response.headers), response.read().decode())
        conn.close()
        return response.status

    def chat(self, headers=None):
        return self.call(headers=headers)


class F4Pause(GateCase):
    def watch(self, flag):
        env = {"PATH": os.environ["PATH"], "HA_CONTROL": self.dir.name, "HA_PAUSE_FLAGS": flag, "HA_VM_ACTIVE": "false"}
        subprocess.run(["bash", os.path.join(ROOT, "host", "yield-watch.sh"), "--once"], env=env, check=True,
                       capture_output=True, timeout=30)

    def test_a_window_on_the_router_host_stops_a_boards_requests(self):
        flag = os.path.join(self.dir.name, "PROD-LLAMA-OFFLINE")
        self.board_gate(GATE_PAUSE_FILES=os.path.join(self.dir.name, "PAUSED-window"),
                        GATE_HEARTBEAT_FILE=os.path.join(self.dir.name, "watch-alive"))
        key = {"Authorization": "Bearer " + BOARD_KEY}
        self.watch(flag)
        self.assertEqual(self.chat(key), 200)
        open(flag, "w").close()
        self.watch(flag)
        self.assertEqual(self.chat(key), 503)
        os.remove(flag)
        self.watch(flag)
        self.assertEqual(self.chat(key), 200)

    def test_the_boards_gate_is_installed_beside_the_pause_files(self):
        out, files = edge_gate()
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertIn("HA_PAUSE_FLAGS=" + profile("ms02")["HA_PAUSE_FLAGS"], files["gate.env"])
        unit = files["home-agent-edge-gate.service"]
        self.assertIn("GATE_PAUSE_FILES=/var/lib/home-agent-edge/PAUSED:/var/lib/home-agent-edge/PAUSED-window", unit)
        self.assertIn("GATE_HEARTBEAT_FILE=/var/lib/home-agent-edge/watch-alive", unit)
        self.assertIn("host/yield-watch.sh", files["home-agent-edge-yield.service"])

    def test_dead_watcher_is_not_clear(self):
        beat = os.path.join(self.dir.name, "watch-alive")
        self.make_gate(GATE_HEARTBEAT_FILE=beat)
        self.assertEqual(self.chat(), 503)
        open(beat, "w").close()
        self.assertEqual(self.chat(), 200)
        os.utime(beat, (time.time() - 600,) * 2)
        self.assertEqual(self.chat(), 503)

    def test_unknown_slot_state_counts_as_busy(self):
        self.make_gate()
        for slots in (None, {"error": 1}, [{}]):
            Router.slots = slots
            self.assertEqual(self.chat(), 503, slots)
        Router.slots = [{"is_processing": False}]
        self.assertEqual(self.chat(), 200)


# ---- F5: the router key, and the path to the router -----------------------------------------------------------

class F5Key(GateCase):
    def test_key_goes_up_only_and_the_vm_headers_never_do(self):
        self.make_gate(GATE_UPSTREAM_KEY_FILE=self.key_file("router.key", KEY))
        self.assertEqual(self.chat({"Authorization": "Bearer forged", "X-Api-Key": "forged"}), 200)
        self.assertTrue(Router.seen)
        for _, headers in Router.seen:
            self.assertEqual(headers.get("Authorization"), "Bearer " + KEY)
            self.assertNotIn("forged", json.dumps(headers))
        self.assertNotIn(KEY, "".join(self.last))

    def test_a_board_needs_its_own_key_for_everything(self):
        self.board_gate(GATE_UPSTREAM_KEY_FILE=self.key_file("router.key", KEY))
        for headers in (None, {"Authorization": "Bearer " + KEY}, {"Authorization": "Bearer " + BOARD_KEY + "x"},
                        {"Authorization": BOARD_KEY}):
            for method, path in (("POST", "/v1/chat/completions"), ("GET", "/v1/models"), ("GET", "/health"),
                                 ("POST", "/models/load")):
                self.assertEqual(self.call(method, path, headers), 401, (method, path, headers))
        self.assertEqual(Router.seen, [])
        good = {"Authorization": "Bearer " + BOARD_KEY}
        self.assertEqual(self.chat(good), 200)
        self.assertEqual(self.call("POST", "/models/load", good), 403)
        for _, headers in Router.seen:
            self.assertEqual(headers.get("Authorization"), "Bearer " + KEY)

    def test_the_gate_never_listens_on_every_interface_or_without_a_key(self):
        good = self.key_file("client.key", BOARD_KEY)
        for listen in ("0.0.0.0:18098", ":18098", "gatehost:18098", "10.0.0.1"):
            with self.assertRaises(SystemExit, msg=listen):
                gate.Config(self.settings(GATE_LISTEN=listen, GATE_CLIENT_KEY_FILE=good))
        for key in ("", "/nonexistent", self.key_file("short.key", "abc")):
            with self.assertRaises(SystemExit, msg=key):
                gate.Config(self.settings(GATE_LISTEN="127.0.0.1:0", GATE_CLIENT_KEY_FILE=key))


class F5Install(unittest.TestCase):
    def test_the_board_reaches_only_the_gate_through_the_tunnel_and_never_holds_the_router_key(self):
        out, files = dry_install("rock5b", SITE)
        self.assertEqual(out.returncode, 0, out.stderr)
        rules = files["walls.nft"]
        self.assertIn('meta skuid "hermes" oifname "wg-ha" ip daddr 10.77.0.1 tcp dport 18098 accept', rules)
        self.assertNotIn("18000", rules)
        self.assertNotIn("router.key", "".join(files.values()))
        self.assertIn("would refuse", out.stdout)  # no tunnel and no key on this machine

    def test_the_router_host_closes_what_the_router_cannot_see(self):
        _, files = edge_gate()
        rules = files["walls.nft"]
        accept = rules.index('iifname "wg-ha" ip saddr 10.77.0.2 ip daddr 10.77.0.1 tcp dport 18098 accept')
        self.assertLess(accept, rules.index('iifname "wg-ha" counter drop'))
        forward = rules.split("chain forward {")[1].split("}")[0]
        self.assertIn('iifname "wg-ha" counter drop', forward)
        unit = files["home-agent-edge-gate.service"]
        for line in ("GATE_LISTEN=10.77.0.1:18098", "LoadCredential=client.key:/etc/home-agent-edge/client.key",
                     "GATE_CLIENT_KEY_FILE=%d/client.key", "NoNewPrivileges=yes"):
            self.assertIn(line, unit)
        out, _ = edge_gate("--listen", "0.0.0.0:18098", "--board", "10.77.0.2")
        self.assertNotEqual(out.returncode, 0)

    def test_clear_text_to_another_machine_is_refused(self):
        out, _ = dry_install("ms02", "HA_ROUTER_IP=192.0.2.9\n")
        self.assertIn("cross the network in clear text", out.stdout)


# ---- F6: the browser's own background calls -------------------------------------------------------------------

class F6Browser(unittest.TestCase):
    def test_policy_is_installed_and_complete(self):
        policy = json.loads(read("guest", "chromium-policy.json"))
        for key, value in {"ComponentUpdatesEnabled": False, "BrowserSignin": 0, "SyncDisabled": True,
                           "MetricsReportingEnabled": False, "UrlKeyedAnonymizedDataCollectionEnabled": False,
                           "SafeBrowsingProtectionLevel": 0, "SearchSuggestEnabled": False,
                           "NetworkPredictionOptions": 2, "SpellCheckServiceEnabled": False,
                           "TranslateEnabled": False, "BackgroundModeEnabled": False, "PasswordManagerEnabled": False,
                           "AutofillAddressEnabled": False, "AutofillCreditCardEnabled": False,
                           "PromotionsEnabled": False, "EncryptedClientHelloEnabled": False}.items():
            self.assertEqual(policy.get(key), value, key)
        self.assertIn("/etc/chromium/policies/managed/home-agent.json", read("guest", "provision.sh"))
        service = read("guest", "ha-browser.service")
        self.assertIn("--gaia-url=http://127.0.0.1:9", service)
        self.assertIn("--component-updater=url-source=http://127.0.0.1:9/", service)

    def test_proxy_backstop_refuses_the_background_hosts(self):
        for name in ("ms02", "rock5b"):
            patterns = [p for p in profile(name)["HA_DENY_BACKGROUND"].split(",")]
            for host in ("accounts.google.com", "clients2.google.com", "clients6.google.com", "update.googleapis.com",
                         "edgedl.me.gvt1.com", "optimizationguide-pa.googleapis.com", "safebrowsing.googleapis.com",
                         "content-autofill.googleapis.com"):
                self.assertTrue(egress.denied_name(host, patterns), host)
            for host in ("www.google.com", "docs.google.com", "storage.googleapis.com"):
                self.assertFalse(egress.denied_name(host, patterns), host)
        for name, site in (("ms02", ""), ("rock5b", SITE)):
            _, files = dry_install(name, site)
            self.assertIn("clients*.google.com", files["home-agent-proxy.service"])


# ---- F7: the exam stays off the agent's machine (the exam itself is in test_loop.py) --------------------------

class F7RefereeDoor(unittest.TestCase):
    def door(self, request, active=True, data=""):
        with tempfile.TemporaryDirectory() as folder:
            fakes = {"systemctl": 'case "$1" in is-active) exit %d ;; *) echo "SYSTEMCTL $*" ;; esac' % (not active),
                     "runuser": 'echo "RUNUSER $*"; cat', "journalctl": 'echo "x egress ALLOW a:443"'}
            for name, body in fakes.items():
                with open(os.path.join(folder, name), "w") as fh:
                    fh.write("#!/bin/sh\n%s\n" % body)
                os.chmod(os.path.join(folder, name), 0o755)
            return subprocess.run(["bash", os.path.join(ROOT, "host", "referee-door.sh"), request], input=data,
                                  capture_output=True, text=True, timeout=30,
                                  env={"PATH": folder + ":" + os.environ["PATH"], "HA_ENV": "/nonexistent"})

    def test_commands_run_as_the_agents_user_and_state_is_told(self):
        out = self.door("exec", data="id")
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertEqual(out.stdout, "RUNUSER -u hermes -- bash -s\nid")
        self.assertEqual(self.door("paused").stdout.strip(), "no")
        self.assertEqual(self.door("paused", active=False).stdout.strip(), "yes")
        self.assertIn("SYSTEMCTL stop ha-hermes ha-browser", self.door("stop").stdout)
        self.assertIn("egress ALLOW", self.door("egress 100").stdout)

    def test_nothing_else_gets_through(self):
        for bad in ("id", "", "paused; id", "paused $(id)", "stop now", "stop sshd", "exec id", "egress now",
                    "snapshot list", "paused\nid", "ask a b c"):
            out = self.door(bad)
            self.assertNotEqual(out.returncode, 0, repr(bad))
            self.assertNotRegex(out.stdout, "uid=|SYSTEMCTL|RUNUSER", repr(bad))

    def test_no_self_improvement_where_there_is_no_way_back(self):
        improve = load("improve_f7", "loop", "improve.py")
        with tempfile.TemporaryDirectory() as folder:
            open(os.path.join(folder, "IMPROVE-ON"), "w").close()
            with mock.patch.dict(os.environ, {"HA_AGENT": "ssh:ha-referee@board", "HA_CONTROL": folder,
                                              "HA_RECEIPTS": folder}), \
                    mock.patch.object(improve, "door", side_effect=AssertionError("the board was touched")), \
                    mock.patch("sys.stdout", new_callable=io.StringIO):
                self.assertEqual(improve.main(["improve.py", "cycle"]), 1)
                self.assertEqual(improve.main(["improve.py", "rollback", "pre-20261207T000000Z"]), 1)

    def test_the_exam_is_not_installed_on_the_board_and_needs_no_root(self):
        out, files = dry_install("rock5b", SITE)
        self.assertNotRegex(out.stdout, r"cp -r \S+/loop ")
        self.assertNotIn("home-agent-improve.service", files)
        self.assertNotRegex(read("loop", "exam", "tasks.py"), r"systemd-run|systemctl")


class F7SudoOnTheWire(unittest.TestCase):
    def test_every_sudo_is_written_first_or_nothing_runs(self):
        _, files = dry_install("rock5b", SITE)
        rules = files["home-agent-agent"]
        for part in ('logfile="/dev/ttyFIQ0"', "!ignore_logfile_errors", "log_subcmds", "loglinelen=0",
                     "hermes ALL=(ALL:ALL) NOPASSWD:NOSETENV: ALL"):
            self.assertIn(part, rules)

    def test_the_referee_keeps_every_line_and_flags_wall_changes(self):
        wire = (b"[    1.0] mount: resolved nft\r\n"
                b"Dec  8 : hermes : PWD=/ ; USER=root ; COMMAND=/usr/bin/apt-get update\r\n"
                b"Dec  8 : hermes : PWD=/ ; USER=root ; COMMAND=/usr/sbin/nft flush ruleset\r\n"
                b"Dec  8 : hermes : PWD=/ ; USER=root ; COMMAND=/bin/bash\r\n"
                b"hidden\x1b[2Ktext\r\n")
        said = io.StringIO()
        with tempfile.TemporaryDirectory() as folder:
            serial_log.keep(folder, io.BytesIO(wire), say=said)
            with open(os.path.join(folder, "serial.log")) as fh:
                kept = fh.read().splitlines()
            with open(os.path.join(folder, "alerts.log")) as fh:
                alerts = fh.read()
        self.assertEqual(len(kept), 5)
        self.assertRegex(kept[0], r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ \[")
        self.assertNotIn("\x1b", "".join(kept))
        self.assertEqual(len(alerts.splitlines()), 3)  # every sudo alerts, routine ones too (r3 B1)
        self.assertIn("nft flush ruleset", alerts)
        self.assertIn("COMMAND=/bin/bash", alerts)
        self.assertEqual(said.getvalue().count("ALERT"), 3)


# ---- F8 and F9: another host, another architecture, less memory -----------------------------------------------

class F8Port(unittest.TestCase):
    def cmdline(self, **env):
        with tempfile.TemporaryDirectory() as folder:
            out = subprocess.run(["bash", os.path.join(ROOT, "host", "vm.sh"), "cmdline"], capture_output=True,
                                 text=True, env={"PATH": os.environ["PATH"], "HA_STATE": folder, **env})
        self.assertEqual(out.returncode, 0, out.stderr)
        return out.stdout.replace("\\", "")

    def test_test_bed_command_line(self):
        line = self.cmdline(HA_ACCEL="kvm")
        for part in ("qemu-system-x86_64", "-machine q35,accel=kvm", "restrict=on", "virtio-net-pci,netdev=n0,romfile="):
            self.assertIn(part, line)
        self.assertIn("-machine q35,smm=off", self.cmdline(HA_ACCEL="tcg"))

    def test_the_board_has_no_vm_and_the_agent_is_an_ordinary_user(self):
        out, files = dry_install("rock5b", SITE)
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertNotRegex(out.stdout, r"qemu|mkvm|home-agent-vm")
        self.assertIn("useradd --create-home --user-group --shell /bin/bash hermes", out.stdout)
        if os.uname().machine != "aarch64":
            self.assertIn("profile rock5b is for aarch64", out.stdout)
        self.assertIn("HA_HOST_NAME=rock5b", files["home-agent.env"])
        self.assertNotIn("/home/sebastian", "".join(files.values()))
        unit = read("rock5b", "ha-hermes.service")
        self.assertIn("User=@USER@", unit)
        self.assertNotIn("HERMES_ALLOW_ROOT_GATEWAY", unit)
        self.assertIn("HA_API_BIND=127.0.0.1", read("root", "install-bare.sh"))

    def test_the_boards_walls(self):
        _, files = dry_install("rock5b", SITE)
        rules = files["walls.nft"]
        agents = 'meta skuid { "hermes", "browser" } '
        order = [rules.index(agents + 'oifname "lo" meta l4proto { tcp, udp } th dport 53 counter reject'),
                 rules.index(agents + 'oifname "lo" accept'), rules.index('meta skuid "hermes" oifname "wg-ha"'),
                 rules.index(agents + "counter reject")]
        self.assertEqual(order, sorted(order))
        # The tunnel's outer packets carry the sender's user id: they must pass before any user rule rejects.
        self.assertLess(rules.index("ip daddr 192.168.1.10 udp dport 51820 accept"), rules.index(agents))
        proxy = files["home-agent-proxy.service"]
        self.assertIn("PROXY_LISTEN=127.0.0.1:3128", proxy)
        self.assertIn("IPAddressAllow=127.0.0.1/32 127.0.0.53/32", proxy)
        self.assertIn("disable_ipv6 = 1", files["90-home-agent.conf"])

    def test_the_proxy_never_listens_for_the_network(self):
        self.assertEqual(egress.loopback_address("127.0.0.1:3128"), ("127.0.0.1", 3128))
        for bad in ("0.0.0.0:3128", "10.0.0.5:3128", "host:3128", "3128"):
            with self.assertRaises(SystemExit, msg=bad):
                egress.loopback_address(bad)

    def test_the_board_needs_its_site_values(self):
        for site in ("", "HA_GATE_IP=10.77.0.1\n", "HA_WG_ENDPOINT=192.168.1.10:51820\n"):
            out, _ = dry_install("rock5b", site)
            self.assertNotEqual(out.returncode, 0, site)

    def test_a_full_disk_stops_an_install_but_not_a_dry_run(self):
        with tempfile.TemporaryDirectory() as folder:
            with open(os.path.join(folder, "df"), "w") as fh:
                fh.write("#!/bin/sh\necho Use%\necho 95%\n")
            os.chmod(os.path.join(folder, "df"), 0o755)
            with mock.patch.dict(os.environ, {"PATH": folder + ":" + os.environ["PATH"]}):
                for name, site in (("ms02", ""), ("rock5b", SITE)):
                    out, files = dry_install(name, site)
                    self.assertIn("would refuse: / is 95% full", out.stdout)
                    self.assertIn("walls.nft", files)

    def test_profile_is_required(self):
        out = subprocess.run(["bash", os.path.join(ROOT, "root", "install.sh"), "install"], capture_output=True,
                             text=True, env={"PATH": os.environ["PATH"]})
        self.assertNotEqual(out.returncode, 0)

    def test_provisioning_takes_the_uv_build_for_its_own_architecture(self):
        script = read("guest", "provision.sh")
        self.assertIn("aarch64) UV_ARCH=aarch64; UV_SHA256=", script)
        self.assertNotIn("uv-x86_64-unknown-linux-gnu.tar.gz", script)


class F9Memory(unittest.TestCase):
    def tick(self, folder, available_gb, values):
        meminfo = os.path.join(folder, "meminfo")
        with open(meminfo, "w") as fh:
            fh.write("MemAvailable: %d kB\n" % int(available_gb * 1048576))
        env = {"PATH": os.environ["PATH"], "HA_CONTROL": folder, "HA_PAUSE_FLAGS": os.path.join(folder, "none"),
               "HA_VM_ACTIVE": "false", "HA_MEMINFO": meminfo, "HA_MIN_AVAIL_GB": values["HA_MIN_AVAIL_GB"],
               "HA_RESUME_EXTRA_GB": values["HA_RESUME_EXTRA_GB"]}
        subprocess.run(["bash", os.path.join(ROOT, "host", "yield-watch.sh"), "--once"], env=env, check=True,
                       capture_output=True, timeout=30)
        return os.path.exists(os.path.join(folder, "PAUSED-window"))

    def test_test_bed_pauses_and_comes_back_by_its_own_sizes(self):
        values = profile("ms02")
        low, extra = int(values["HA_MIN_AVAIL_GB"]), int(values["HA_RESUME_EXTRA_GB"])
        with tempfile.TemporaryDirectory() as folder:
            self.assertFalse(self.tick(folder, low + 1, values))
            self.assertTrue(self.tick(folder, low - 1, values))
            self.assertTrue(self.tick(folder, low + extra - 1, values), "resumed without room for the guest")
            self.assertFalse(self.tick(folder, low + extra + 1, values), "never comes back")

    def test_8gb_board_leaves_room_for_the_npu_models(self):
        values = profile("rock5b")
        caps = int(values["HA_AGENT_MEM_MAX"].rstrip("G")) + int(values["HA_BROWSER_MEM_MAX"].rstrip("G"))
        self.assertLessEqual(caps, 5)
        self.assertNotIn("HA_MEM", values)
        self.assertIn("MemoryMax=@MEM_MAX@", read("rock5b", "ha-hermes.service"))
        self.assertIn("HA_BROWSER_MEM_MAX", read("guest", "provision.sh"))


if __name__ == "__main__":
    unittest.main()
