#!/usr/bin/env python3
"""Unit tests for scan.py. Every private-looking value is built at run time from parts,
so this file itself carries no literal address, host name or home path."""
import io
import os
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import scan  # noqa: E402

SCAN = os.path.join(HERE, "scan.py")


def ip(*parts):
    return ".".join(str(p) for p in parts)


def dns(label, suffix):
    return label + "." + suffix


def scanner(deny=None, allow=None):
    rx = None
    if deny:
        rx = scan.re.compile(
            r"(?<![A-Za-z0-9_])(?:%s)(?![A-Za-z0-9_])" % "|".join(scan.re.escape(d) for d in deny),
            scan.re.I,
        )
    return scan.Scanner(rx, allow or [])


def mk(text):
    # '@@' stands for the marker keyword, so this file has no literal marker of its own
    return text.replace("@@", "host-" + "hygiene:")


def rules(line, **kw):
    found, _ = scanner(**kw).scan_line("f.txt", 1, mk(line), None)
    return sorted(r for r, _ in found)


class RuleTests(unittest.TestCase):
    def test_private_ipv4_ranges(self):
        for addr in (ip(10, 0, 0, 1), ip(10, 255, 255, 255), ip(172, 16, 0, 1),
                     ip(172, 31, 255, 255), ip(192, 168, 0, 1), ip(192, 168, 255, 255)):
            self.assertEqual(rules("host=" + addr), ["private-ipv4"], addr)

    def test_private_ipv4_boundaries(self):
        for addr in (ip(172, 15, 0, 1), ip(172, 32, 0, 1), ip(192, 167, 0, 1),
                     ip(192, 169, 0, 1), ip(11, 0, 0, 1), ip(9, 255, 255, 255)):
            self.assertEqual(rules("host=" + addr), [], addr)

    def test_cgnat_tailnet_boundaries(self):
        self.assertEqual(rules(ip(100, 63, 255, 255)), [])
        self.assertEqual(rules(ip(100, 64, 0, 0)), ["cgnat-tailnet"])
        self.assertEqual(rules(ip(100, 127, 255, 255)), ["cgnat-tailnet"])
        self.assertEqual(rules(ip(100, 128, 0, 0)), [])

    def test_link_local_and_ula(self):
        self.assertEqual(rules(ip(169, 254, 1, 1)), ["link-local-ula"])
        self.assertEqual(rules(ip(169, 253, 1, 1)), [])
        self.assertEqual(rules("addr " + ":".join(["fd7a", "115c", "a1e0", "", "1"])), ["link-local-ula"])
        self.assertEqual(rules("addr " + ":".join(["fe80", "", "1"])), ["link-local-ula"])
        self.assertEqual(rules("addr " + "2001:db8::1"), [])

    def test_public_loopback_and_documentation_ranges_pass(self):
        for addr in (ip(8, 8, 8, 8), ip(127, 0, 0, 1), ip(0, 0, 0, 0), ip(192, 0, 2, 7),
                     ip(198, 51, 100, 7), ip(203, 0, 113, 7)):
            self.assertEqual(rules("ip " + addr), [], addr)

    def test_longer_dotted_numbers_and_versions_do_not_trip(self):
        self.assertEqual(rules("version " + ip(1, 10, 0, 0, 1)), [])
        self.assertEqual(rules("pkg v" + ip(10, 2, 3, 4)), [])
        self.assertEqual(rules("ip " + ip(10, 0, 0, 1) + ".5"), [])
        self.assertEqual(rules("bad " + ip(10, 0, 0, 999)), [])

    def test_address_inside_url_and_with_port_trips(self):
        self.assertEqual(rules("http://" + ip(10, 0, 0, 1) + ":8080/x"), ["private-ipv4"])
        self.assertEqual(rules("see " + ip(192, 168, 1, 5) + "."), ["private-ipv4"])

    def test_local_hostnames(self):
        for suf in ("local", "lan", "home", "internal", "home.arpa", "ts.net"):
            self.assertEqual(rules("ssh " + dns("box-1", suf)), ["local-hostname"], suf)
        self.assertEqual(rules("ssh " + dns("box-1.tailabc", "ts.net")), ["local-hostname"])
        self.assertEqual(rules("ssh " + dns("BOX", "LAN")), ["local-hostname"])

    def test_hostname_negatives(self):
        self.assertEqual(rules("self" + ".lo" + "cal = 1"), [])
        self.assertEqual(rules("x = threading" + ".lo" + "cal()"), [])
        self.assertEqual(rules("mod" + ".inter" + "nal.thing"), [])
        self.assertEqual(rules("ssh " + dns("box", "example.com")), [])
        self.assertEqual(rules("ssh " + dns("box", "locality")), [])

    def test_home_paths(self):
        for tpl in ("/home/%s/code", "/Users/%s/code", "C:\\Users\\%s\\code", "/home/%s"):
            self.assertEqual(rules("cd " + tpl % "alice"), ["home-path"], tpl)

    def test_home_path_placeholders_pass(self):
        for name in ("<user>", "$USER", "${USER}", "runner", "user", "username", "root", "example"):
            self.assertEqual(rules("cd /home/" + name + "/x"), [], name)
            self.assertEqual(rules("cd /Users/" + name + "/x"), [], name)

    def test_denylist(self):
        d = ["testhost-alpha", "testhost-beta"]
        self.assertEqual(rules("ssh testhost-alpha now", deny=d), ["denylist"])
        self.assertEqual(rules("ssh TESTHOST-BETA.example", deny=d), ["denylist"])
        self.assertEqual(rules("ssh testhost-alphabet", deny=d), [])
        self.assertEqual(rules("ssh xtesthost-alpha", deny=d), [])
        self.assertEqual(rules("ssh testhost-alpha", deny=None), [])

    def test_masking_never_shows_full_match(self):
        self.assertNotIn("168", scan.mask("private-ipv4", ip(192, 168, 1, 5)))
        self.assertEqual(scan.mask("denylist", "testhost-alpha"), "t***a")
        self.assertEqual(scan.mask("local-hostname", dns("box-1", "lan")), "***.lan")
        self.assertEqual(scan.mask("home-path", "alice"), "/***/")


class MarkerTests(unittest.TestCase):
    def test_marker_with_reason_allows_that_rule(self):
        line = "x = '%s'  # @@ allow private-ipv4 -- documented fixture" % ip(10, 0, 0, 1)
        self.assertEqual(rules(line), [])

    def test_marker_without_reason_fails(self):
        line = "x = '%s'  # @@ allow private-ipv4" % ip(10, 0, 0, 1)
        self.assertEqual(rules(line), ["bad-allow-marker", "private-ipv4"])
        line = "x = '%s'  # @@ allow private-ipv4 --" % ip(10, 0, 0, 1)
        self.assertEqual(rules(line), ["bad-allow-marker", "private-ipv4"])

    def test_marker_for_other_rule_does_not_help(self):
        line = "x = '%s'  # @@ allow home-path -- fixture" % ip(10, 0, 0, 1)
        self.assertEqual(rules(line), ["private-ipv4"])

    def test_denylist_cannot_be_allowed(self):
        line = "testhost-alpha  # @@ allow denylist -- nope"
        self.assertEqual(rules(line, deny=["testhost-alpha"]), ["bad-allow-marker", "denylist"])

    def test_unknown_rule_in_marker_fails(self):
        self.assertEqual(rules("# @@ allow nonsense -- why not"), ["bad-allow-marker"])

    def test_html_and_block_comment_markers(self):
        a = ip(10, 0, 0, 1)
        self.assertEqual(rules("<!-- %s @@ allow private-ipv4 -- doc example -->" % a), [])
        self.assertEqual(rules("/* %s @@ allow private-ipv4 -- doc example */" % a), [])

    def test_allow_next_line(self):
        s = scanner()
        found, nm = s.scan_line("f", 1, mk("# @@ allow-next-line private-ipv4 -- fixture"), None)
        self.assertEqual((found, nm), ([], {"private-ipv4"}))
        found, _ = s.scan_line("f", 2, "addr " + ip(10, 0, 0, 1), nm)
        self.assertEqual(found, [])
        found, _ = s.scan_line("f", 3, "addr " + ip(10, 0, 0, 1), None)
        self.assertEqual([r for r, _ in found], ["private-ipv4"])

    def test_file_allowlist(self):
        s = scanner(allow=[("*.json", "private-ipv4")])
        found, _ = s.scan_line("a/b.json", 1, ip(10, 0, 0, 1), None)
        self.assertEqual(found, [])
        found, _ = s.scan_line("a/b.txt", 1, ip(10, 0, 0, 1), None)
        self.assertEqual(len(found), 1)


class GitTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = os.path.join(self.tmp.name, "r")
        os.mkdir(self.repo)
        self.env = dict(os.environ)
        self.env.pop("CI", None)
        self.env.pop("GITHUB_ACTIONS", None)
        self.env["HOME"] = self.tmp.name
        self.env.pop("HOST_DENYLIST", None)
        self.env.pop("HOST_DENYLIST_FILE", None)
        self.git("init", "-q", "-b", "main")
        self.git("config", "user.email", "t@example.com")
        self.git("config", "user.name", "t")
        self.git("config", "commit.gpgsign", "false")
        self.write("README", "clean\n")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "init")
        self.deny = os.path.join(self.tmp.name, "deny.txt")
        with open(self.deny, "w") as fh:
            fh.write("# comment\n\ntesthost-alpha\n")

    def tearDown(self):
        self.tmp.cleanup()

    def git(self, *a):
        return subprocess.run(["git", "-C", self.repo, *a], check=True, env=self.env,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True).stdout

    def write(self, name, text, mode="w"):
        p = os.path.join(self.repo, name)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, mode) as fh:
            fh.write(text)

    def run_scan(self, *args, stdin=None, env=None):
        e = dict(self.env)
        e.update(env or {})
        r = subprocess.run([sys.executable, SCAN, "-C", self.repo, "--denylist-file", self.deny, *args],
                           input=stdin, env=e, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        return r.returncode, r.stdout, r.stderr

    def test_staged_blocks_added_leak_only(self):
        self.write("a.txt", "see " + ip(10, 1, 2, 3) + "\n")
        self.git("add", "a.txt")
        rc, out, _ = self.run_scan("--staged")
        self.assertEqual(rc, 1)
        self.assertIn("a.txt:1: private-ipv4", out)
        self.assertNotIn(ip(10, 1, 2, 3), out)

    def test_staged_removal_of_bad_line_is_fine(self):
        self.write("a.txt", "see " + ip(10, 1, 2, 3) + "\n")
        self.git("add", "a.txt")
        self.git("commit", "-q", "-m", "bad", "--no-verify")
        self.write("a.txt", "see nothing\n")
        self.git("add", "a.txt")
        rc, out, _ = self.run_scan("--staged")
        self.assertEqual((rc, out), (0, ""))

    def test_staged_unchanged_old_leak_not_reported(self):
        self.write("a.txt", "see " + ip(10, 1, 2, 3) + "\n")
        self.git("add", "a.txt")
        self.git("commit", "-q", "-m", "bad", "--no-verify")
        self.write("b.txt", "fine\n")
        self.git("add", "b.txt")
        rc, _, _ = self.run_scan("--staged")
        self.assertEqual(rc, 0)

    def test_added_line_starting_with_plus_signs_is_still_scanned(self):
        self.write("a.txt", "++ " + ip(10, 1, 2, 3) + "\n")
        self.git("add", "a.txt")
        rc, out, _ = self.run_scan("--staged")
        self.assertEqual(rc, 1)
        self.assertIn("a.txt:1:", out)

    def test_line_numbers_are_right(self):
        self.write("a.txt", "one\ntwo\n" + ip(192, 168, 7, 7) + "\n")
        self.git("add", "a.txt")
        _, out, _ = self.run_scan("--staged")
        self.assertIn("a.txt:3: private-ipv4", out)

    def test_diff_mode(self):
        self.git("checkout", "-q", "-b", "topic")
        self.write("a.txt", "x " + ip(100, 70, 1, 1) + "\n")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "c", "--no-verify")
        rc, out, _ = self.run_scan("--diff", "main..topic")
        self.assertEqual(rc, 1)
        self.assertIn("cgnat-tailnet", out)
        rc, _, _ = self.run_scan("--diff", "main..main")
        self.assertEqual(rc, 0)

    def test_push_catches_no_verify_commit(self):
        self.git("checkout", "-q", "-b", "topic")
        self.write("a.txt", "host testhost-alpha here\n")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "c", "--no-verify")
        head = self.git("rev-parse", "HEAD").strip()
        base = self.git("rev-parse", "main").strip()
        rc, out, _ = self.run_scan("--push", stdin="refs/heads/topic %s refs/heads/topic %s\n" % (head, base))
        self.assertEqual(rc, 1)
        self.assertIn("denylist: t***a", out)
        self.assertNotIn("testhost-alpha", out)

    def test_push_new_branch_and_delete(self):
        self.git("checkout", "-q", "-b", "topic")
        self.write("a.txt", "x " + ip(10, 9, 9, 9) + "\n")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "c", "--no-verify")
        head = self.git("rev-parse", "HEAD").strip()
        rc, _, _ = self.run_scan("--push", stdin="refs/heads/topic %s refs/heads/topic %s\n" % (head, "0" * 40))
        self.assertEqual(rc, 1)
        rc, _, _ = self.run_scan("--push", stdin="(delete) %s refs/heads/topic %s\n" % ("0" * 40, head))
        self.assertEqual(rc, 0)

    def test_tree_and_history_first_seen(self):
        self.write("a.txt", "x " + ip(10, 9, 9, 9) + "\n")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "leak", "--no-verify")
        first = self.git("rev-parse", "--short", "HEAD").strip()
        self.write("a.txt", "x " + ip(10, 9, 9, 9) + "\nmore\n")
        self.git("commit", "-q", "-am", "touch", "--no-verify")
        rc, out, _ = self.run_scan("--tree")
        self.assertEqual(rc, 1)
        self.assertIn("a.txt:1: private-ipv4", out)
        rc, out, _ = self.run_scan("--history")
        self.assertEqual(rc, 1)
        self.assertIn("[%s]" % first, out)
        self.assertEqual(out.count("a.txt:1:"), 1)

    def test_tree_skips_binary_and_clean_repo_passes(self):
        self.write("blob.bin", b"\0" + ip(10, 0, 0, 1).encode(), mode="wb")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "bin", "--no-verify")
        rc, _, _ = self.run_scan("--tree")
        self.assertEqual(rc, 0)

    def test_allowlist_file_needs_reason(self):
        self.write("tools/host-hygiene/allowlist.txt", "*.json private-ipv4\n")
        rc, _, err = self.run_scan("--tree")
        self.assertEqual(rc, 2)
        self.assertIn("needs", err)

    def test_allowlist_file_cannot_allow_denylist(self):
        self.write("tools/host-hygiene/allowlist.txt", "* denylist because\n")
        rc, _, err = self.run_scan("--tree")
        self.assertEqual(rc, 2)
        self.assertIn("cannot be allowlisted", err)

    def test_allowlist_file_with_reason_works(self):
        self.write("tools/host-hygiene/allowlist.txt", "fixtures/*.json private-ipv4 recorded sample\n")
        self.write("fixtures/a.json", '{"a": "%s"}\n' % ip(10, 0, 0, 1))
        self.git("add", "-A")
        rc, out, _ = self.run_scan("--staged")
        self.assertEqual((rc, out), (0, ""))

    def test_require_denylist_fails_closed(self):
        missing = os.path.join(self.tmp.name, "nope.txt")
        r = subprocess.run([sys.executable, SCAN, "-C", self.repo, "--denylist-file", missing,
                            "--require-denylist", "--tree"], env=self.env,
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        self.assertEqual(r.returncode, 2)
        self.assertIn("required", r.stderr)

    def test_denylist_from_env_secret(self):
        self.write("a.txt", "host testhost-alpha\n")
        self.git("add", "-A")
        r = subprocess.run([sys.executable, SCAN, "-C", self.repo, "--require-denylist", "--staged"],
                           env=dict(self.env, HOST_DENYLIST="testhost-alpha\n"),
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        self.assertEqual(r.returncode, 1)
        r = subprocess.run([sys.executable, SCAN, "-C", self.repo, "--require-denylist", "--staged"],
                           env=dict(self.env, HOST_DENYLIST="  \n"),
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        self.assertEqual(r.returncode, 2)

    def test_absent_denylist_warns_and_still_runs_generic_rules(self):
        self.write("a.txt", "x " + ip(10, 9, 9, 9) + "\n")
        self.git("add", "-A")
        missing = os.path.join(self.tmp.name, "nope.txt")
        r = subprocess.run([sys.executable, SCAN, "-C", self.repo, "--denylist-file", missing, "--staged"],
                           env=self.env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        self.assertEqual(r.returncode, 1)
        self.assertIn("WARNING", r.stderr)

    def test_reveal_refused_in_ci(self):
        rc, _, err = self.run_scan("--tree", "--reveal", env={"GITHUB_ACTIONS": "true"})
        self.assertEqual(rc, 2)
        self.assertIn("refused", err)

    def test_reveal_locally_shows_value_but_never_denylist(self):
        self.write("a.txt", "x " + ip(10, 9, 9, 9) + " testhost-alpha\n")
        self.git("add", "-A")
        rc, out, _ = self.run_scan("--staged", "--reveal")
        self.assertIn(ip(10, 9, 9, 9), out)
        self.assertNotIn("testhost-alpha", out)

    def test_hook_installer_idempotent_and_runs(self):
        os.makedirs(os.path.join(self.repo, "tools/host-hygiene"))
        for name in ("scan.py", "install-hook.sh"):
            with open(os.path.join(HERE, name)) as src, \
                    open(os.path.join(self.repo, "tools/host-hygiene", name), "w") as dst:
                dst.write(src.read())
        self.write("tools/host-hygiene/allowlist.txt", "# none\n")
        for _ in range(2):
            subprocess.run(["sh", os.path.join(self.repo, "tools/host-hygiene/install-hook.sh")],
                           check=True, env=self.env, cwd=self.repo,
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        for hook in ("pre-commit", "pre-push"):
            with open(os.path.join(self.repo, ".git/hooks", hook)) as fh:
                body = fh.read()
            self.assertEqual(body.count(">>> host-hygiene >>>"), 1, hook)
        self.env["HOST_DENYLIST_FILE"] = self.deny
        self.write("a.txt", "x " + ip(10, 9, 9, 9) + "\n")
        self.git("add", "a.txt")
        r = subprocess.run(["git", "-C", self.repo, "commit", "-m", "bad"], env=self.env,
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("private-ipv4", r.stdout + r.stderr)


class SelfScanTests(unittest.TestCase):
    def test_tool_files_are_clean(self):
        s = scanner()
        for name in os.listdir(HERE):
            if name.endswith((".py", ".sh", ".md", ".txt")):
                with open(os.path.join(HERE, name), encoding="utf-8") as fh:
                    pm = None
                    for i, line in enumerate(fh, 1):
                        found, pm = s.scan_line(name, i, line.rstrip("\n"), pm)
                        self.assertEqual(found, [], "%s:%d" % (name, i))


if __name__ == "__main__":
    unittest.main(verbosity=1)
