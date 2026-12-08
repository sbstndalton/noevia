"""One group per finding of the second security review (R1-...). Offline: fake firewall tools, fake router, fake
names. Nothing here touches a real network beyond loopback, and the installers are only run dry (or run far enough
to see them refuse)."""

import errno
import http.client
import http.server
import io
import json
import os
import re
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest import mock

import test_fixes as base
import test_kits as kits

ROOT = base.ROOT
sys.path.insert(0, os.path.join(ROOT, "pi5-referee"))
import plug  # noqa: E402
import refconf  # noqa: E402
import watchdog  # noqa: E402

gate = base.gate
serial_log = base.serial_log
alarm = kits.alarm
read = base.read


def write(path, text, mode=None):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as fh:
        fh.write(text)
    if mode is not None:
        os.chmod(path, mode)
    return path


class Fakes(unittest.TestCase):
    """A folder of stand-in programs placed first on PATH; each can log what it was asked."""

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = tmp.name
        self.bin = os.path.join(self.dir, "bin")
        os.makedirs(self.bin)

    def path(self, *parts):
        return os.path.join(self.dir, *parts)

    def fake(self, name, body):
        write(os.path.join(self.bin, name), "#!/bin/bash\n" + body + "\n", 0o755)

    def env(self, **extra):
        return {"PATH": self.bin + ":" + os.environ["PATH"] + ":/usr/sbin:/sbin", "FAKE_DIR": self.dir, **extra}

    def sh(self, *args, **extra):
        return subprocess.run(["bash", *args], capture_output=True, text=True, timeout=120, env=self.env(**extra))

    def calls(self, name="calls"):
        try:
            with open(self.path(name)) as fh:
                return fh.read().splitlines()
        except FileNotFoundError:
            return []


def run_lines(stdout):
    """The commands a dry run says it would run."""
    return [line[2:] for line in stdout.splitlines() if line.startswith("+ ")]


# ---- R1: the tunnel exists only with its firewall -------------------------------------------------------------

class R1TunnelWall(Fakes):
    def guard(self, listed, reload_works=True):
        write(self.path("table"), listed or "")
        write(self.path("rules"), base.edge_gate()[1]["walls.nft"])
        self.fake("nft", 'echo "nft $*" >> "$FAKE_DIR/calls"\n'
                  'case "$1" in list) [ -s "$FAKE_DIR/table" ] && cat "$FAKE_DIR/table" || exit 1 ;;\n'
                  '-f) %s ;; esac' % ('cp "$2" "$FAKE_DIR/table"' if reload_works else "exit 1"))
        self.fake("ip", 'echo "ip $*" >> "$FAKE_DIR/calls"')
        return self.sh(os.path.join(ROOT, "host", "edge-guard.sh"), "--once", HA_EDGE_WG="wg-ha",
                       HA_EDGE_RULES=self.path("rules"))

    def test_a_loaded_table_is_left_alone_with_or_without_counters(self):
        rules = base.edge_gate()[1]["walls.nft"]
        for listed in (rules, rules.replace("counter drop", "counter packets 7 bytes 420 drop")):
            self.assertEqual(self.guard(listed).returncode, 0)
        self.assertEqual({c.split()[1] for c in self.calls()}, {"list"})

    def test_a_flushed_ruleset_is_loaded_again(self):
        out = self.guard("")
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertIn("nft -f " + self.path("rules"), self.calls())
        self.assertNotIn("ip link set dev wg-ha down", self.calls())
        self.assertIn("ALERT", out.stderr)

    def test_if_it_cannot_be_loaded_the_tunnel_goes_down(self):
        for listed in ("", "table inet home_agent_edge {\n}\n"):  # gone, or a table of that name with no drops
            out = self.guard(listed, reload_works=False)
            self.assertNotEqual(out.returncode, 0)
            self.assertIn("ip link set dev wg-ha down", self.calls(), listed)
            os.remove(self.path("calls"))

    def test_units_tie_the_tunnel_to_the_table(self):
        out, files = base.edge_gate()
        self.assertEqual(out.returncode, 0, out.stderr)
        walls = files["home-agent-edge-walls.service"]
        for line in ("PartOf=nftables.service", "ReloadPropagatedFrom=nftables.service",
                     "ExecReload=/usr/sbin/nft -f /etc/home-agent-edge/walls.nft"):
            self.assertIn(line, walls)
        tied = files["home-agent-edge.conf"]
        for line in ("BindsTo=home-agent-edge-walls.service", "Requires=home-agent-edge-walls.service",
                     "After=home-agent-edge-walls.service", "ExecStartPre=/usr/sbin/nft list table inet home_agent_edge",
                     "Wants=home-agent-edge-guard.service"):
            self.assertIn(line, tied)
        self.assertIn("+ write /etc/systemd/system/wg-quick@wg-ha.service.d/home-agent-edge.conf", out.stdout)
        self.assertIn("host/edge-guard.sh", files["home-agent-edge-guard.service"])
        lines = run_lines(out.stdout)
        walls_up = lines.index("systemctl restart home-agent-edge-walls home-agent-edge-guard")
        self.assertLess(walls_up, lines.index("systemctl restart wg-quick@wg-ha"))
        self.assertIn("PostUp = nft list table inet home_agent_edge", read("rock5b", "wg-ha.ms02.example"))

    def test_rollback_takes_the_tunnel_down_before_its_walls(self):  # also R19
        out = self.sh(os.path.join(ROOT, "root", "install-gate.sh"), "rollback")
        self.assertEqual(out.returncode, 0, out.stderr)
        lines = run_lines(out.stdout)
        tunnel = lines.index("systemctl disable --now wg-quick@wg-ha")
        self.assertLess(tunnel, lines.index("systemctl disable --now home-agent-edge-walls"))
        self.assertLess(tunnel, lines.index("nft delete table inet home_agent_edge"))
        self.assertIn("rm -f /etc/home-agent-edge/client.key", lines)


# ---- R2: nothing in a message can make the router fetch anything ----------------------------------------------

class BodyRouter(base.Router):
    bodies = []

    def do_POST(self):
        BodyRouter.bodies.append(json.loads(self.rfile.read(int(self.headers["Content-Length"]))))
        self.send({"choices": [{"message": {"content": "hi"}}]})


PNG = "data:image/png;base64,iVBORw0KGgo="
HOME_URLS = (
    "http://10.69.0.130/secret", "http://192.168.1.1/", "http://127.0.0.1:18000/models/unload", "http://[::1]/x",
    "http://2130706433/", "http://0x7f000001/", "http://127.1/", "https://printer.local/a.png",
    "http://169.254.169.254/latest", "HTTP://10.0.0.1/", "//10.0.0.1/x", "file:///etc/passwd", "ftp://10.0.0.1/x",
    "https://example.com/public.png",
)


class R2Images(base.GateCase):
    def setUp(self):
        super().setUp()
        BodyRouter.bodies = []
        self.router = self.start(http.server.ThreadingHTTPServer(("127.0.0.1", 0), BodyRouter))
        patch = mock.patch.object(gate.sys, "stderr", io.StringIO())
        patch.start()
        self.addCleanup(patch.stop)
        self.make_gate()

    def send(self, body):
        conn = http.client.HTTPConnection("gate", timeout=20)
        conn.sock = base.socket.socket(base.socket.AF_UNIX)
        conn.sock.settimeout(20)
        conn.sock.connect(self.where)
        conn.request("POST", "/v1/chat/completions", json.dumps(body))
        response = conn.getresponse()
        out = response.status, response.read().decode()
        conn.close()
        return out

    def image(self, url, role="user", as_string=False):
        part = {"type": "image_url", "image_url": url if as_string else {"url": url}}
        return {"messages": [{"role": role, "content": [{"type": "text", "text": "look"}, part]}]}

    def test_no_address_of_any_kind_reaches_the_router(self):
        for url in HOME_URLS + (" " + PNG, "data:text/html;base64,AAAA", "data:image/png,http://10.0.0.1/",
                                "Data:image/png;base64,AAAA", PNG + " http://10.0.0.1/"):
            for role, as_string in (("user", False), ("user", True), ("tool", False), ("assistant", False)):
                status, text = self.send(self.image(url, role, as_string))
                self.assertEqual(status, 400, (url, role, as_string))
                self.assertNotIn("10.", text)
        self.assertEqual(BodyRouter.bodies, [])

    def test_a_redirect_is_never_followed_because_nothing_is_fetched(self):
        hits = []

        class Redirect(http.server.BaseHTTPRequestHandler):
            def log_message(self, *a):
                pass

            def do_GET(self):
                hits.append(self.path)
                self.send_response(302)
                self.send_header("Location", "http://10.69.0.130/secret")
                self.end_headers()

        server = self.start(http.server.ThreadingHTTPServer(("127.0.0.1", 0), Redirect))
        self.assertEqual(self.send(self.image("http://127.0.0.1:%d/ok.png" % server.server_port))[0], 400)
        self.assertEqual((hits, BodyRouter.bodies), ([], []))

    def test_other_content_kinds_and_remote_schemas_are_refused(self):
        for part in ({"type": "input_audio", "input_audio": {"data": "http://10.0.0.1/"}},
                     {"type": "file", "file": {"file_data": "http://10.0.0.1/"}},
                     {"type": "video_url", "video_url": {"url": "http://10.0.0.1/"}}, "just a string", {}):
            self.assertEqual(self.send({"messages": [{"role": "user", "content": [part]}]})[0], 400, part)
        remote = {"type": "object", "properties": {"a": {"$ref": "https://10.0.0.1/s.json"}}}
        for extra in ({"tools": [{"type": "function", "function": {"name": "f", "parameters": remote}}]},
                      {"response_format": {"type": "json_schema", "json_schema": {"schema": remote}}}):
            self.assertEqual(self.send({"messages": [], **extra})[0], 400, extra)
        self.assertEqual(BodyRouter.bodies, [])

    def test_what_an_agent_really_sends_still_arrives(self):
        calls = [{"id": "c1", "type": "function", "function": {"name": "f", "arguments": '{"u": "http://x"}'}}]
        schema = {"type": "object", "properties": {"a": {"$ref": "#/$defs/x"}}, "$defs": {"x": {"type": "string"}}}
        body = {"messages": [{"role": "system", "content": "see http://10.0.0.1/ (text is only text)"},
                             {"role": "assistant", "content": None, "tool_calls": calls},
                             {"role": "tool", "tool_call_id": "c1", "content": "done"},
                             {"role": "user", "content": [{"type": "image_url", "image_url": {"url": PNG}}],
                              "model": "other", "id_slot": 3, "image_url": "http://10.0.0.1/"}],
                "tools": [{"type": "function", "function": {"name": "f", "parameters": schema}}]}
        self.assertEqual(self.send(body)[0], 200)
        sent = BodyRouter.bodies[0]["messages"]
        self.assertEqual(sent[0], body["messages"][0])
        self.assertEqual(sent[1]["tool_calls"], calls)
        self.assertEqual(sent[2], body["messages"][2])
        self.assertEqual(sent[3], {"role": "user", "content": [{"type": "image_url", "image_url": {"url": PNG}}]})


# ---- R3: no proof of the router, no agent ---------------------------------------------------------------------

AGENT_NET = {"HA_AGENT_SUBNET": "10.40.0.0/24", "HA_AGENT_GATEWAY": "10.40.0.1", "HA_WG_INTERFACE": "wg-ha"}
GOOD_ADDR = "1: lo inet 127.0.0.1/8 scope host lo\n2: end0 inet 10.40.0.10/24 scope global end0\n" \
            "3: wg-ha inet 10.77.0.2/32 scope global wg-ha"
GOOD_ROUTE = "default via 10.40.0.1 dev end0 proto dhcp"


class VlanFakes(Fakes):
    def fake_ip(self, addr=GOOD_ADDR, route=GOOD_ROUTE, six=""):
        write(self.path("addr"), addr + "\n" if addr else "")
        write(self.path("route"), route + "\n" if route else "")
        write(self.path("six"), six)
        self.fake("ip", 'case "$*" in "-6 "*) cat "$FAKE_DIR/six" ;; *"scope global"*) grep "scope global" '
                  '"$FAKE_DIR/addr" ;; *"addr show"*) cat "$FAKE_DIR/addr" ;; *"route show default"*) '
                  'cat "$FAKE_DIR/route" ;; esac')


class R3RouterLock(VlanFakes):
    def lib(self, call, **extra):
        return self.sh("-c", '. "$1/host/lib.sh"; ' + call, "-", ROOT, HA_ENV="/nonexistent", **{**AGENT_NET, **extra})

    def test_the_board_must_be_on_the_agent_network_and_nowhere_else(self):
        self.fake_ip()
        self.assertEqual(self.lib("on_agent_vlan").returncode, 0)
        for addr, route in (
                ("2: end0 inet 192.168.1.50/24 scope global end0", "default via 192.168.1.1 dev end0"),
                (GOOD_ADDR + "\n4: usb0 inet 10.69.0.50/24 scope global usb0", GOOD_ROUTE),  # a second card at home
                (GOOD_ADDR, "default via 10.40.0.254 dev end0"),
                (GOOD_ADDR, GOOD_ROUTE + "\ndefault via 192.168.1.1 dev usb0"),
                (GOOD_ADDR, ""), ("", GOOD_ROUTE)):
            self.fake_ip(addr, route)
            out = self.lib("on_agent_vlan")
            self.assertNotEqual(out.returncode, 0, (addr, route, out.stdout))
        self.fake_ip()
        self.assertNotEqual(self.lib("on_agent_vlan", HA_AGENT_SUBNET="").returncode, 0)

    def test_the_pass_record_must_be_recent_private_and_for_this_network(self):
        record = self.path("router-pass")
        call = 'router_pass_problem "%s" %d 86400' % (record, os.getuid())
        self.assertIn("no record", self.lib(call).stdout)

        def put(age, net="10.40.0.0/24", mode=0o600):
            write(record, "t=%d\nsubnet=%s\ngateway=10.40.0.1\n" % (time.time() - age, net), mode)
            os.chmod(record, mode)

        put(60)
        self.assertEqual(self.lib(call).returncode, 0, self.lib(call).stdout)
        for age, net, mode in ((90000, "10.40.0.0/24", 0o600), (-4000, "10.40.0.0/24", 0o600),
                               (60, "192.168.1.0/24", 0o600), (60, "10.40.0.0/24", 0o644)):
            put(age, net, mode)
            self.assertNotEqual(self.lib(call).returncode, 0, (age, net, mode))

    @unittest.skipIf(os.getuid() == 0, "runs the installer as if root, so only where it cannot be")
    def test_switch_on_with_apply_refuses_and_starts_nothing(self):
        self.fake("id", "echo 0")
        self.fake("systemctl", 'echo "systemctl $*" >> "$FAKE_DIR/calls"')
        site = write(self.path("site.conf"), base.SITE)
        script = os.path.join(ROOT, "root", "install-bare.sh")
        for addr, route, why in (("2: end0 inet 192.168.1.50/24 scope global end0", "default via 192.168.1.1 dev e",
                                  "not confirmed on the Agent network"), (GOOD_ADDR, GOOD_ROUTE, "no record of a passed")):
            self.fake_ip(addr, route)
            out = self.sh(script, "--apply", "--profile", "rock5b", "--site", site, "switch-on")
            self.assertNotEqual(out.returncode, 0)
            self.assertIn(why, out.stderr)
            self.assertEqual(self.calls(), [])
            self.assertNotIn("+ ", out.stdout)

    def isolation(self, open_too="", **settings):
        self.fake_ip()
        self.fake("nft", "exit 1")  # the board's own walls are off
        self.fake("systemctl", "exit 3")  # the agent is not running
        self.fake("sysctl", 'case "$1" in -a) echo "net.ipv6.conf.all.disable_ipv6 = 1" ;; '
                  '*) echo "sysctl $*" >> "$FAKE_DIR/calls" ;; esac')
        self.fake("curl", "exit 7")
        # Stands in for every connection attempt: only the gate and the internet answer.
        self.fake("timeout", 'echo "try ${@: -2}" >> "$FAKE_DIR/tried"; case "${@: -2}" in "10.77.0.1 18098"|'
                  '"1.1.1.1 443"%s) exit 0 ;; esac; exit 1' % open_too)
        values = {**AGENT_NET, "HA_GATE_IP": "10.77.0.1", "HA_GATE_PORT": "18098", "HA_REFEREE_IP": "192.168.1.7",
                  "HA_OWNER_IP": "192.168.1.8", "HA_PLUG_IP": "192.168.1.9", "HA_CONTROL": self.path("control"),
                  "HA_WAN_FILE": write(self.path("wan"), "203.0.113.5\n"), "HA_IPV6_WAIT": "0", **settings}
        env = write(self.path("env"), "".join('%s="%s"\n' % kv for kv in values.items()))
        return self.sh(os.path.join(ROOT, "host", "net-isolation-test.sh"), HA_ENV=env)

    def test_a_pass_is_recorded_and_a_fail_removes_the_record(self):
        record = self.path("control", "router-pass")
        out = self.isolation()
        self.assertEqual(out.returncode, 0, out.stdout + out.stderr)
        self.assertEqual(os.stat(record).st_mode & 0o777, 0o600)
        for address in ("192.168.1.7 22", "192.168.1.8 22", "192.168.1.9 80", "10.77.0.1 18000"):  # R12
            self.assertIn("try " + address, self.calls("tried"))
        self.assertIn("sysctl -qw net.ipv6.conf.all.disable_ipv6=0", self.calls())  # R11: on for the test
        self.assertIn("sysctl -qw net.ipv6.conf.all.disable_ipv6=1", self.calls())  # and put back
        out = self.isolation(open_too='|"192.168.1.7 22"')
        self.assertNotEqual(out.returncode, 0)
        self.assertIn("RESULT FAIL", out.stdout)
        self.assertFalse(os.path.exists(record))

    def test_the_test_fails_without_the_referee_address_or_with_ipv6_offered(self):
        out = self.isolation(HA_REFEREE_IP="")
        self.assertIn("HA_REFEREE_IP is not set", out.stdout)
        self.assertNotEqual(out.returncode, 0)
        self.fake_ip = lambda: VlanFakes.fake_ip(self, six="inet6 2001:db8::2/64 scope global\n")
        out = self.isolation()
        self.assertIn("the router offers this board IPv6", out.stdout)
        self.assertFalse(os.path.exists(self.path("control", "router-pass")))


# ---- R4: the board cannot fill the referee, and a full disk stops nothing --------------------------------------

SUDO = b"Dec  8 : hermes : PWD=/ ; USER=root ; COMMAND=/usr/sbin/nft flush ruleset\n"


class R4SerialAndDisk(Fakes):
    def size(self, prefix):
        return sum(os.path.getsize(self.path(f)) for f in os.listdir(self.dir) if f.startswith(prefix))

    def text(self, name):
        with open(self.path(name), encoding="utf-8") as fh:
            return fh.read()

    def keep(self, wire, **options):
        said = io.StringIO()
        serial_log.keep(self.dir, io.BytesIO(wire), say=said, conf={}, **options)
        return said.getvalue()

    def test_the_files_stay_capped_whatever_arrives(self):
        with mock.patch.object(refconf, "ALERT_BYTES", 4000), mock.patch.object(refconf, "ALERT_KEEP", 2):
            self.keep(b"x\n" * 20000 + SUDO * 2000, log_bytes=10000, log_keep=3, burst=10 ** 9)
        self.assertLessEqual(self.size("serial.log"), 4 * 10000)
        self.assertLessEqual(self.size("alerts.log"), 3 * 4000)
        self.assertEqual(len([f for f in os.listdir(self.dir) if f.startswith("serial.log")]), 4)

    def test_a_flood_is_dropped_reported_and_leaves_room_for_sudo_lines(self):
        said = self.keep(b"x\n" * 5000 + SUDO, burst=2000, clock=lambda: 0.0)
        self.assertLess(self.size("serial.log"), 3000)
        self.assertIn("FLOOD:", self.text("alerts.log"))
        self.assertIn("nft flush ruleset", self.text("serial.log"))  # junk cannot use up the sudo allowance
        self.assertIn("nft flush ruleset", said)

    def test_a_full_disk_does_not_stop_the_reader(self):
        stream = io.BytesIO(SUDO * 50)
        with mock.patch.object(refconf.Ring, "write", return_value=False):
            said = io.StringIO()
            serial_log.keep(self.dir, stream, say=said, conf={})
        self.assertEqual(stream.read(), b"")  # every line was taken off the wire
        self.assertIn("cannot be written", said.getvalue())

    def test_a_ring_gives_up_its_oldest_part_when_there_is_no_space(self):
        ring = refconf.Ring(self.path("r.log"), 10, 3)
        for word in ("aaaaaaaa\n", "bbbbbbbb\n", "cccccccc\n"):
            self.assertTrue(ring.write(word))
        real = open

        def full(path, *a, **k):
            if os.path.exists(self.path("r.log.2")) or os.path.exists(self.path("r.log.3")):
                raise OSError(errno.ENOSPC, "No space left on device")
            return real(path, *a, **k)

        with mock.patch("builtins.open", full):
            self.assertTrue(ring.write("dddddddd\n"))

    def test_a_long_sudo_line_in_pieces_still_raises_an_alert(self):  # also R14
        self.keep(b"x : COMMAND=/usr/bin/env A=" + b"a" * 9000 + b" nft flush\n")
        self.assertIn("COMMAND=/usr/bin/env", self.text("alerts.log"))
        self.assertIn("nft flush", self.text("alerts.log"))

    def test_every_sudo_alerts_with_no_exemptions(self):  # R14, r3 B1
        lines = ["/usr/bin/python3 -c x", "/usr/bin/env bash", "/usr/sbin/ip l add x", "/usr/bin/tee /etc/nftables.conf",
                 "/usr/bin/true", "/usr/bin/apt-get update"]
        self.keep(b"".join(b"x : COMMAND=%s\n" % c.encode() for c in lines))
        self.assertEqual(len(self.text("alerts.log").splitlines()), len(lines))

    def test_dressed_up_routine_commands_still_alert(self):  # r3 B1
        tricks = [b"x : ENV=LD_PRELOAD=/tmp/x.so ; COMMAND=/usr/bin/true\n",
                  b"x : COMMAND=/bin/bash -c id COMMAND=/usr/bin/true\n",
                  b"x : COMMAND=/usr/bin/env FOO=1 /usr/bin/apt-get update\n"]
        self.keep(b"".join(tricks))
        self.assertEqual(len(self.text("alerts.log").splitlines()), len(tricks))

    def test_reset_record_on_a_full_disk_goes_to_memory_and_keeps_the_limit(self):
        guard = plug.Guard(self.path("resets.json"), clock=lambda: True, spare=self.path("run", "resets.json"))
        real = plug.Guard._write

        def disk_full(this, path, data):
            if path == guard.path:
                raise OSError(errno.ENOSPC, "No space left on device")
            return real(this, path, data)

        with mock.patch.object(plug.Guard, "_write", disk_full):
            guard.take(now=1000)
            guard.take(now=2000)
            with self.assertRaisesRegex(plug.Refused, "ask the owner"):
                guard.take(now=3000)
        with mock.patch.object(plug.Guard, "_write", side_effect=OSError(errno.ENOSPC, "full")), \
                mock.patch("sys.stderr", new_callable=io.StringIO):
            with self.assertRaises(plug.Refused):  # an automatic one that cannot be written down: refused, not a crash
                guard.take(now=200000)
            guard.take(owner=True, now=200000)  # the owner's, and so a restore, is not stopped

    def test_the_watchdog_survives_a_reset_that_fails(self):
        said = []
        watch = watchdog.Watch(lambda: False, mock.Mock(side_effect=OSError(errno.ENOSPC, "full")), fails=1,
                               say=said.append)
        self.assertEqual([watch.tick(1), watch.tick(2)], ["failed", "failed"])
        self.assertEqual(len(said), 1)

    def test_alerts_reach_the_owners_command_at_most_once_a_minute(self):  # R15
        self.fake("tell", 'echo "$1" >> "$FAKE_DIR/told"')
        conf = {"HA_SERIAL_DIR": self.dir, "HA_ALERT_CMD": os.path.join(self.bin, "tell")}
        now = [1000.0]
        with mock.patch.dict(os.environ, self.env()), mock.patch.dict(refconf._command, {"next": 0.0, "held": 0}), \
                mock.patch("sys.stdout", new_callable=io.StringIO):
            threads = [refconf.alert(conf, refconf.stamp("one"), clock=lambda: now[0])]
            threads.append(refconf.alert(conf, refconf.stamp("two"), clock=lambda: now[0]))
            now[0] += 61
            watchdog.say("ALERT the board does not answer", conf)
            threads.append(refconf.alert(conf, refconf.stamp("four"), clock=lambda: now[0] + 100))
            for thread in filter(None, threads):
                thread.join(20)
        self.assertEqual(len(self.text("alerts.log").splitlines()), 4)
        self.assertIsNone(threads[1])


# ---- R5: nothing the restore cannot reach is fitted ------------------------------------------------------------

class R5NoOtherDisk(Fakes):
    def others(self, *names):
        for name in names:
            os.makedirs(self.path("block", name), exist_ok=True)
        body = subprocess.run(["sed", "-n", "/^other_disks()/,/^}/p", os.path.join(ROOT, "root", "install-bare.sh")],
                              capture_output=True, text=True).stdout
        return self.sh("-c", body + 'other_disks "$1" mmcblk0', "-", self.path("block")).stdout.split()

    def test_every_other_disk_is_named(self):
        self.assertEqual(self.others("mmcblk0", "mmcblk0boot0", "mmcblk0boot1", "mtdblock0", "zram0", "loop0"), [])
        self.assertEqual(sorted(self.others("nvme0n1", "sda", "mmcblk1")), ["mmcblk1", "nvme0n1", "sda"])
        self.assertIn('extra=$(other_disks /sys/block "$disk"', read("root", "install-bare.sh"))

    def test_the_checklist_fits_no_nvme_and_an_nvme_system_is_refused(self):
        checklist = read("HARDWARE-CHECKLIST.md")
        self.assertNotIn("and the NVMe drive", checklist)
        self.assertIn("**no NVMe drive**", checklist)
        site = write(self.path("site.conf"), base.SITE + "HA_SYSTEM_DISK=nvme\n")
        out = self.sh(os.path.join(ROOT, "root", "install.sh"), "--profile", "rock5b", "--site", site, "install")
        self.assertNotEqual(out.returncode, 0)
        self.assertIn("HA_SYSTEM_DISK", out.stderr)


# ---- R6: switch-off and rollback on the board ------------------------------------------------------------------

class R6BoardTeardown(Fakes):
    def installer(self, *args):
        return self.sh(os.path.join(ROOT, "root", "install.sh"), *args)

    def test_every_command_for_rock5b_goes_to_the_board_installer(self):
        for args in (("--profile", "rock5b", "switch-off"), ("--profile", "rock5b", "rollback"),
                     ("rollback", "--profile", "rock5b", "--purge-disk")):
            out = self.installer(*args)
            self.assertEqual(out.returncode, 0, (args, out.stderr))
            lines = run_lines(out.stdout)
            self.assertIn("systemctl disable --now ha-hermes ha-browser", lines, args)
            self.assertIn("rm -f /etc/sudoers.d/home-agent-agent", lines, args)
            for line in lines:
                # never the VM teardown, and the board's firewall and the users it names stay
                self.assertNotRegex(line, r"home-agent-(vm|gate|yield|walls|wan)|nft delete|nft flush|"
                                          r"userdel (--remove )?(ha-vm|ha-gate|ha-proxy|ha-embed|hermes|browser)|"
                                          r"groupdel|rm -rf /usr/local/lib/home-agent( |$)|/etc/home-agent( |$)|"
                                          r"walls\.nft|resolved\.conf", (args, line))

    def test_the_sudo_rule_goes_before_anything_can_fail(self):
        lines = run_lines(self.installer("--profile", "rock5b", "switch-off").stdout)
        self.assertEqual(lines[0], "rm -f /etc/sudoers.d/home-agent-agent")
        self.assertIn("pkill -KILL -u hermes", lines)
        self.assertNotIn("pkill -KILL -u root", lines)

    def test_without_knowing_the_machine_nothing_is_torn_down(self):
        if os.path.exists("/etc/home-agent/home-agent.env"):
            self.skipTest("this host has a home-agent install")
        for command in ("rollback", "switch-off"):
            out = self.installer(command)
            self.assertNotEqual(out.returncode, 0)
            self.assertEqual(run_lines(out.stdout), [])

    def test_the_test_bed_is_still_torn_down_as_a_vm(self):
        out = self.installer("--profile", "ms02", "rollback")
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertIn("userdel ha-vm", run_lines(out.stdout))

    def test_install_leaves_no_sudo_rule_behind_and_the_agent_needs_its_walls(self):
        out, _ = base.dry_install("rock5b", base.SITE)
        lines = run_lines(out.stdout)
        written = lines.index("write /etc/sudoers.d/home-agent-agent (440)")
        removed = lines.index("rm -f /etc/sudoers.d/home-agent-agent")
        self.assertLess(written, removed)
        self.assertLess(removed, lines.index("provision"))
        self.assertIn("Requires=home-agent-walls.service home-agent-proxy.service", read("rock5b", "ha-hermes.service"))

    def test_pause_on_the_board_stops_the_agent_and_names_the_gate(self):  # R10
        self.fake("systemctl", 'echo "systemctl $*" >> "$FAKE_DIR/calls"')
        env = write(self.path("env"), "HA_KIND=bare\nHA_CONTROL=%s\n" % self.dir)
        out = self.sh(os.path.join(ROOT, "host", "ha"), "pause", HA_ENV=env)
        self.assertEqual(self.calls(), ["systemctl stop ha-hermes ha-browser"], out.stderr)
        self.assertIn("/var/lib/home-agent-edge/PAUSED", out.stdout)
        self.assertFalse(os.path.exists(self.path("PAUSED")))


# ---- R7: the referee knows the board's host key ----------------------------------------------------------------

class R7HostKey(Fakes):
    def enrol(self, fingerprint=None):
        if not os.path.exists(self.path("hostkey")):
            subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-C", "board", "-f", self.path("hostkey")],
                           check=True)
        with open(self.path("hostkey.pub")) as fh:
            kind, key = fh.read().split()[:2]
        self.line = "10.40.0.10 %s %s" % (kind, key)
        self.fake("ssh-keyscan", 'echo "# 10.40.0.10:22 SSH-2.0"; echo "%s"' % self.line)
        real = subprocess.run(["ssh-keygen", "-lf", self.path("hostkey.pub")], capture_output=True, text=True,
                              check=True).stdout.split()[1]
        conf = write(self.path("conf"), "HA_BOARD_IP=10.40.0.10\n")
        return self.sh(os.path.join(ROOT, "pi5-referee", "install.sh"), "--conf", conf, "--fingerprint",
                       fingerprint or real, "enrol", HA_SHOW_FILES="1")

    def test_only_the_key_read_on_the_board_is_recorded(self):
        out = self.enrol()
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertEqual(base.parse_files(out.stdout)["board.known_hosts"], self.line)
        out = self.enrol("SHA256:" + "A" * 43)
        self.assertNotEqual(out.returncode, 0)
        self.assertIn("nothing was recorded", out.stderr)
        self.assertEqual(run_lines(out.stdout), [])

    def test_probe_and_exam_trust_only_that_file(self):
        known = write(self.path("known"), "x\n")
        conf = {"HA_AGENT": "ssh:ha-referee@10.40.0.10", "HA_BOARD_KNOWN_HOSTS": known}
        with mock.patch.object(watchdog.subprocess, "run",
                               return_value=mock.Mock(returncode=0, stdout="no\n", stderr="")) as run:
            self.assertTrue(watchdog.probe(conf))
        argv = run.call_args[0][0]
        for option in ("StrictHostKeyChecking=yes", "UserKnownHostsFile=" + known, "GlobalKnownHostsFile=/dev/null"):
            self.assertIn(option, argv)
        self.assertEqual(subprocess.run(["ssh", "-G", *watchdog.ssh_options(conf), "u@h"],
                                        capture_output=True).returncode, 0)  # real option names
        improve = base.load("improve_r7", "loop", "improve.py")
        with mock.patch.dict(os.environ, conf), \
                mock.patch.object(improve, "run", return_value=mock.Mock(returncode=0, stdout="no", stderr="")) as sent:
            improve.door("paused")
        self.assertIn("StrictHostKeyChecking=yes", sent.call_args[0][0])
        self.assertIn("UserKnownHostsFile=" + known, sent.call_args[0][0])

    def test_a_fault_in_the_settings_never_power_cycles_the_board(self):
        conf = {"HA_AGENT": "ssh:ha-referee@10.40.0.10", "HA_BOARD_KNOWN_HOSTS": self.path("absent")}
        resets, said = [], []
        watch = watchdog.Watch(lambda: watchdog.probe(conf), lambda: resets.append(1), fails=1, say=said.append)
        self.assertEqual([watch.tick(t) for t in (1, 2, 3)], ["misconfigured"] * 3)
        self.assertEqual((resets, len(said)), ([], 1))
        conf["HA_BOARD_KNOWN_HOSTS"] = write(self.path("known"), "x\n")
        wrong = mock.Mock(returncode=255, stdout="", stderr="Host key verification failed.\r\n")
        with mock.patch.object(watchdog.subprocess, "run", return_value=wrong):
            self.assertEqual(watch.tick(4), "misconfigured")
        self.assertEqual(resets, [])

    def test_nothing_is_reset_before_the_board_has_answered_once(self):
        answers, resets, first = [False, False, True, False, False], [], []
        watch = watchdog.Watch(lambda: answers.pop(0), lambda: resets.append(1), fails=2, say=lambda t: None,
                               armed=False, first_answer=lambda: first.append(1))
        self.assertEqual([watch.tick(t) for t in range(5)], [None, "unarmed", None, None, "reset"])
        self.assertEqual((resets, first), ([1], [1]))

    def test_the_agent_address_follows_the_board_address(self):
        conf = write(self.path("conf"), "HA_BOARD_IP=10.40.0.10\nHA_AGENT=\n")
        with mock.patch.dict(os.environ, {}, clear=True):
            self.assertEqual(refconf.settings(conf)["HA_AGENT"], "ssh:ha-referee@10.40.0.10")


# ---- R8: uploads counted on the switch port --------------------------------------------------------------------

class R8SwitchPort(Fakes):
    def test_a_new_mac_address_does_not_hide_an_upload(self):
        port = [0]
        clients = [{"mac": "aa:bb", "ip": "10.40.0.10", "wired-rx_bytes": 5}]

        def fetch(conf, what="sta"):
            if what == "sta":
                return {"data": clients}
            return {"data": [{"mac": "SW:01", "port_table": [{"port_idx": 3, "rx_bytes": port[0]},
                                                             {"port_idx": 4, "rx_bytes": 10 ** 12}]}]}

        conf = {"HA_BOARD_MAC": "aa:bb", "HA_SERIAL_DIR": self.dir, "HA_UNIFI_SWITCH_MAC": "sw:01",
                "HA_UNIFI_SWITCH_PORT": "3", "HA_AGENT_NET": "10.40.0.0/24"}
        meter, state = alarm.Meter(200_000_000), {}
        with mock.patch.object(alarm, "fetch", fetch), mock.patch("sys.stdout", new_callable=io.StringIO):
            alarm.check(conf, meter, state, 0)
            clients.append({"mac": "02:00:00:00:00:01", "ip": "10.40.0.55"})  # the board, under another name
            for step in (1, 2, 3):
                port[0] = step * 150_000_000
                alarm.check(conf, meter, state, step * 300)
        with open(self.path("alerts.log")) as fh:
            text = fh.read()
        self.assertEqual(text.count("another machine is in the Agent network: 02:00:00:00:00:01"), 1)
        self.assertIn("uploaded 300 MB", text)


# ---- R9: the board's own wall test tries the proxy too ----------------------------------------------------------

class R9ProxyProbes(unittest.TestCase):
    def probe(self, lets_through):
        walls = base.load("walls_probe_r9", "guest", "walls-test.py")

        def wall(line, host):
            return (200, "") if lets_through and lets_through in line else (403, "not-public")

        with mock.patch.object(walls, "proxy_status", lambda h, p: 200 if h == "example.com" and p == 443 else 403), \
                mock.patch.object(walls, "proxy_wall", wall), \
                mock.patch.object(walls, "tls_through_proxy", lambda host, sni: host == sni), \
                mock.patch("sys.stdout", new_callable=io.StringIO) as out:
            code = walls.main(["--proxy-only", "--proxy", "127.0.0.1:3128", "--wan", "203.0.113.5",
                               "--deny-name", "home.example"])
        self.assertNotIn("203.0.113.5", out.getvalue())
        return code

    def test_it_passes_a_good_proxy_and_fails_one_that_lets_the_wan_through(self):
        self.assertEqual(self.probe(None), 0)
        self.assertEqual(self.probe("CONNECT 203.0.113.5:443"), 1)
        self.assertIn("--proxy-only", read("rock5b", "walls-test.sh"))


# ---- R13, R23, R31, R32: the gate while it works ---------------------------------------------------------------

class SlowRouter(base.Router):
    delay, chunks, gone, models = 0.0, 0, None, ["m"]

    def do_GET(self):
        if self.path == "/v1/models":
            name = SlowRouter.models.pop(0) if len(SlowRouter.models) > 1 else SlowRouter.models[0]
            return self.send({"data": [{"id": name, "status": {"value": "loaded"}}]})
        return super().do_GET()

    def do_POST(self):
        self.rfile.read(int(self.headers["Content-Length"]))
        base.Router.seen.append((self.path, {}))
        try:
            if SlowRouter.chunks:
                self.send_response(200)
                self.send_header("Content-Type", "text/event-stream")
                self.send_header("Connection", "close")
                self.end_headers()
                for n in range(SlowRouter.chunks):
                    self.wfile.write(b"data: %d\n\n" % n)
                    self.wfile.flush()
                    time.sleep(SlowRouter.delay)
                return
            if SlowRouter.delay:
                self.connection.settimeout(SlowRouter.delay)
                try:
                    if self.connection.recv(1) == b"":
                        SlowRouter.gone.set()  # the gate hung up while the answer was being made
                        return
                except TimeoutError:
                    pass
            self.send({"choices": []})
        except OSError:
            SlowRouter.gone.set()


class R13RunningRequests(base.GateCase):
    def setUp(self):
        super().setUp()
        SlowRouter.delay, SlowRouter.chunks, SlowRouter.gone, SlowRouter.models = 0.0, 0, threading.Event(), ["m"]
        self.router = self.start(http.server.ThreadingHTTPServer(("127.0.0.1", 0), SlowRouter))
        self.pause = os.path.join(self.dir.name, "PAUSED")
        self.log = io.StringIO()
        patch = mock.patch.object(gate.sys, "stderr", self.log)
        patch.start()
        self.addCleanup(patch.stop)

    def pause_soon(self):
        timer = threading.Timer(0.3, lambda: open(self.pause, "w").close())
        timer.start()
        self.addCleanup(timer.cancel)

    def logged(self, status):
        for _ in range(200):
            if '"status": %s' % json.dumps(status) in self.log.getvalue():
                return True
            time.sleep(0.02)
        return False

    def test_a_pause_cuts_an_answer_that_has_not_started(self):
        SlowRouter.delay = 8
        self.make_gate(GATE_PAUSE_FILES=self.pause, GATE_PAUSE_POLL_S="0.1")
        self.pause_soon()
        start = time.monotonic()
        self.assertEqual(self.chat(), 503)
        self.assertLess(time.monotonic() - start, 4)
        self.assertTrue(SlowRouter.gone.wait(5), "the router never saw its client leave")

    def test_a_pause_cuts_a_stream_and_says_so_in_the_log(self):
        SlowRouter.chunks, SlowRouter.delay = 40, 0.2
        self.make_gate(GATE_PAUSE_FILES=self.pause, GATE_PAUSE_POLL_S="0.1")
        self.pause_soon()
        start = time.monotonic()
        self.assertEqual(self.chat(), 200)
        self.assertLess(time.monotonic() - start, 4)
        self.assertLess(self.last[1].count("data:"), 20)
        self.assertTrue(self.logged("paused"))

    def test_one_request_at_a_time(self):  # R23
        SlowRouter.delay = 2
        self.make_gate()
        results = []
        first = threading.Thread(target=lambda: results.append(self.chat()))
        first.start()
        for _ in range(200):
            if any(p.startswith("/v1/chat") for p, _ in base.Router.seen):
                break
            time.sleep(0.02)
        self.assertEqual(self.chat(), 429)
        first.join(20)
        self.assertEqual(results, [200])

    def test_each_client_has_its_own_daily_budget(self):  # R23
        other = "t" * 40
        keys = self.key_file("two.key", "rock %s\ntester %s" % (base.BOARD_KEY, other))
        self.make_gate(GATE_LISTEN="127.0.0.1:0", GATE_CLIENT_KEY_FILE=keys, GATE_DAILY_REQUESTS="1")
        for key in (base.BOARD_KEY, other):
            self.assertEqual([self.chat({"Authorization": "Bearer " + key}) for _ in range(2)], [200, 429])

    def test_a_model_swapped_during_the_wait_gets_nothing(self):  # R32
        SlowRouter.models = ["m", "another"]
        self.make_gate()
        self.assertEqual(self.chat(), 503)
        self.assertFalse(any(p.startswith("/v1/chat") for p, _ in base.Router.seen))

    def test_a_strange_length_is_refused_without_a_traceback(self):  # R31
        self.board_gate()
        sock = base.socket.create_connection(self.where, timeout=10)
        sock.sendall(b"POST /v1/chat/completions HTTP/1.1\r\nHost: g\r\nContent-Length: \xb2\r\n\r\n")
        self.assertIn(b" 401 ", sock.recv(200))
        sock.close()
        self.assertNotIn("Traceback", self.log.getvalue())


# ---- R18 and R21 ------------------------------------------------------------------------------------------------

class R18PauseSource(Fakes):
    def watch(self, flags):
        return self.sh(os.path.join(ROOT, "host", "yield-watch.sh"), "--once", HA_CONTROL=self.dir,
                       HA_PAUSE_FLAGS=flags, HA_VM_ACTIVE="false")

    def test_a_flag_whose_folder_is_gone_counts_as_set(self):
        self.watch(self.path("clear"))
        self.assertFalse(os.path.exists(self.path("PAUSED-window")))
        self.watch(self.path("moved-away", "PAUSED"))
        self.assertTrue(os.path.exists(self.path("PAUSED-window")))

    def test_the_release_flag_comes_from_the_site_file(self):
        site = write(self.path("site.conf"), "HA_PAUSE_FLAGS_RELEASE=%s\n" % self.path("PAUSED"))
        out, files = base.edge_gate("--site", site, "--listen", "10.77.0.1:18098", "--board", "10.77.0.2")
        self.assertIn("HA_PAUSE_FLAGS_RELEASE=" + self.path("PAUSED"), files["gate.env"])
        out, _ = base.edge_gate("--site", self.path("none"), "--listen", "10.77.0.1:18098", "--board", "10.77.0.2")
        self.assertIn("would refuse: HA_PAUSE_FLAGS_RELEASE is not set", out.stdout)
        self.assertNotRegex(read("conf", "ms02.conf"), re.compile(r"^HA_PAUSE_FLAGS.*flips/", re.M))


class R21ExamStaysOff(unittest.TestCase):
    def test_a_copy_that_holds_the_exam_is_refused_on_the_board(self):
        out, _ = base.dry_install("rock5b", base.SITE)
        self.assertIn("would refuse: the exam must not be on this board", out.stdout)
        self.assertIn("--exclude loop/", read("HARDWARE-CHECKLIST.md"))


if __name__ == "__main__":
    unittest.main()
