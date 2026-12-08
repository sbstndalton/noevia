"""The board kits: model gate policy, ROCK 5B provisioning, and the referee's tools against a fake smart plug, a
fake serial line, a fake flashing tool and a fake controller. Offline; the installers are only ever run dry."""

import contextlib
import hashlib
import http.client
import http.server
import importlib.util
import io
import json
import os
import pty
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest import mock

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(ROOT, "pi5-referee"))
import plug  # noqa: E402
import reflash  # noqa: E402
import watchdog  # noqa: E402


def load(name, *parts):
    spec = importlib.util.spec_from_file_location(name, os.path.join(ROOT, *parts))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


gate = load("kit_gate", "walls", "model-gate.py")
alarm = load("kit_alarm", "pi5-referee", "upload-alarm.py")
parity = load("kit_parity", "rock5b", "embed-parity.py")


def read(*parts):
    with open(os.path.join(ROOT, *parts), encoding="utf-8") as fh:
        return fh.read()


def write(path, text, mode=None):
    with open(path, "w", encoding="utf-8") as fh:
        fh.write(text)
    if mode:
        os.chmod(path, mode)
    return path


def serve(case, handler, host="127.0.0.1"):
    server = http.server.ThreadingHTTPServer((host, 0), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    case.addCleanup(server.server_close)
    case.addCleanup(server.shutdown)
    return server


class Quiet(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def send(self, obj, status=200, headers=()):
        body = json.dumps(obj).encode()
        self.send_response(status)
        for name, value in headers:
            self.send_header(name, value)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


class Folder(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.dir = self.tmp.name

    def path(self, *parts):
        return os.path.join(self.dir, *parts)


# ---- the model gate -------------------------------------------------------------------------------------------

ROCK_KEY, TESTER_KEY = "r" * 40, "t" * 40
SECRET_TEXT = "my-private-sentence-4711"


class Router(Quiet):
    seen = []

    def do_GET(self):
        Router.seen.append(("GET", self.path))
        if self.path == "/v1/models":
            return self.send({"data": [{"id": "main", "status": {"value": "loaded"}, "meta": {"n_ctx": 4096}},
                                       {"id": "other", "status": {"value": "unloaded"}}]})
        self.send([{"is_processing": False}])

    def do_POST(self):
        self.rfile.read(int(self.headers["Content-Length"]))
        Router.seen.append(("POST", self.path))
        self.send({"choices": [{"message": {"content": "the answer repeats " + SECRET_TEXT}}],
                   "usage": {"prompt_tokens": 12, "completion_tokens": 34}})


class GatePolicy(Folder):
    def setUp(self):
        super().setUp()
        Router.seen = []
        self.router = serve(self, Router)
        keys = write(self.path("client.key"), "# clients\nrock %s\ntester %s\n" % (ROCK_KEY, TESTER_KEY))
        config = gate.Config({"GATE_LISTEN": "127.0.0.1:0", "GATE_CLIENT_KEY_FILE": keys, "GATE_BUSY_WAIT_S": "0.1",
                              "GATE_UPSTREAM": "http://127.0.0.1:%d" % self.router.server_port})
        self.log = io.StringIO()
        patch = mock.patch.object(gate.sys, "stderr", self.log)
        patch.start()
        self.addCleanup(patch.stop)
        self.server = gate.serve(config)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)

    def call(self, method="POST", path="/v1/chat/completions", model="home", key=ROCK_KEY):
        conn = http.client.HTTPConnection(*self.server.server_address, timeout=20)
        body = None
        if method == "POST":
            data = {"messages": [{"role": "user", "content": SECRET_TEXT}]}
            if model is not None:
                data["model"] = model
            body = json.dumps(data)
        conn.request(method, path, body, {"Authorization": "Bearer " + key})
        response = conn.getresponse()
        out = response.status, json.loads(response.read())
        conn.close()
        return out

    def lines(self):
        for _ in range(100):  # the line is written after the answer has gone
            found = [json.loads(line) for line in self.log.getvalue().splitlines() if line.startswith("{")]
            if found:
                return found
            time.sleep(0.02)
        return []

    def test_a_model_that_is_not_loaded_is_refused_and_the_router_is_not_asked_to_do_anything(self):
        for model in ("other", "MAIN", "main:other", 7, ["main"]):
            self.assertEqual(self.call(model=model)[0], 409, model)
        for path in ("/props?model=other", "/v1/models?model=other"):
            self.assertEqual(self.call("GET", path)[0], 409, path)
        self.assertEqual({entry for entry in Router.seen}, {("GET", "/v1/models")})  # reading the list loads nothing

    def test_home_the_loaded_name_or_none_go_to_the_loaded_model_without_autoload(self):
        for model in ("home", "main", None):
            self.assertEqual(self.call(model=model)[0], 200, model)
        posts = [path for method, path in Router.seen if method == "POST"]
        self.assertEqual(posts, ["/v1/chat/completions?autoload=false"] * 3)

    def test_policy_is_fixed(self):
        base = {"GATE_UPSTREAM": "http://127.0.0.1:1"}
        for name, value in (("GATE_CAN_SWAP", "true"), ("GATE_AUTOLOAD", "1"), ("GATE_MAX_SWAPS_PER_HOUR", "4")):
            with self.assertRaises(SystemExit, msg=name):
                gate.Config({**base, name: value})
        gate.Config({**base, "GATE_CAN_SWAP": "false", "GATE_MAX_SWAPS_PER_HOUR": "0"})
        health = self.call("GET", "/health")[1]
        self.assertEqual((health["can_swap"], health["autoload"], health["max_swaps_per_hour"]), (False, False, 0))

    def test_the_log_names_the_client_and_counts_tokens_and_holds_no_text(self):
        self.assertEqual(self.call(key=TESTER_KEY)[0], 200)
        line = self.lines()[-1]
        self.assertEqual((line["client"], line["path"], line["model"], line["status"], line["prompt_tokens"],
                          line["completion_tokens"]), ("tester", "/v1/chat/completions", "main", 200, 12, 34))
        self.call("GET", "/" + SECRET_TEXT + "?q=" + SECRET_TEXT)
        self.call(key="wrong" + ROCK_KEY)
        text = self.log.getvalue()
        self.assertNotIn(SECRET_TEXT, text)
        self.assertNotIn(ROCK_KEY, text)
        self.assertIn('"client": "unknown"', text)

    def test_token_counts_cannot_be_forged_by_the_answer_text(self):
        body = json.dumps({"choices": [{"message": {"content": '"prompt_tokens": 999999'}}],
                           "usage": {"prompt_tokens": 5, "completion_tokens": 6}}).encode()
        self.assertEqual(gate.token_counts(body), (5, 6))
        self.assertEqual(gate.token_counts(b'data: {"timings":{"prompt_n":3,"predicted_n":4}}'), (3, 4))
        self.assertEqual(gate.token_counts(b"nothing"), (None, None))

    def test_each_client_needs_its_own_name_and_key(self):
        for text in ("a %s\nb %s\n" % (ROCK_KEY, ROCK_KEY), "a %s\na %s\n" % (ROCK_KEY, TESTER_KEY), "a b c\n", ""):
            with self.assertRaises(SystemExit, msg=text):
                gate.client_keys(write(self.path("bad"), text))


# ---- the ROCK 5B kit ------------------------------------------------------------------------------------------

SITE = "HA_GATE_IP=10.77.0.1\nHA_WG_ENDPOINT=192.168.1.10:51820\nHA_WG_ADDR=10.77.0.2\n"


def bash(script, *args, env=None):
    return subprocess.run(["bash", os.path.join(ROOT, script), *args], capture_output=True, text=True, timeout=120,
                          env={"PATH": os.environ["PATH"] + ":/usr/sbin:/sbin", "HA_SHOW_FILES": "1", **(env or {})})


class Provision(Folder):
    def setUp(self):
        super().setUp()
        self.site = write(self.path("site.conf"), SITE)
        self.pub = write(self.path("mac.pub"), "ssh-ed25519 AAAAC3test owner\n")

    def run_it(self, *args):
        return bash("rock5b/provision.sh", "--site", self.site, "--owner", "owner", "--owner-key", self.pub, *args)

    def test_dry_run_of_everything(self):
        out = self.run_it("all")
        self.assertEqual(out.returncode, 0, out.stderr)
        for part in ("PasswordAuthentication no", "PermitRootLogin no", "AllowUsers owner ha-referee",
                     "+ passwd -l root", "usermod -aG sudo owner", "NOPASSWD:NOSETENV: ALL", 'logfile="/dev/ttyFIQ0"',
                     "NPU runtime skipped", "Diary embedder skipped", "DRY run: nothing was changed"):
            self.assertIn(part, out.stdout)
        self.assertNotIn("owner ALL=", out.stdout)  # the owner's sudo asks for a password
        self.assertIn("would refuse: owner has no password", out.stdout)

    def test_the_owner_cannot_be_root_or_the_agent_and_the_key_must_be_public(self):
        for owner in ("root", "hermes", "Bad Name"):
            out = bash("rock5b/provision.sh", "--owner", owner, "--owner-key", self.pub, "base")
            self.assertNotEqual(out.returncode, 0, owner)
        private = write(self.path("id"), "-----BEGIN OPENSSH PRIVATE KEY-----\n")
        self.assertNotEqual(bash("rock5b/provision.sh", "--owner", "owner", "--owner-key", private, "base").returncode, 0)

    def test_npu_libraries_are_pinned_by_commit_and_hash(self):
        out = self.run_it("--with-npu", "npu")
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertRegex(out.stdout, r"fetch https://raw\.githubusercontent\.com/airockchip/rknn-toolkit2/[0-9a-f]{40}/"
                                     r"\S+ [0-9a-f]{64} /usr/lib/librknnrt\.so")
        self.assertRegex(out.stdout, r"airockchip/rknn-llm/[0-9a-f]{40}/\S+librkllmrt\.so [0-9a-f]{64} ")

    def embedder(self, model, site=None):
        pins = write(self.path("pins"), "EMBED_MODEL_SHA256=%s\n" % hashlib.sha256(b"weights").hexdigest())
        if site is not None:
            write(self.site, site)
        return self.run_it("--pins", pins, "--with-embedder", model, "embedder")

    def test_embedder_takes_only_the_pinned_weights_and_keeps_text_off_disk(self):
        good = write(self.path("good.gguf"), "weights")
        self.assertIn("not the pinned weights", self.embedder(write(self.path("bad.gguf"), "other")).stderr)
        out = self.embedder(good)
        self.assertEqual(out.returncode, 0, out.stderr)
        unit = "\n".join(line[6:] for line in out.stdout.splitlines() if line.startswith("    | "))
        for part in ("User=ha-embed", "LoadCredential=embed.key:/etc/home-agent/embed.key", "--api-key-file %d/embed.key",
                     "--host 10.77.0.2 --port 18082", "--pooling mean -c 4096", "--no-slots", "--log-disable",
                     "StandardOutput=null", "StandardError=null", "MemorySwapMax=0", "LimitCORE=0",
                     "ProtectSystem=strict", "IPAddressAllow=127.0.0.0/8 10.77.0.2/32 10.77.0.1/32"):
            self.assertIn(part, unit)
        self.assertNotRegex(unit, r"ReadWritePaths|--slot-save-path|@[A-Z]+@")
        self.assertNotIn("systemctl enable", out.stdout.replace("sudo systemctl enable --now ha-embed", ""))
        self.assertNotEqual(self.embedder(good, SITE.replace("HA_WG_ADDR=10.77.0.2", "HA_WG_ADDR=0.0.0.0")).returncode, 0)

    def test_hermes_gets_the_gate_key_from_a_credential_only(self):
        self.assertIn("LoadCredential=gate.key:/etc/home-agent/gate.key", read("rock5b", "ha-hermes.service"))
        self.assertNotIn("HA_GATE_KEY=", read("guest", "provision.sh"))
        self.assertIn("adopt_external_logins: false", read("guest", "config.yaml"))
        start = read("rock5b", "hermes-start.sh").replace("/opt/hermes/.venv/bin/hermes", self.path("hermes"))
        write(self.path("hermes"), '#!/bin/sh\necho "$1 $HA_GATE_KEY"\n', 0o755)
        write(self.path("gate.key"), "abc123\n")
        script = write(self.path("start.sh"), start)
        out = subprocess.run(["sh", script], capture_output=True, text=True, env={"CREDENTIALS_DIRECTORY": self.dir})
        self.assertEqual(out.stdout, "gateway abc123\n", out.stderr)
        self.assertNotEqual(subprocess.run(["sh", script], capture_output=True, env={}).returncode, 0)

    def test_the_embedder_user_can_only_answer_and_only_the_router_host_can_ask(self):
        out = bash("root/install.sh", "--profile", "rock5b", "--site", self.site, "install")
        self.assertIn('meta skuid "ha-embed" counter reject', out.stdout)
        accept = out.stdout.index('iifname "wg-ha" ip saddr 10.77.0.1 tcp dport 18082 accept')
        self.assertLess(accept, out.stdout.index("tcp dport 18082 counter drop"))
        edge = bash("root/install-gate.sh", "--listen", "10.77.0.1:18098", "--board", "10.77.0.2", "install").stdout
        self.assertLess(edge.index('iifname "wg-ha" ct state established ct direction reply accept'),
                        edge.index('iifname "wg-ha" counter drop'))

    def test_the_owner_session_open_during_the_first_load_keeps_working(self):
        out = bash("root/install.sh", "--profile", "rock5b", "--site", self.site, "install").stdout
        rule = out.index("tcp sport 22 accept\n")
        self.assertLess(rule, out.index("meta skuid { \"hermes\""))
        self.assertLess(rule, out.index("ip daddr @special4 counter reject"))
        rollback = bash("root/install-bare.sh", "--site", self.site, "rollback").stdout
        self.assertIn("/usr/local/lib/home-agent-embed /var/lib/home-agent-embed", rollback)

    def test_the_system_disk_must_be_restorable(self):
        self.assertIn("HA_SYSTEM_DISK=emmc", read("conf", "rock5b.conf"))
        out = bash("root/install.sh", "--profile", "rock5b", "--site", self.site, "install")
        self.assertIn("would refuse: the system is not on the eMMC module", out.stdout)
        write(self.site, SITE + "HA_SYSTEM_DISK=floppy\n")
        self.assertNotEqual(bash("root/install.sh", "--profile", "rock5b", "--site", self.site, "install").returncode, 0)


class Disk(Folder):
    def test_dry_plan_makes_the_subvolumes_and_a_read_only_golden_snapshot(self):
        out = bash("rock5b/disk.sh", "--device", "/dev/mmcblk9")
        self.assertEqual(out.returncode, 0, out.stderr)
        for part in ("mklabel gpt mkpart ha-boot ext4 32768s", "mkfs.btrfs -f -q -L ha-root /dev/mmcblk9p2",
                     "subvolume create /mnt/ha-new/top/@root", "subvolume create /mnt/ha-new/top/@home",
                     "subvolume create /mnt/ha-new/top/@var-log",
                     "btrfs subvolume snapshot -r /mnt/ha-new/top/@root /mnt/ha-new/top/@root-golden",
                     "keep_logs_on_disk /mnt/ha-new/sys/etc/default/armbian-ramlog"):
            self.assertIn(part, out.stdout)

    def test_partitions_odd_names_and_nvme_without_a_bootloader_are_refused(self):
        for device in ("/dev/mmcblk0p1", "/dev/sda1", "/dev/../sda", "sda", "/dev/nvme0n1"):
            self.assertNotEqual(bash("rock5b/disk.sh", "--device", device).returncode, 0, device)
        self.assertEqual(bash("rock5b/disk.sh", "--device", "/dev/nvme9n1", "--spi").returncode, 0)

    def test_armbian_ram_log_is_turned_off(self):
        ramlog = write(self.path("armbian-ramlog"), "ENABLED=true\nSIZE=50M\n")
        body = subprocess.run(["grep", "^keep_logs_on_disk()", os.path.join(ROOT, "rock5b", "disk.sh")],
                              capture_output=True, text=True).stdout
        subprocess.run(["bash", "-c", body + 'keep_logs_on_disk "$1" && keep_logs_on_disk "$1.absent"', "-", ramlog],
                       check=True)
        with open(ramlog) as fh:
            self.assertEqual(fh.read(), "ENABLED=false\nSIZE=50M\n")

    def test_boot_settings(self):
        env = write(self.path("armbianEnv.txt"), "verbosity=1\nextraargs=cma=256M\nrootdev=UUID=old\nrootfstype=ext4\n")
        fstab = self.path("fstab")
        body = subprocess.run(["sed", "-n", "/^set_boot_env()/,/^}/p;/^write_fstab()/,/^}/p",
                               os.path.join(ROOT, "rock5b", "disk.sh")], capture_output=True, text=True).stdout
        for _ in range(2):  # a second run changes nothing
            subprocess.run(["bash", "-c", body + 'set_boot_env "$1" NEW; write_fstab "$2" B R', "-", env, fstab], check=True)
        with open(env) as fh:
            self.assertEqual(fh.read(), "verbosity=1\nrootdev=UUID=NEW\nrootfstype=btrfs\n"
                                        "extraargs=cma=256M rootflags=subvol=@root\n")
        with open(fstab) as fh:
            self.assertIn("UUID=R /home    btrfs subvol=@home", fh.read())


class Image(Folder):
    def check(self, content, signed=True):
        pins = write(self.path("pins"), "IMAGE_NAME=i.xz\nIMAGE_URL=http://127.0.0.1:1/i.xz\nIMAGE_SHA256=%s\n"
                     "IMAGE_SIGNING_KEY=ABCD\n" % hashlib.sha256(b"image").hexdigest())
        write(self.path("i.xz"), content)
        write(self.path("i.xz.asc"), "sig")
        os.makedirs(self.path("bin"), exist_ok=True)
        status = "[GNUPG:] VALIDSIG ABCD 2026 ABCD" if signed else "[GNUPG:] BADSIG ABCD x"
        write(self.path("bin", "gpg"), '#!/bin/sh\ncase "$*" in *--verify*) echo "%s" ;; esac\n' % status, 0o755)
        return bash("rock5b/get-image.sh", self.dir, env={"HA_PINS": pins,
                    "PATH": self.path("bin") + ":" + os.environ["PATH"]})

    def test_only_the_pinned_signed_image_is_accepted(self):
        self.assertEqual(self.check("image").returncode, 0)
        self.assertIn("hash differs", self.check("tampered").stderr)
        self.assertIn("bad signature", self.check("image", signed=False).stderr)


class Parity(Folder):
    def server(self, shift):
        class Embed(Quiet):
            def do_POST(self):
                text = json.loads(self.rfile.read(int(self.headers["Content-Length"])))["input"]
                vector = [len(text), text.count("a") + 1, 3.0]
                vector[2] += shift * len(text)
                self.send({"data": [{"embedding": vector}]})
        return "http://127.0.0.1:%d" % serve(self, Embed).server_port

    def test_same_and_different(self):
        a = self.server(0)
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(parity.main(["--a", a, "--b", self.server(0), "--count", "5", "--model", "synthetic-embedder"]), 0)
            self.assertEqual(parity.main(["--a", a, "--b", self.server(1), "--count", "5", "--model", "synthetic-embedder"]), 1)


# ---- the referee ----------------------------------------------------------------------------------------------

PASSWORD = "plug-pass"


class Shelly(Quiet):
    """Enough of a Shelly Gen2: SHA-256 digest login, Switch.GetStatus and Switch.Set with toggle_after."""
    on, calls = True, []

    def do_GET(self):
        given = self.headers.get("Authorization", "")
        challenge = 'Digest qop="auth", realm="shelly", nonce="n1", algorithm=SHA-256'
        fields = dict(part.strip().split("=", 1) for part in given[7:].split(",") if "=" in part)
        fields = {k: v.strip('"') for k, v in fields.items()}
        h = lambda text: hashlib.sha256(text.encode()).hexdigest()
        good = fields.get("response") == h(":".join((h("admin:shelly:" + PASSWORD), "n1", fields.get("nc", ""),
                                                     fields.get("cnonce", ""), "auth", h("GET:" + self.path))))
        if not good:
            return self.send({}, 401, [("WWW-Authenticate", challenge)])
        Shelly.calls.append(self.path)
        if self.path.startswith("/rpc/Switch.Set"):
            Shelly.on = "on=true" in self.path or "toggle_after" in self.path
        self.send({"output": Shelly.on})


class Plug(Folder):
    def setUp(self):
        super().setUp()
        Shelly.on, Shelly.calls = True, []
        self.url = "http://127.0.0.1:%d" % serve(self, Shelly).server_port
        self.conf = {"HA_PLUG_URL": self.url, "HA_PLUG_PASSWORD_FILE": write(self.path("pw"), PASSWORD + "\n"),
                     "HA_REFEREE_STATE": self.dir, "HA_CLOCK_CHECK": "off"}

    def test_cycle_gives_the_plug_its_own_way_back(self):
        device = plug.from_settings(self.conf)
        device.cycle(seconds=7, sleep=lambda s: None)
        self.assertIn("/rpc/Switch.Set?id=0&on=false&toggle_after=7", Shelly.calls)
        self.assertTrue(device.is_on())

    def test_wrong_password_and_cloud_addresses_are_refused(self):
        with self.assertRaises(plug.Refused):
            plug.Plug("shelly", self.url, "wrong").is_on()
        for url in ("http://shelly.cloud", "https://192.168.1.5", "http://8.8.8.8", "http://plug.local"):
            with self.assertRaises(plug.Refused, msg=url):
                plug.Plug("shelly", url, PASSWORD)
        with self.assertRaises(plug.Refused):
            plug.from_settings({**self.conf, "HA_PLUG_PASSWORD_FILE": ""})

    def test_two_automatic_resets_a_day_and_no_third(self):
        guard = plug.Guard(self.path("resets.json"), clock=lambda: True)
        guard.take(now=1000)
        guard.take(now=2000)
        with self.assertRaisesRegex(plug.Refused, "ask the owner"):
            guard.take(now=3000)
        guard.take(owner=True, now=3000)
        with self.assertRaises(plug.Refused):
            guard.take(now=4000)
        guard.take(now=3000 + plug.WINDOW + 1)

    def test_doubt_means_no_automatic_reset(self):
        state = self.path("resets.json")
        with self.assertRaisesRegex(plug.Refused, "clock is not synchronised"):
            plug.Guard(state, clock=lambda: False).take()
        guard = plug.Guard(state, clock=lambda: True)
        guard.take(now=100000)
        with self.assertRaisesRegex(plug.Refused, "backwards"):
            guard.take(now=100)
        for rubbish in ("{", '{"t": 1}', '[{"x": 1}]'):
            write(state, rubbish)
            with self.assertRaises(plug.Refused, msg=rubbish):
                guard.take(now=200000)

    def test_command_line_is_dry_without_apply_and_refuses_the_third(self):
        env = {**self.conf}
        out, err = io.StringIO(), io.StringIO()
        with mock.patch.dict(os.environ, env), mock.patch.object(plug.time, "sleep"), \
                contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            self.assertEqual(plug.main(["cycle"]), 0)
            self.assertEqual(Shelly.calls, [])
            self.assertEqual([plug.main(["cycle", "--apply"]) for _ in range(3)], [0, 0, 1])
            self.assertEqual(plug.main(["off", "--apply"]), 1)
        self.assertEqual(sum("toggle_after" in c for c in Shelly.calls), 2)

    def test_tasmota(self):
        seen = []

        class Tasmota(Quiet):
            def do_GET(self):
                seen.append(self.path)
                self.send({"POWER": "ON"})
        plug.Plug("tasmota", "http://127.0.0.1:%d" % serve(self, Tasmota).server_port, "p&w").cycle(sleep=lambda s: None)
        self.assertIn("cmnd=Backlog%20Power%20Off%3B%20Delay%20150%3B%20Power%20On", seen[0])
        self.assertIn("password=p%26w", seen[0])


class Watchdog(unittest.TestCase):
    def test_resets_only_after_repeated_silence_then_waits(self):
        answers, resets, said = [True, False, False, True] + [False] * 8, [], []
        watch = watchdog.Watch(lambda: answers.pop(0), lambda: resets.append(1), fails=3, grace=100, say=said.append)
        results = [watch.tick(now) for now in range(0, 120, 10)]
        self.assertEqual(resets, [1])
        self.assertEqual(results.index("reset"), 6)

    def test_a_refused_reset_is_reported_once(self):
        def reset():
            raise plug.Refused("2 hard resets in the last 24 hours already: ask the owner")
        said = []
        watch = watchdog.Watch(lambda: False, reset, fails=2, say=said.append)
        for now in range(10):
            watch.tick(now)
        self.assertEqual(len(said), 1)
        self.assertIn("NOT reset", said[0])

    def test_probe_needs_a_sensible_answer(self):
        known = tempfile.NamedTemporaryFile()
        self.addCleanup(known.close)
        self.pinned = {"HA_AGENT": "ssh:u@h", "HA_BOARD_KNOWN_HOSTS": known.name}
        with mock.patch.object(watchdog.subprocess, "run") as run:
            run.return_value = mock.Mock(returncode=0, stdout="yes\n")
            self.assertTrue(watchdog.probe(self.pinned))
            run.return_value = mock.Mock(returncode=0, stdout="pwned\n")
            self.assertFalse(watchdog.probe(self.pinned))


class AutomaticReset(Folder):
    def setUp(self):
        super().setUp()
        Shelly.on, Shelly.calls = True, []
        self.conf = {"HA_PLUG_URL": "http://127.0.0.1:%d" % serve(self, Shelly).server_port,
                     "HA_PLUG_PASSWORD_FILE": write(self.path("pw"), PASSWORD), "HA_REFEREE_STATE": self.dir,
                     "HA_CLOCK_CHECK": "off"}

    def switched(self):
        return [c for c in Shelly.calls if "Switch.Set" in c]

    def test_a_board_someone_switched_off_stays_off(self):
        Shelly.on = False
        with self.assertRaisesRegex(plug.Refused, "switched off"):
            plug.automatic_reset(self.conf, sleep=lambda s: None)
        self.assertEqual(self.switched(), [])
        self.assertFalse(os.path.exists(self.path("resets.json")))

    def test_the_power_is_left_alone_during_a_reflash(self):
        with plug.flash_lock(self.conf, writing=True):
            self.assertTrue(plug.flashing(self.conf))
            with self.assertRaisesRegex(plug.Refused, "reflash is running"):
                plug.automatic_reset(self.conf, sleep=lambda s: None)
            with mock.patch.dict(os.environ, self.conf), contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(plug.main(["off", "--owner", "--apply"]), 1)
                self.assertEqual(plug.main(["cycle", "--owner", "--apply"]), 1)
        self.assertEqual(self.switched(), [])
        self.assertFalse(plug.flashing(self.conf))
        plug.automatic_reset(self.conf, sleep=lambda s: None)
        self.assertEqual(len(self.switched()), 1)

    def test_the_watchdog_waits_for_the_board_to_start_after_a_reflash(self):
        busy, resets = [True] * 3 + [False] * 20, []
        watch = watchdog.Watch(lambda: False, lambda: resets.append(1), fails=2, grace=50, say=lambda t: None,
                               busy=lambda: busy.pop(0))
        for now in range(0, 80, 10):
            watch.tick(now)
        self.assertEqual(resets, [])  # last busy at 20, quiet until 70, second miss at 80
        watch.tick(80)
        self.assertEqual(resets, [1])

    def test_lock_files_made_by_one_user_stay_readable_by_the_other(self):
        old = os.umask(0o077)
        self.addCleanup(os.umask, old)
        plug.Guard(self.path("resets.json"), clock=lambda: True).take()
        with plug.flash_lock(self.conf):
            pass
        for name in ("resets.json.lock", "flashing.lock"):
            self.assertEqual(os.stat(self.path(name)).st_mode & 0o777, 0o644, name)


class SerialLine(Folder):
    def test_lines_from_a_serial_device_are_kept_and_wall_changes_flagged(self):
        master, slave = pty.openpty()
        proc = subprocess.Popen([sys.executable, "-I", os.path.join(ROOT, "pi5-referee", "serial-log.py"), self.dir],
                                stdin=slave, stdout=subprocess.PIPE, text=True)
        os.close(slave)
        self.addCleanup(proc.kill)
        os.write(master, b"U-Boot 2017.09\nx : hermes : USER=root ; COMMAND=/usr/sbin/nft flush ruleset\n")
        self.assertIn("ALERT", proc.stdout.readline())
        os.close(master)
        proc.wait(timeout=20)
        proc.stdout.close()
        with open(self.path("serial.log")) as fh:
            self.assertEqual(len(fh.read().splitlines()), 2)


FAKE_FLASHER = r'''#!/usr/bin/env python3
import os, shutil, sys
d = os.environ["FAKE_DIR"]
def log(*a):
    open(os.path.join(d, "calls"), "a").write(" ".join(a) + "\n")
args = sys.argv[1:]
log(*args)
state = os.path.join(d, "storage")
port = os.path.join(d, "usb", "2-1", "authorized")
if open(port).read() != "1":
    sys.exit("device not authorized")
if args[0] == "ld":
    print("DevNo=1 Vid=0x2207,Pid=0x350b,LocationID=21 Maskrom")
elif args[0] == "db":
    open(port, "w").write("0")           # the loader appears as a new device, blocked again
elif args[0] == "cs":
    open(state, "w").write(args[1])
elif args[0] == "rfi":
    print("Flash Info:\n\tFlash Size: 40 MB\n\tFlash Size: 80000 Sectors")
elif args[0] == "rl":
    data = open(os.path.join(d, "disk" + open(state).read()), "rb").read()
    start = int(args[1]) * 512
    open(args[3], "wb").write(data[start: start + int(args[2]) * 512])
elif args[0] == "wl":
    data = open(args[2], "rb").read()
    if os.environ.get("FAKE_BAD_WRITE"):
        data = b"x" + data[1:]
    open(os.path.join(d, "disk" + open(state).read()), "wb").write(data)
'''


def offers(path, interface_class):
    """A USB device's descriptors: the device, one configuration, one interface of that class."""
    device = bytes([18, 1]) + bytes(16)
    config = bytes([9, 2, 18, 0, 1, 1, 0, 0x80, 50])
    interface = bytes([9, 4, 0, 0, 2, interface_class, 6, 5, 0])
    with open(path, "wb") as fh:
        fh.write(device + config + interface)


class Reflash(Folder):
    def setUp(self):
        super().setUp()
        Shelly.on, Shelly.calls = True, []
        os.makedirs(self.path("bin"))
        os.makedirs(self.path("golden"))
        os.makedirs(self.path("usb", "2-1"))
        write(self.path("bin", "rkdeveloptool"), FAKE_FLASHER, 0o755)
        write(self.path("bin", "pinctrl"), '#!/bin/sh\necho "pinctrl $*" >> "$FAKE_DIR/calls"\n', 0o755)
        write(self.path("usb", "2-1", "idVendor"), "2207\n")
        write(self.path("usb", "2-1", "authorized"), "0")
        offers(self.path("usb", "2-1", "descriptors"), 0xFF)  # Rockchip's recovery device
        write(self.path("golden", "loader.bin"), "loader")
        write(self.path("disk9"), "s" * 32768 * 512)
        write(self.path("disk1"), "e" * 80000 * 512)
        url = "http://127.0.0.1:%d" % serve(self, Shelly).server_port
        self.conf = {"HA_PLUG_URL": url, "HA_PLUG_PASSWORD_FILE": write(self.path("pw"), PASSWORD),
                     "HA_REFEREE_STATE": self.dir, "HA_BOARD_USB_PORT": "2-1", "HA_USB_SYSFS": self.path("usb"),
                     "HA_SCRATCH_DIR": self.dir, "HA_REFEREE_SPARE": self.path("run", "resets.json")}
        patch = mock.patch.dict(os.environ, {"PATH": self.path("bin") + ":" + os.environ["PATH"], "FAKE_DIR": self.dir})
        patch.start()
        self.addCleanup(patch.stop)
        self.board = reflash.Board(self.conf, self.path("golden"), hashlib.sha256(b"loader").hexdigest(),
                                   sleep=lambda s: None)

    def calls(self):
        try:
            with open(self.path("calls")) as fh:
                return fh.read().splitlines()
        except FileNotFoundError:
            return []

    def blocked(self):
        with open(self.path("usb", "2-1", "authorized")) as fh:
            return fh.read() == "0"

    def test_capture_then_restore_brings_the_disks_back_and_leaves_the_port_blocked(self):
        self.board.capture()
        self.assertTrue(self.blocked())
        calls = self.calls()
        self.assertEqual(calls[:4], ["pinctrl set 17 op dh", "ld", "pinctrl set 17 op dl",
                                     "db " + self.path("golden", "loader.bin")])
        self.assertIn("cs 9", calls)
        self.assertIn("cs 1", calls)
        self.board.verify()
        write(self.path("disk1"), "agent was here")
        self.board.restore()
        with open(self.path("disk1"), "rb") as fh:
            self.assertEqual(fh.read(3), b"eee")
        self.assertTrue(self.blocked())
        self.assertEqual(self.calls()[-1], "rd")

    def test_a_changed_golden_image_is_refused_before_the_board_is_touched(self):
        self.board.capture()
        os.remove(self.path("calls"))
        write(self.path("golden", "system.img"), "tampered")
        with self.assertRaisesRegex(reflash.Refused, "does not match golden.sha256"):
            self.board.restore()
        self.assertEqual(self.calls(), [])

    def test_no_room_for_the_read_back_stops_before_the_board_is_touched(self):
        self.board.capture()
        os.remove(self.path("calls"))
        with mock.patch.object(reflash.shutil, "disk_usage", return_value=mock.Mock(free=1000)), \
                self.assertRaisesRegex(reflash.Refused, "MB free"):
            self.board.restore()
        self.assertEqual(self.calls(), [])

    def test_a_bad_write_is_noticed(self):
        self.board.capture()
        with mock.patch.dict(os.environ, {"FAKE_BAD_WRITE": "1"}), self.assertRaisesRegex(reflash.Refused, "read back"):
            self.board.restore()
        self.assertTrue(self.blocked())

    def test_no_usb_port_setting_means_the_power_is_not_touched(self):
        self.conf["HA_BOARD_USB_PORT"] = ""
        with self.assertRaisesRegex(reflash.Refused, "HA_BOARD_USB_PORT"):
            self.board.capture()
        self.assertEqual((self.calls(), Shelly.calls), ([], []))

    def test_something_else_on_the_port_is_never_let_in(self):
        write(self.path("usb", "2-1", "idVendor"), "046d\n")  # "I am a keyboard"
        with self.assertRaisesRegex(reflash.Refused, "did not appear in recovery mode"):
            self.board.capture()
        self.assertTrue(self.blocked())
        self.assertEqual(self.calls(), ["pinctrl set 17 op dh", "pinctrl set 17 op dl"])

    def test_a_gadget_posing_as_the_recovery_device_is_never_let_in(self):
        for interface_class in (0x02, 0x03, 0x08, 0x0A):  # network, keyboard, disk, network data
            offers(self.path("usb", "2-1", "descriptors"), interface_class)
            with self.assertRaisesRegex(reflash.Refused, "not let in", msg=interface_class):
                self.board.capture()
            self.assertTrue(self.blocked())
        self.assertNotIn("ld", self.calls())
        self.assertFalse(reflash.vendor_only(b""))

    def test_the_golden_copy_is_not_overwritten_by_accident(self):
        self.board.capture()
        write(self.path("disk1"), "agent was here" + "x" * 80000 * 512)
        os.remove(self.path("calls"))
        with self.assertRaisesRegex(reflash.Refused, "--replace-golden"):
            self.board.capture()
        self.assertEqual(self.calls(), [])
        with open(self.path("golden", "system.img"), "rb") as fh:
            self.assertEqual(fh.read(3), b"eee")
        self.board.capture(replace=True)

    def test_a_full_disk_stops_neither_the_restore_nor_the_read_back(self):
        self.board.capture()
        os.remove(self.path("calls"))
        real, golden = shutil.disk_usage, self.path("golden")
        full = lambda path: mock.Mock(free=0) if str(path).startswith(golden) else real(path)
        nothing_to_write_to = mock.patch.object(plug.Guard, "_write", side_effect=OSError(28, "No space left"))
        with mock.patch.object(reflash.shutil, "disk_usage", side_effect=full), nothing_to_write_to, \
                mock.patch.object(reflash, "CHUNK_SECTORS", 10000), contextlib.redirect_stderr(io.StringIO()):
            self.board.restore()
        self.assertEqual(self.calls()[-1], "rd")
        reads = [c.split() for c in self.calls() if c.startswith("rl ")]
        self.assertGreater(len(reads), 5)  # in pieces
        self.assertEqual(sum(int(c[2]) for c in reads), 32768 + 80000)
        self.assertEqual([f for f in os.listdir(self.dir) if f.startswith("ha-readback-")], [])

    def test_restore_needs_both_words(self):
        self.board.capture()
        env = {**self.conf, "HA_GOLDEN_DIR": self.path("golden")}
        os.remove(self.path("calls"))
        with mock.patch.dict(os.environ, env), mock.patch.object(reflash, "pinned",
                return_value=hashlib.sha256(b"loader").hexdigest()), \
                contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(reflash.main(["restore"]), 0)
            self.assertEqual(reflash.main(["restore", "--apply"]), 1)
        self.assertEqual(self.calls(), [])


class Gadget(Folder):
    def gadget(self, *args):
        return bash("pi5-referee/hid-gadget.sh", *args, env={"HA_CONFIGFS": self.dir, "HA_UDC_DIR": self.path("udc")})

    def test_keyboard_only_detached_until_asked(self):
        os.makedirs(self.path("udc", "1000480000.usb"))
        os.makedirs(self.path("usb_gadget"))
        g = self.path("usb_gadget", "ha-keyboard")
        self.assertEqual(self.gadget("setup").returncode, 0)
        self.assertFalse(os.path.exists(g), "dry run changed something")
        self.assertEqual(self.gadget("--apply", "setup").returncode, 0)
        self.assertEqual(os.listdir(os.path.join(g, "functions")), ["hid.usb0"])
        self.assertEqual(os.path.getsize(os.path.join(g, "functions", "hid.usb0", "report_desc")), 63)
        self.assertEqual(self.gadget("status").stdout.strip(), "detached")
        self.assertEqual(self.gadget("--apply", "attach").returncode, 0)
        self.assertEqual(self.gadget("status").stdout.strip(), "ATTACHED")
        self.gadget("--apply", "detach")
        self.assertEqual(self.gadget("status").stdout.strip(), "detached")

    def test_anything_but_a_keyboard_refuses(self):
        os.makedirs(self.path("udc", "x"))
        os.makedirs(self.path("usb_gadget", "ha-keyboard", "functions", "mass_storage.0"))
        self.assertNotEqual(self.gadget("--apply", "attach").returncode, 0)
        shutil.rmtree(self.path("usb_gadget"))
        os.makedirs(self.path("usb_gadget", "g_ether"))
        self.assertNotEqual(self.gadget("--apply", "setup").returncode, 0)


class PiInstall(Folder):
    def test_dry_run(self):
        conf = write(self.path("conf"), read("pi5-referee", "pi5-referee.conf")
                     .replace("HA_BOARD_IP=\n", "HA_BOARD_IP=10.40.0.10\n")
                     .replace("HA_BOARD_USB_PORT=\n", "HA_BOARD_USB_PORT=2-1\n"))
        write(self.path("cmdline.txt"), "console=tty1\n")
        write(self.path("config.txt"), "\n")
        out = bash("pi5-referee/install.sh", "--conf", conf, "install", env={"HA_FIRMWARE_DIR": self.dir})
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertLess(out.stdout.index("ct state established,related accept"),
                        out.stdout.index("ip saddr 10.40.0.10 counter drop"))
        for part in ('KERNEL!="2-1", KERNEL!="2-1.*", ATTR{authorized}="1"', "usbcore.authorized_default=0",
                     "dtoverlay=dwc2,dr_mode=peripheral", "install g_ether /bin/false",
                     "+ systemctl enable --now ha-referee-walls ha-referee-serial\n"):
            self.assertIn(part, out.stdout)
        with open(self.path("cmdline.txt")) as fh:
            self.assertEqual(fh.read(), "console=tty1\n")

    def test_without_a_usb_port_it_warns(self):
        out = bash("pi5-referee/install.sh", "--conf", self.path("none"), "install", env={"HA_FIRMWARE_DIR": self.dir})
        self.assertIn("DO NOT leave the board's USB cable plugged in", out.stdout)
        self.assertNotIn("authorized_default", out.stdout)


class UploadAlarm(Folder):
    def test_meter_counts_an_hour_and_survives_a_counter_reset(self):
        meter = alarm.Meter(200)
        self.assertEqual(meter.add(1000, 0), 0)
        self.assertEqual(meter.add(1150, 300), 150)
        self.assertEqual(meter.add(80, 600), 230)
        self.assertTrue(meter.over(230))
        self.assertEqual(meter.add(80, 600 + 3600), 0)

    def test_alerts_once_and_when_it_cannot_watch(self):
        counter = [0]

        class Controller(Quiet):
            def do_GET(self):
                assert self.headers["X-API-KEY"] == "k"
                self.send({"data": [{"mac": "AA:BB", "wired-rx_bytes": counter[0], "wired-tx_bytes": 10 ** 12}]})
        conf = {"HA_UNIFI_URL": "http://127.0.0.1:%d" % serve(self, Controller).server_port, "HA_BOARD_MAC": "aa:bb",
                "HA_UNIFI_KEY_FILE": write(self.path("k"), "k\n"), "HA_SERIAL_DIR": self.dir}
        meter, state = alarm.Meter(200_000_000), {}
        with contextlib.redirect_stdout(io.StringIO()):
            alarm.check(conf, meter, state, 0)
            for step in (1, 2, 3):
                counter[0] = step * 150_000_000
                alarm.check(conf, meter, state, step * 300)
            conf["HA_BOARD_MAC"] = "cc:dd"
            for step in range(8):
                alarm.check(conf, meter, state, 2000 + step)
        with open(self.path("alerts.log")) as fh:
            lines = fh.read().splitlines()
        self.assertEqual(len(lines), 2, lines)
        self.assertIn("uploaded 300 MB", lines[0])
        self.assertIn("cannot watch", lines[1])

    def test_no_plain_http_to_a_controller_and_no_unpinned_certificate(self):
        conf = {"HA_UNIFI_URL": "http://192.168.1.1", "HA_UNIFI_KEY_FILE": write(self.path("k"), "k")}
        with self.assertRaisesRegex(OSError, "must be https"):
            alarm.fetch(conf)


if __name__ == "__main__":
    unittest.main()
