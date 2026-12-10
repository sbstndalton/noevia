#!/usr/bin/env python3
"""proc-watchdog: SIGKILL a single runaway TEST process on the build host (run from cron every 2 minutes).

A process is a candidate only if it looks like a test process (node, cargo-nextest / nextest, cargo, a cargo test
binary under target/*/deps/, playwright/vitest/jest workers) AND is not on the never-kill list (llama / inference
servers, the GitHub runner agent itself, pcrun's own wrappers, cron, ssh, shells, systemd, this script and its
ancestors). A candidate whose RSS stays above THRESH_MB for WINDOW_S seconds is killed with SIGKILL, logged, and one
line is queued for the Overseer inbox.

Usage: proc-watchdog.py [--dry] [--once]
  --dry   report what would be killed (log + stdout), kill nothing, queue nothing
  --once  do not wait out the WINDOW_S confirmation (used by tests together with WINDOW_S=0)
Environment (defaults in brackets):
  THRESH_MB [16384]   RSS limit in MiB            WINDOW_S [60]   seconds the process must stay over the limit
  WATCHDOG_LOGDIR [$HOME/buildhost-logs]          watchdog.log, state, outbox live here
  WATCHDOG_LABEL ["Buildhost watchdog"]           text in the inbox line before "-> Overseer"
  WATCHDOG_MATCH_EXTRA []   extra regex (against comm + cmdline) that also marks a candidate (tests use it)
  WATCHDOG_INBOX_CMD []     command that receives the inbox line on stdin (default: queue in the outbox file only)
Inbox: the build host cannot open connections to the agent host (egress filter), so the line is appended to
  $WATCHDOG_LOGDIR/inbox-outbox.txt and the agent host pulls it (tools/buildhost/pull-outbox.sh) into its inbox.md.
"""
import os, re, signal, subprocess, sys, time

THRESH_MB = int(os.environ.get("THRESH_MB", "16384"))
WINDOW_S = int(os.environ.get("WINDOW_S", "60"))
LOGDIR = os.environ.get("WATCHDOG_LOGDIR", os.path.expanduser("~/buildhost-logs"))
LABEL = os.environ.get("WATCHDOG_LABEL", "Buildhost watchdog")
EXTRA = os.environ.get("WATCHDOG_MATCH_EXTRA", "")
INBOX_CMD = os.environ.get("WATCHDOG_INBOX_CMD", "")
DRY = "--dry" in sys.argv

# what counts as a test process: executable base name, or exe path of a cargo test binary
COMM_OK = re.compile(r"^(node|nodejs|cargo-nextest|nextest|cargo|npm|npx|vitest|jest|playwright|chrome-headless-shell|chrome|chromium)$")
EXE_OK = re.compile(r"/target/[^/]+(/[^/]+)?/deps/[^/]+$")
# never killed, whatever they look like: matched against comm, the exe base name and argv[0] (NOT the whole command
# line, so a test under a path that happens to contain one of these words is still covered)
NEVER = re.compile(r"llama|ollama|vllm|lemonade|whisper|Runner\.|runsvc|dotnet|pcrun|^cron|^crond|^sshd?$|"
                   r"^systemd|dockerd|containerd|vmmem|^init$|explorer|Xorg|Xwayland|gnome|plasma|"
                   r"proc-watchdog|autoprune|^flock$|^timeout$|^memcap", re.I)
SHELLS = {"bash", "sh", "dash", "zsh"}


def read(path):
    try:
        with open(path, "rb") as f:
            return f.read()
    except OSError:
        return b""


def proc_info(pid):
    st = read(f"/proc/{pid}/stat").decode("utf-8", "replace")
    if not st:
        return None
    rp = st.rfind(")")
    comm = st[st.find("(") + 1:rp]
    fields = st[rp + 2:].split()
    try:
        ppid = int(fields[1]); start = int(fields[19])
    except (IndexError, ValueError):
        return None
    rss_kb = 0
    for line in read(f"/proc/{pid}/status").decode("utf-8", "replace").splitlines():
        if line.startswith("VmRSS:"):
            rss_kb = int(line.split()[1]); break
    cmd = read(f"/proc/{pid}/cmdline").replace(b"\0", b" ").decode("utf-8", "replace").strip()
    try:
        exe = os.readlink(f"/proc/{pid}/exe")
    except OSError:
        exe = ""
    try:
        cwd = os.readlink(f"/proc/{pid}/cwd")
    except OSError:
        cwd = "?"
    return dict(pid=pid, comm=comm, ppid=ppid, start=start, rss_mb=rss_kb // 1024, cmd=cmd, exe=exe, cwd=cwd)


def ancestors(pid):
    out = set()
    while pid > 1:
        out.add(pid)
        info = proc_info(pid)
        if not info:
            break
        pid = info["ppid"]
    return out


def is_candidate(p):
    hay = p["comm"] + " " + p["cmd"][:300] + " " + p["exe"]
    argv0 = os.path.basename(p["cmd"].split(" ", 1)[0]) if p["cmd"] else ""
    if any(NEVER.search(x) for x in (p["comm"], os.path.basename(p["exe"]), argv0)):
        return False
    if p["comm"] in SHELLS:
        return False
    if COMM_OK.match(p["comm"]) or EXE_OK.search(p["exe"]):
        return True
    return bool(EXTRA and re.search(EXTRA, hay))


def scan(skip):
    found = {}
    for name in os.listdir("/proc"):
        if not name.isdigit():
            continue
        pid = int(name)
        if pid in skip:
            continue
        p = proc_info(pid)
        if p and p["rss_mb"] > THRESH_MB and is_candidate(p):
            found[(pid, p["start"])] = p
    return found


def log(line):
    os.makedirs(LOGDIR, exist_ok=True)
    with open(os.path.join(LOGDIR, "watchdog.log"), "a") as f:
        f.write(line + "\n")
    if DRY:
        print(line)


def utc():
    return time.strftime("%Y-%m-%dT%H:%MZ", time.gmtime())


def main():
    os.makedirs(LOGDIR, exist_ok=True)
    import fcntl
    lock = open(os.path.join(LOGDIR, ".watchdog.lock"), "w")
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        return 0  # a previous run is still confirming a candidate
    skip = ancestors(os.getpid())
    skip.add(os.getpid())
    first = scan(skip)
    if not first:
        return 0
    if WINDOW_S > 0 and "--once" not in sys.argv:
        time.sleep(WINDOW_S)
    second = scan(skip)
    for key, p in second.items():
        if key not in first:
            continue  # was not over the limit at the first look: not sustained
        rss_gb = p["rss_mb"] / 1024
        desc = f"pid={p['pid']} rss={rss_gb:.1f}GB cwd={p['cwd']} cmd={p['cmd'][:200]!r}"
        if DRY:
            log(f"{utc()} DRY would kill {desc}")
            continue
        try:
            os.kill(p["pid"], signal.SIGKILL)
        except OSError as e:
            log(f"{utc()} FAILED to kill {desc}: {e}")
            continue
        log(f"{utc()} KILLED {desc} (over {THRESH_MB} MiB for >= {WINDOW_S}s)")
        short = (p["comm"] if p["comm"] else "proc")
        line = f"{utc()} {LABEL} -> Overseer: killed {short} {rss_gb:.0f} GB cwd {p['cwd']}"
        with open(os.path.join(LOGDIR, "inbox-outbox.txt"), "a") as f:
            f.write(line + "\n")
        if INBOX_CMD:
            subprocess.run(INBOX_CMD, shell=True, input=line + "\n", text=True, timeout=30, check=False)
    return 0


if __name__ == "__main__":
    sys.exit(main())
