#!/usr/bin/env bash
# wire-host-kit-swk.sh <kit-dir> : wire lib.sh kit_switch_swk / kit_switch_swk_port into rendered host-kit
# scripts (qual.sh, diag-full.sh, port4.sh) so none carries a static SWK list or duplicated inline SWK code.
# Handles both legacy static SWK='...' lines (with optional trailing '; swr()...') and PB24 inline SWK=$(...) blocks;
# idempotent on already-wired files. Fails closed (exit 1) if any script lacks a recognised SWK anchor or fails bash -n.
set -euo pipefail
K=${1:?kit directory}
[ -d "$K" ] && [ -r "$K/lib.sh" ] && [ -r "$K/web-switches.txt" ] || { echo "wire_swk_error=kit_unreadable:$K" >&2; exit 64; }

# The wired scripts call these at run time: the kit's own lib.sh must define them (with --with-legacy support).
grep -Eq '^kit_switch_swk_port[[:space:]]*\(\)' "$K/lib.sh" && grep -Eq '^kit_switch_swk[[:space:]]*\(\)' "$K/lib.sh" \
  && grep -q -- '--with-legacy' "$K/lib.sh" || { echo "wire_swk_error=lib_missing_kit_switch_swk:$K/lib.sh" >&2; exit 64; }

python3 - "$K" <<'PY'
import pathlib, re, sys

kdir = pathlib.Path(sys.argv[1])

QUAL_NEW = """# shellcheck source=lib.sh
. "$K/lib.sh"
SWK_PORT=$(kit_switch_swk_port "$K/web-switches.txt") || { echo "QUAL_FAIL empty SWK"; exit 1; }
SWK=$(kit_switch_swk --with-legacy "$K/web-switches.txt" "$A/config/.env" "$P/switches.txt") || { echo "QUAL_FAIL empty SWK"; exit 1; }"""

PORT4_NEW = """# shellcheck source=lib.sh
. "$K/lib.sh"
SWK=$(kit_switch_swk "$K/web-switches.txt" "${PORT4_ENV:-/mnt/docker/appdata/cowork/config/.env}") || fail "empty_SWK\""""

RE_QUAL_PB24 = re.compile(
    r'SWK_PORT=\$\(\n.*?\n\)\nSWK=\$\(\n.*?\n\)\n\[ -n "\$SWK" \] && \[ -n "\$SWK_PORT" \] \|\| \{ echo "QUAL_FAIL empty SWK"; exit 1; \}',
    re.S,
)
RE_QUAL_STATIC = re.compile(r"^SWK='[^'\n]+'(?:;[ \t]*)?", re.M)
RE_PORT4_PB24 = re.compile(
    r'KDIR=\$\(cd "\$\(dirname "\$0"\)" && pwd\)\nSWK=\$\(\n.*?\n\)',
    re.S,
)
RE_PORT4_STATIC = re.compile(r"^SWK='[^'\n]+'$", re.M)

for name in ("qual.sh", "diag-full.sh"):
    p = kdir / name
    if not p.is_file():
        sys.exit(f"wire_swk_error=missing_file:{name}")
    txt = p.read_text(encoding="utf-8")
    if "kit_switch_swk_port" in txt and "kit_switch_swk --with-legacy" in txt:
        pass
    elif RE_QUAL_PB24.search(txt):
        txt, n = RE_QUAL_PB24.subn(lambda _m: QUAL_NEW, txt, count=1)
        assert n == 1
    elif RE_QUAL_STATIC.search(txt):
        def _repl(m):
            return QUAL_NEW + ("\n" if m.group(0).rstrip().endswith(";") else "")
        txt, n = RE_QUAL_STATIC.subn(_repl, txt, count=1)
        assert n == 1
    else:
        sys.exit(f"wire_swk_error=anchor_not_found:{name}")
    if re.search(r"^SWK='", txt, re.M):
        sys.exit(f"wire_swk_error=static_swk_remains:{name}")
    p.write_text(txt, encoding="utf-8")

p4 = kdir / "port4.sh"
if not p4.is_file():
    sys.exit("wire_swk_error=missing_file:port4.sh")
txt = p4.read_text(encoding="utf-8")
if "SWK=$(kit_switch_swk" in txt:
    pass
elif RE_PORT4_PB24.search(txt):
    txt, n = RE_PORT4_PB24.subn(lambda _m: PORT4_NEW, txt, count=1)
    assert n == 1
elif RE_PORT4_STATIC.search(txt):
    txt, n = RE_PORT4_STATIC.subn(lambda _m: PORT4_NEW, txt, count=1)
    assert n == 1
else:
    sys.exit("wire_swk_error=anchor_not_found:port4.sh")
if re.search(r"^SWK='", txt, re.M):
    sys.exit("wire_swk_error=static_swk_remains:port4.sh")
p4.write_text(txt, encoding="utf-8")
PY

for f in qual.sh diag-full.sh port4.sh; do
  bash -n "$K/$f" || { echo "wire_swk_error=syntax_failed:$f" >&2; exit 1; }
  grep -qF "kit_switch_swk" "$K/$f" || { echo "wire_swk_error=missing_call:$f" >&2; exit 1; }
done
echo "wire_host_kit_swk=ok kit=$K"
