#!/usr/bin/env bash
# Read-only. Proves the Hermes code the instances execute (the copy inside the P0b venv volume) is exactly
# upstream commit a6d60eda: every file git tracks at that commit must have the same blob hash in /venv/src, and
# no extra Python file may be present.
. "$(dirname "$0")/lib.sh"
[ "$(git -C "$SRC" rev-parse HEAD)" = "$HERMES_COMMIT" ] || die "$SRC is not at $HERMES_COMMIT"
[ -z "$(git -C "$SRC" status --porcelain)" ] || die "$SRC has local changes"
git -C "$SRC" ls-tree -r "$HERMES_COMMIT" | docker run --rm -i --network none --read-only \
  -v "$VENV_VOLUME":/venv:ro "$HERMES_IMAGE" python3 -I -c '
import hashlib, os, sys
root, bad, tracked = "/venv/src", [], set()
for line in sys.stdin:
    meta, path = line.rstrip("\n").split("\t", 1)
    mode, kind, sha = meta.split()
    if kind != "blob": continue
    tracked.add(path)
    full = os.path.join(root, path)
    try:
        data = os.readlink(full).encode() if mode == "120000" else open(full, "rb").read()
    except OSError:
        bad.append("missing " + path); continue
    def blob(b): return hashlib.sha1(b"blob %d\0" % len(b) + b).hexdigest()
    # git checks Windows scripts out with CRLF; those, and only those, may differ by line endings.
    windows = path.endswith((".ps1", ".cmd", ".bat"))
    if blob(data) != sha and not (windows and blob(data.replace(b"\r\n", b"\n")) == sha):
        bad.append("changed " + path)
for base, dirs, files in os.walk(root):
    dirs[:] = [d for d in dirs if d != "__pycache__" and not d.endswith(".egg-info")]
    for name in files:
        rel = os.path.relpath(os.path.join(base, name), root)
        if name.endswith(".py") and rel not in tracked:
            bad.append("extra " + rel)
print("tracked files checked: %d, problems: %d" % (len(tracked), len(bad)))
for b in bad[:20]: print("  " + b)
sys.exit(1 if bad else 0)'
