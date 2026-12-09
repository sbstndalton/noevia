#!/usr/bin/env python3
"""host-hygiene: keep private network details out of public repositories.

Standard library only. Blocks, in the lines a change ADDS:

  private-ipv4     RFC1918 addresses
  cgnat-tailnet    the carrier-grade NAT / tailnet range
  link-local-ula   IPv4 link-local and IPv6 link-local / unique-local literals
  local-hostname   names ending in .local .lan .home .internal .home.arpa .ts.net
  home-path        home directories of a real user (unix, mac, windows)
  denylist         every name in a PRIVATE denylist file kept outside the repo

Modes: --staged (pre-commit), --push (pre-push, reads ref lines on stdin),
--diff A..B (CI), --tree (every tracked file), --history (all added lines ever).

Exit codes: 0 clean, 1 findings, 2 usage or configuration error.
Output never shows a full match: matches are masked unless --reveal (local only).
"""
import argparse
import fnmatch
import ipaddress
import os
import re
import subprocess
import sys
import time

RULES = (
    "private-ipv4",
    "cgnat-tailnet",
    "link-local-ula",
    "local-hostname",
    "home-path",
    "denylist",
    "bad-allow-marker",
)
# These can never be waived: a real host name must not live in a public repo at all.
NOT_ALLOWABLE = {"denylist", "bad-allow-marker"}
ALLOWABLE = [r for r in RULES if r not in NOT_ALLOWABLE]

DEFAULT_DENYLIST = "~/.config/noevia/private-hosts.txt"
ALLOWLIST_PATH = "tools/host-hygiene/allowlist.txt"
MAX_FILE_BYTES = 1_000_000
MAX_LINE_CHARS = 20_000

SKIP_GLOBS = (
    "*.lock", "package-lock.json", "pnpm-lock.yaml", "yarn.lock", "Cargo.lock",
    "*.min.js", "*.min.css", "*.map",
    "*.png", "*.jpg", "*.jpeg", "*.gif", "*.ico", "*.webp", "*.pdf", "*.zip",
    "*.gz", "*.tgz", "*.woff", "*.woff2", "*.ttf", "*.wasm", "*.onnx", "*.gguf",
    "*.bin", "*.safetensors", "*.mp3", "*.mp4", "*.wav", "*.parquet", "*.sqlite",
)

IPV4 = re.compile(r"(?<![\w.])(\d{1,3}(?:\.\d{1,3}){3})(?!\w|\.\d)")
IPV6 = re.compile(
    r"(?<![\w:])((?:f[cd][0-9a-f]{2}|fe[89ab][0-9a-f])(?::[0-9a-f]{0,4}){2,7})(?![\w:])",
    re.I,
)
HOST = re.compile(
    r"(?<![\w.-])((?:[a-z0-9](?:[a-z0-9-]*[a-z0-9])?\.)+"
    r"(?:local|lan|home|internal|home\.arpa|ts\.net))(?![\w-])(?!\.\w)",
    re.I,
)
# attribute chains such as self.local or threading.local are code, not hosts
CODE_HEADS = {
    "self", "this", "cls", "threading", "window", "globalthis", "process",
    "ctx", "req", "res", "opts", "options", "config", "state", "props", "args",
    "ns", "env", "std", "os", "sys",
}
HOMEP = re.compile(
    r"(?<![\w.-])/home/([A-Za-z0-9_][^/\s\"'`<>${}:;,)\]*]*)(?=[/\s\"'`,;)\]}]|$)"
    r"|(?<![\w.-])/Users/([A-Za-z0-9_][^/\s\"'`<>${}:;,)\]*]*)(?=[/\s\"'`,;)\]}]|$)"
    r"|(?<![\w])[A-Za-z]:[\\/]+Users[\\/]+([A-Za-z0-9_][^\\/\s\"'`<>${}:;,)\]*]*)(?=[\\/\s\"'`,;)\]}]|$)"
)
PLACEHOLDER_USERS = {
    "user", "users", "username", "you", "yourname", "your-user", "your_user",
    "runner", "ubuntu", "root", "example", "node", "app", "appuser", "nonroot",
    "circleci", "vagrant", "builder", "me", "name", "someone", "shared",
    "public", "default", "home", "deploy", "ci", "dev", "www-data", "foo", "bar",
}

MARKER = re.compile(r"host-hygiene:\s*(allow-next-line|allow)\b(.*)$")
MARKER_BODY = re.compile(
    r"^\s+([a-z][a-z0-9-]*(?:\s*,\s*[a-z][a-z0-9-]*)*)\s+--\s+(\S.{2,}?)"
    r"\s*(?:-->|\*/|#\}|\}\})?\s*$"
)


def ci_env():
    return bool(os.environ.get("GITHUB_ACTIONS") or os.environ.get("CI"))


def mask(rule, tok):
    if rule == "denylist":
        return "%s***%s" % (tok[0], tok[-1]) if len(tok) > 1 else "***"
    if rule in ("private-ipv4", "cgnat-tailnet"):
        return tok.split(".")[0] + ".***"
    if rule == "link-local-ula":
        return tok[:4] + "***"
    if rule == "local-hostname":
        host = tok.lower()
        for suf in (".home.arpa", ".ts.net", ".local", ".lan", ".home", ".internal"):
            if host.endswith(suf):
                return "***" + suf
        return "***"
    if rule == "home-path":
        return "/***/"
    return "***"


def classify_ipv4(text):
    try:
        ip = ipaddress.IPv4Address(text)
    except ValueError:
        return None
    # (first octet, second octet, prefix length); built at run time so this file carries no literal
    for rule, nets in (
        ("private-ipv4", ((10, 0, 8), (172, 16, 12), (192, 168, 16))),
        ("cgnat-tailnet", ((100, 64, 10),)),
        ("link-local-ula", ((169, 254, 16),)),
    ):
        for a, b, plen in nets:
            if ip in ipaddress.IPv4Network("%d.%d.0.0/%d" % (a, b, plen)):
                return rule
    return None


def load_denylist(path_hint, require):
    """Return (compiled regex or None, source string or None)."""
    lines = None
    src = None
    cands = []
    if path_hint:
        cands.append(path_hint)
    if os.environ.get("HOST_DENYLIST_FILE"):
        cands.append(os.environ["HOST_DENYLIST_FILE"])
    cands.append(DEFAULT_DENYLIST)
    for c in cands:
        p = os.path.expanduser(c)
        if os.path.isfile(p):
            with open(p, encoding="utf-8", errors="replace") as fh:
                lines = fh.read().splitlines()
            src = "file"
            break
    if lines is None and os.environ.get("HOST_DENYLIST", "").strip():
        lines = os.environ["HOST_DENYLIST"].splitlines()
        src = "env"
    if lines is None:
        if require:
            sys.stderr.write(
                "host-hygiene: ERROR private denylist is required but not available "
                "(set the HOST_DENYLIST secret)\n"
            )
            sys.exit(2)
        sys.stderr.write(
            "host-hygiene: WARNING no private denylist found; generic rules only\n"
        )
        return None, None
    names = []
    for ln in lines:
        s = ln.strip()
        if s and not s.startswith("#"):
            names.append(s)
    if not names:
        if require:
            sys.stderr.write("host-hygiene: ERROR private denylist is empty\n")
            sys.exit(2)
        return None, src
    names.sort(key=len, reverse=True)
    rx = re.compile(
        r"(?<![A-Za-z0-9_])(?:%s)(?![A-Za-z0-9_])" % "|".join(re.escape(n) for n in names),
        re.I,
    )
    return rx, src


def load_allowlist(root):
    entries = []
    p = os.path.join(root, ALLOWLIST_PATH)
    if not os.path.isfile(p):
        return entries
    with open(p, encoding="utf-8") as fh:
        for n, raw in enumerate(fh, 1):
            s = raw.strip()
            if not s or s.startswith("#"):
                continue
            parts = s.split(None, 2)
            if len(parts) < 3 or not parts[2].strip():
                sys.stderr.write(
                    "host-hygiene: ERROR %s:%d allowlist entry needs 'path-glob rule-id reason'\n"
                    % (ALLOWLIST_PATH, n)
                )
                sys.exit(2)
            glob, rule = parts[0], parts[1]
            if rule not in ALLOWABLE:
                sys.stderr.write(
                    "host-hygiene: ERROR %s:%d rule '%s' cannot be allowlisted\n"
                    % (ALLOWLIST_PATH, n, rule)
                )
                sys.exit(2)
            entries.append((glob, rule))
    return entries


class Scanner:
    def __init__(self, denylist_rx, allow_entries):
        self.deny = denylist_rx
        self.allow = allow_entries
        self.skipped_long = 0

    def file_allowed(self, path, rule):
        return any(r == rule and fnmatch.fnmatch(path, g) for g, r in self.allow)

    def hits(self, line):
        out = []
        for m in IPV4.finditer(line):
            rule = classify_ipv4(m.group(1))
            if rule:
                out.append((rule, m.group(1)))
        for m in IPV6.finditer(line):
            out.append(("link-local-ula", m.group(1)))
        for m in HOST.finditer(line):
            tok = m.group(1)
            head = tok.split(".")[0].lower()
            tail_is_strong = tok.lower().endswith((".ts.net", ".home.arpa"))
            if not tail_is_strong:
                nxt = line[m.end():m.end() + 2]
                if head in CODE_HEADS or nxt[:1] in ("(", "["):
                    continue
            out.append(("local-hostname", tok))
        for m in HOMEP.finditer(line):
            user = next(g for g in m.groups() if g is not None)
            if user.lower() in PLACEHOLDER_USERS or user.startswith(("<", "$", "{", "%")):
                continue
            out.append(("home-path", user))
        if self.deny is not None:
            for m in self.deny.finditer(line):
                out.append(("denylist", m.group(0)))
        return out

    def scan_line(self, path, lineno, line, prev_marker):
        """Return (findings, marker_for_next_line). A finding is (rule, token)."""
        if len(line) > MAX_LINE_CHARS:
            self.skipped_long += 1
            return [], None
        found = self.hits(line)
        allowed = set()
        next_marker = None
        bad = False
        m = MARKER.search(line)
        if m:
            body = MARKER_BODY.match(m.group(2))
            rules = []
            if body:
                rules = [r.strip() for r in body.group(1).split(",")]
                if any(r not in ALLOWABLE for r in rules):
                    bad = True
            else:
                bad = True
            if not bad:
                if m.group(1) == "allow":
                    allowed |= set(rules)
                else:
                    next_marker = set(rules)
        if prev_marker:
            allowed |= prev_marker
        res = []
        for rule, tok in found:
            if rule in allowed or self.file_allowed(path, rule):
                continue
            res.append((rule, tok))
        if bad:
            res.append(("bad-allow-marker", "marker"))
        return res, next_marker


def git(root, *args, timeout=120):
    return subprocess.run(
        ["git", "-C", root, *args],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout,
    )


def repo_root(start):
    r = subprocess.run(
        ["git", "-C", start, "rev-parse", "--show-toplevel"],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
    )
    if r.returncode != 0:
        sys.stderr.write("host-hygiene: ERROR not inside a git repository\n")
        sys.exit(2)
    return r.stdout.strip()


def skip_path(path):
    base = os.path.basename(path)
    return any(fnmatch.fnmatch(base, g) or fnmatch.fnmatch(path, g) for g in SKIP_GLOBS)


def iter_diff_lines(stream):
    """Yield (commit, path, lineno, text) for every added line of a unified=0 diff stream."""
    commit = None
    path = None
    lineno = 0
    in_header = False
    for raw in stream:
        line = raw.decode("utf-8", errors="replace").rstrip("\n").rstrip("\r")
        if not in_header and line.startswith("commit:"):
            commit = line[7:]
            path = None
            continue
        if line.startswith("diff --git "):
            path = None
            in_header = True
            continue
        if in_header:
            if line.startswith("+++ "):
                p = line[4:]
                path = None if p == "/dev/null" else (p[2:] if p.startswith("b/") else p)
            elif line.startswith("@@"):
                in_header = False
            else:
                continue
        if line.startswith("@@"):
            m = re.match(r"@@ -\d+(?:,\d+)? \+(\d+)", line)
            lineno = int(m.group(1)) if m else 0
            continue
        if path is None or in_header:
            continue
        if line.startswith("+"):
            yield commit, path, lineno, line[1:]
            lineno += 1


class Report:
    def __init__(self, reveal):
        self.reveal = reveal
        self.counts = {}
        self.items = []

    def add(self, where, rule, tok, commit=None):
        self.counts[rule] = self.counts.get(rule, 0) + 1
        shown = tok if (self.reveal and rule != "denylist") else mask(rule, tok)
        self.items.append((where, rule, shown, commit))

    def total(self):
        return sum(self.counts.values())

    def print(self, with_commit=False):
        for where, rule, shown, commit in self.items:
            extra = " [%s]" % commit if (with_commit and commit) else ""
            print("%s: %s: %s%s" % (where, rule, shown, extra))
        if self.counts:
            summary = ", ".join("%s=%d" % (k, self.counts[k]) for k in sorted(self.counts))
            sys.stderr.write("host-hygiene: %d finding(s): %s\n" % (self.total(), summary))


def scan_diff_stream(scanner, stream, report, first_seen=None):
    prev = {}
    for commit, path, lineno, text in iter_diff_lines(stream):
        if skip_path(path):
            continue
        key = (commit, path)
        pm = prev.get(key)
        pm = pm[1] if pm and pm[0] == lineno - 1 else None
        found, nm = scanner.scan_line(path, lineno, text, pm)
        prev[key] = (lineno, nm)
        for rule, tok in found:
            if first_seen is not None:
                first_seen[(rule, path, lineno, tok)] = commit
            else:
                report.add("%s:%d" % (path, lineno), rule, tok, commit)


def run_git_diff(root, args, scanner, report, first_seen=None, timeout=300):
    cmd = ["git", "-C", root, *args]
    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    start = time.time()
    try:
        scan_diff_stream(scanner, proc.stdout, report, first_seen)
        while proc.poll() is None:
            if time.time() - start > timeout:
                proc.kill()
                sys.stderr.write("host-hygiene: ERROR git timed out\n")
                sys.exit(2)
            time.sleep(0.05)
    finally:
        if proc.poll() is None:
            proc.kill()
    err = proc.stderr.read().decode("utf-8", errors="replace")
    if proc.returncode not in (0, None):
        sys.stderr.write("host-hygiene: ERROR git failed: %s\n" % err.strip()[:300])
        sys.exit(2)


def mode_staged(root, scanner, report):
    run_git_diff(
        root,
        ["diff", "--cached", "--unified=0", "--no-color", "--no-ext-diff",
         "--diff-filter=ACMR"],
        scanner, report,
    )


def mode_diff(root, spec, scanner, report):
    run_git_diff(
        root,
        ["diff", "--unified=0", "--no-color", "--no-ext-diff", "--diff-filter=ACMR", spec],
        scanner, report,
    )


ZERO = "0" * 40


def mode_push(root, remote, scanner, report):
    n = 0
    for raw in sys.stdin:
        parts = raw.split()
        if len(parts) < 4:
            continue
        _lref, lsha, _rref, rsha = parts[:4]
        if lsha == ZERO:
            continue
        n += 1
        if rsha == ZERO:
            rng = [lsha, "--not", "--remotes=%s" % remote] if remote else [lsha, "--not", "--remotes"]
        else:
            rng = ["%s..%s" % (rsha, lsha)]
        run_git_diff(
            root,
            ["log", "-p", "--unified=0", "--no-color", "--no-ext-diff",
             "--format=commit:%h", "--no-merges", *rng],
            scanner, report,
        )
    return n


def mode_tree(root, scanner, report):
    r = git(root, "ls-files", "-z")
    for rel in r.stdout.decode("utf-8", errors="replace").split("\0"):
        if not rel or skip_path(rel):
            continue
        full = os.path.join(root, rel)
        try:
            if os.path.islink(full) or not os.path.isfile(full):
                continue
            if os.path.getsize(full) > MAX_FILE_BYTES:
                continue
            with open(full, "rb") as fh:
                data = fh.read()
        except OSError:
            continue
        if b"\0" in data[:8000]:
            continue
        pm = None
        for i, line in enumerate(data.decode("utf-8", errors="replace").splitlines(), 1):
            found, pm = scanner.scan_line(rel, i, line, pm)
            for rule, tok in found:
                report.add("%s:%d" % (rel, i), rule, tok)


def mode_history(root, scanner, report, timeout):
    first_seen = {}
    run_git_diff(
        root,
        ["log", "-p", "--unified=0", "--no-color", "--no-ext-diff",
         "--format=commit:%h", "--branches", "--remotes", "--tags"],
        scanner, report, first_seen, timeout,
    )
    # git log runs newest first, so the last write per key is the oldest commit
    for (rule, path, lineno, tok), commit in sorted(first_seen.items(), key=lambda kv: kv[0][1:3]):
        report.add("%s:%d" % (path, lineno), rule, tok, commit)


def main(argv=None):
    ap = argparse.ArgumentParser(description="Block private network details in public repos")
    g = ap.add_mutually_exclusive_group(required=True)
    g.add_argument("--staged", action="store_true", help="added lines of the index (pre-commit)")
    g.add_argument("--push", nargs="?", const="", metavar="REMOTE", help="pre-push: ref lines on stdin")
    g.add_argument("--diff", metavar="A..B", help="added lines between two revisions (CI)")
    g.add_argument("--tree", action="store_true", help="every tracked text file")
    g.add_argument("--history", action="store_true", help="every line ever added, all refs")
    ap.add_argument("-C", dest="start", default=".", help="repository path")
    ap.add_argument("--denylist-file", help="private denylist file (default %s)" % DEFAULT_DENYLIST)
    ap.add_argument("--require-denylist", action="store_true", help="fail if no private denylist")
    ap.add_argument("--reveal", action="store_true", help="show full matches (refused in CI)")
    ap.add_argument("--timeout", type=int, default=900, help="history git timeout in seconds")
    a = ap.parse_args(argv)

    if a.reveal and ci_env():
        sys.stderr.write("host-hygiene: ERROR --reveal is refused in CI (logs are public)\n")
        return 2
    root = repo_root(a.start)
    rx, _src = load_denylist(a.denylist_file, a.require_denylist)
    scanner = Scanner(rx, load_allowlist(root))
    report = Report(a.reveal)

    if a.staged:
        mode_staged(root, scanner, report)
    elif a.push is not None:
        mode_push(root, a.push, scanner, report)
    elif a.diff:
        mode_diff(root, a.diff, scanner, report)
    elif a.tree:
        mode_tree(root, scanner, report)
    else:
        mode_history(root, scanner, report, a.timeout)

    report.print(with_commit=a.history)
    if scanner.skipped_long:
        sys.stderr.write("host-hygiene: note %d very long line(s) skipped\n" % scanner.skipped_long)
    if report.total():
        sys.stderr.write(
            "host-hygiene: blocked. Remove the detail, or (documented fixtures only) add an inline "
            "marker with a reason: " + "host-" + "hygiene: allow <rule-id> -- <reason>\n"
        )
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
