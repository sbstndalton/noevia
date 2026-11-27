#!/usr/bin/env bash
# fix-host-kit-sigpipe.sh <kit-dir> : replace `docker logs $W 2>&1 | grep -qF "$p"` in rendered host-kit
# qual.sh and diag-full.sh waitlog() with count-form `grep -cF` so large container logs never trigger
# SIGPIPE/EPIPE false timeouts under pipefail. Idempotent; fails closed on missing anchors or syntax errors.
set -euo pipefail
K=${1:?kit directory}
[ -d "$K" ] || { echo "fix_sigpipe_error=kit_unreadable:$K" >&2; exit 64; }

python3 - "$K" <<'PY'
import pathlib, re, sys

kdir = pathlib.Path(sys.argv[1])
OLD = 'docker logs $W 2>&1 | grep -qF "$p"'
NEW = '[ "$(docker logs $W 2>&1 | grep -cF -- "$p" || true)" != 0 ]'

for name in ("qual.sh", "diag-full.sh"):
    p = kdir / name
    if not p.is_file():
        sys.exit(f"fix_sigpipe_error=missing_file:{name}")
    txt = p.read_text(encoding="utf-8")
    if NEW in txt and OLD not in txt:
        pass
    elif txt.count(OLD) == 1:
        txt = txt.replace(OLD, NEW, 1)
    else:
        sys.exit(f"fix_sigpipe_error=anchor_count_{txt.count(OLD)}:{name}")
    if re.search(r"docker logs[^;\n]*\|(?!\|)[^;\n]*grep\s+-[a-zA-Z]*q", txt):
        sys.exit(f"fix_sigpipe_error=remaining_docker_logs_grep_q:{name}")
    p.write_text(txt, encoding="utf-8")
PY

for f in qual.sh diag-full.sh; do
  bash -n "$K/$f" || { echo "fix_sigpipe_error=syntax_failed:$f" >&2; exit 1; }
done
echo "fix_host_kit_sigpipe=ok kit=$K"
