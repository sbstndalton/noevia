#!/usr/bin/env bash
# wire-host-kit-switches-post.sh <kit-dir> : wire check-switches-post.sh validation into rendered host-kit
# hostcheck.sh and post.sh so an empty or corrupted prop/switches.post.txt can never compare equal to an
# empty switchset.sh result (PB24 delta6 residual). Idempotent; fails closed on missing anchors or syntax error.
set -euo pipefail
K=${1:?kit directory}
[ -d "$K" ] && [ -x "$K/check-switches-post.sh" ] || { echo "wire_sp_error=kit_or_validator_missing:$K" >&2; exit 64; }

python3 - "$K" <<'PY'
import pathlib, sys

kdir = pathlib.Path(sys.argv[1])

# ---- hostcheck.sh ----
hc = kdir / "hostcheck.sh"
if not hc.is_file():
    sys.exit("wire_sp_error=missing_file:hostcheck.sh")
hct = hc.read_text(encoding="utf-8")

HC_OLD = r'''SS=$(timeout 60 bash "$K/switchset.sh" 2>/dev/null); chk switch_table_sha "$(sha256sum < "$P/switches.txt" 2>/dev/null | cut -c1-12)" "$(printf '%s\n' "$SS" | sha256sum | cut -c1-12)" "prop/switches.txt vs switchset.sh (keys: $(grep -E '^[A-Z_]+=' <<<"$SS" | cut -d= -f1 | tr '\n' ,))"'''
HC_NEW = r'''SS=$(timeout 60 bash "$K/switchset.sh" 2>/dev/null) || SS=""
if [ -s "$P/switches.txt" ] && [ -n "$SS" ] && ! grep -qxF RENDER_FAILED <<<"$SS"; then
  chk switch_table_sha "$(sha256sum < "$P/switches.txt" 2>/dev/null | cut -c1-12)" "$(printf '%s\n' "$SS" | sha256sum | cut -c1-12)" "prop/switches.txt vs switchset.sh (keys: $(grep -E '^[A-Z0-9_]+=' <<<"$SS" | cut -d= -f1 | tr '\n' ,))"
else
  chk switch_table_sha "non_empty_valid" "empty_or_render_failed" "prop/switches.txt and switchset.sh must both be non-empty"
fi
if [ -f "$K/batch-switches.env" ]; then
  _sp_rc=0; _sp_out=$(bash "$K/check-switches-post.sh" "$P/switches.post.txt" "$K/held-switches.txt" "$P/switches.txt" "$K/batch-switches.env" 2>&1) || _sp_rc=$?
  chk prop_switches_post "rc=0 switches_post=ok" "rc=$_sp_rc ${_sp_out%% *}" "prop/switches.post.txt non-empty, line-count formula, no held keys ($_sp_out)"
fi'''

if "check-switches-post.sh" in hct:
    pass
elif hct.count(HC_OLD) == 1:
    hct = hct.replace(HC_OLD, HC_NEW, 1)
    hc.write_text(hct, encoding="utf-8")
else:
    sys.exit(f"wire_sp_error=hostcheck_anchor_count_{hct.count(HC_OLD)}")

# ---- post.sh ----
ps = kdir / "post.sh"
if not ps.is_file():
    sys.exit("wire_sp_error=missing_file:post.sh")
pst = ps.read_text(encoding="utf-8")

PS_OLD = r'''[ "$(timeout 60 bash $K/switchset.sh)" = "$(cat $K/prop/switches.post.txt)" ] && ok "switch_set_expected_after_batch keys=$(grep -E '^[A-Z_]+=' $K/prop/switches.post.txt | cut -d= -f1 | tr '\n' ,)" || fail switch_set_changed'''
PS_NEW = r'''_sp_args=("$K/prop/switches.post.txt" "$K/held-switches.txt"); [ -f "$K/batch-switches.env" ] && _sp_args+=("$K/prop/switches.txt" "$K/batch-switches.env")
_sp_out=$(bash "$K/check-switches-post.sh" "${_sp_args[@]}" 2>&1) && _ss_live=$(timeout 60 bash "$K/switchset.sh") && [ -n "$_ss_live" ] && ! grep -qxF RENDER_FAILED <<<"$_ss_live" && [ "$_ss_live" = "$(cat "$K/prop/switches.post.txt")" ] && ok "switch_set_expected_after_batch $_sp_out keys=$(grep -E '^[A-Z0-9_]+=' "$K/prop/switches.post.txt" | cut -d= -f1 | tr '\n' ,)" || fail "switch_set_changed (${_sp_out:-empty_or_mismatch})"'''

if "check-switches-post.sh" in pst:
    pass
elif pst.count(PS_OLD) == 1:
    pst = pst.replace(PS_OLD, PS_NEW, 1)
    ps.write_text(pst, encoding="utf-8")
else:
    sys.exit(f"wire_sp_error=post_anchor_count_{pst.count(PS_OLD)}")
PY

for f in hostcheck.sh post.sh; do
  bash -n "$K/$f" || { echo "wire_sp_error=syntax_failed:$f" >&2; exit 1; }
  grep -qF "check-switches-post.sh" "$K/$f" || { echo "wire_sp_error=missing_call:$f" >&2; exit 1; }
done
echo "wire_host_kit_switches_post=ok kit=$K"
