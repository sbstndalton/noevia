#!/usr/bin/env bash
# check-switches-post.sh <switches.post.txt> [held-switches.txt] [switches.txt] [batch-switches.env]
# Validates prop/switches.post.txt (PB24 delta6 residual) so an empty, truncated, corrupted, or held-key
# file can never compare equal to an empty/failed switchset.sh result in hostcheck.sh or post.sh:
#   1. File exists, is readable, and is NON-EMPTY (-s).
#   2. Every line matches one of the 4 canonical switchset.sh forms (KEY=V, env:KEY=V, override:KEY, web:KEY=V),
#      no blank lines, no RENDER_FAILED, canonically sorted (LC_ALL=C sort -u; no duplicates).
#   3. No held key from held-switches.txt appears under any prefix (fail-closed if held-switches.txt unreadable).
#   4. When pre-cutover switches.txt and batch-switches.env are passed:
#      - switches.txt must be readable and non-empty; batch-switches.env must have >=1 valid non-held KEY=VALUE.
#      - Line count must equal exact formula: N_pre - N_leftover_web - N_leftover_ovr + 4 * N_batch.
#      - Content must match the freshly re-derived post-batch switch set byte-for-byte.
# Prints only counts/key-names (never values or secrets). Exit 0 on ok, 1 on refusal, 64 on usage error.
set -euo pipefail
HERE=$(cd -- "$(dirname -- "$0")" && pwd)
# shellcheck source=lib.sh
. "$HERE/lib.sh"

POST=${1:-}
HELD=${2:-$HERE/held-switches.txt}
PRE=${3:-}
BATCH=${4:-}

[ -n "$POST" ] || { echo "switches_post_error=usage_missing_post_file"; exit 64; }
if [ ! -f "$POST" ] || [ ! -r "$POST" ] || [ ! -s "$POST" ]; then
  echo "switches_post_error=empty_or_missing:$POST"
  exit 1
fi
if [ -n "$(tail -c1 "$POST")" ]; then
  echo "switches_post_error=missing_final_newline"
  exit 1
fi

held_raw=$(kit_held_keys "$HELD") || { echo "switches_post_error=held_table_unreadable:$HELD"; exit 1; }
held_list=$(printf "%s\n" "$held_raw" | tr "\n" " ")

W=$(mktemp -d)
trap 'rm -rf "$W"' EXIT

# Validate line syntax, absence of RENDER_FAILED, and canonical sorted uniqueness
if grep -qxF "RENDER_FAILED" "$POST"; then
  echo "switches_post_error=contains_render_failed"
  exit 1
fi
bad_line=$(awk '
  /^[A-Z][A-Z0-9_]*=/ { next }
  /^env:[A-Z][A-Z0-9_]*=/ { next }
  /^override:[A-Z][A-Z0-9_]*$/ { next }
  /^web:[A-Z][A-Z0-9_]*=/ { next }
  { print NR; exit }
' "$POST")
if [ -n "$bad_line" ]; then
  echo "switches_post_error=malformed_line:$bad_line"
  exit 1
fi
LC_ALL=C sort -u "$POST" > "$W/sorted"
if ! cmp -s "$POST" "$W/sorted"; then
  echo "switches_post_error=not_canonically_sorted_or_duplicate"
  exit 1
fi

# Extract all key names across all 4 prefixes and verify no held key is present
awk '
  {
    l = $0
    sub(/^(env|override|web):/, "", l)
    sub(/=.*/, "", l)
    print l
  }
' "$POST" | LC_ALL=C sort -u > "$W/keys"
[ -s "$W/keys" ] || { echo "switches_post_error=no_keys"; exit 1; }

held_found=""
while IFS= read -r k; do
  [ -n "$k" ] || continue
  case " $held_list " in
    *" $k "*) held_found="$held_found$k " ;;
  esac
done < "$W/keys"
if [ -n "$held_found" ]; then
  echo "switches_post_error=held_keys_present:[${held_found% }]"
  exit 1
fi

n_post=$(wc -l < "$POST" | tr -d " ")
n_keys=$(wc -l < "$W/keys" | tr -d " ")

# Formula + exact re-derivation check when pre-cutover switches.txt and batch-switches.env are given
if [ -n "$PRE" ] || [ -n "$BATCH" ]; then
  [ -n "$PRE" ] && [ -n "$BATCH" ] || { echo "switches_post_error=need_both_pre_and_batch"; exit 64; }
  if [ ! -f "$PRE" ] || [ ! -r "$PRE" ] || [ ! -s "$PRE" ]; then
    echo "switches_post_error=pre_empty_or_missing:$PRE"
    exit 1
  fi
  if [ ! -f "$BATCH" ] || [ ! -r "$BATCH" ] || [ ! -s "$BATCH" ]; then
    echo "switches_post_error=batch_empty_or_missing:$BATCH"
    exit 1
  fi
  grep -vE '^[[:space:]]*(#|$)' "$BATCH" > "$W/batch" || true
  if [ ! -s "$W/batch" ]; then
    echo "switches_post_error=batch_has_no_entries"
    exit 1
  fi
  bad_b=$(awk '!/^[A-Z][A-Z0-9_]*=[^[:space:]]+$/ { print NR; exit }' "$W/batch")
  if [ -n "$bad_b" ]; then
    echo "switches_post_error=batch_malformed_line:$bad_b"
    exit 1
  fi
  n_batch=$(wc -l < "$W/batch" | tr -d " ")
  n_buniq=$(cut -d= -f1 "$W/batch" | LC_ALL=C sort -u | wc -l | tr -d " ")
  if [ "$n_batch" != "$n_buniq" ]; then
    echo "switches_post_error=batch_duplicate_keys"
    exit 1
  fi
  # Check batch keys against held-switches.txt too
  while IFS= read -r bl; do
    bk=${bl%%=*}
    case " $held_list " in
      *" $bk "*) echo "switches_post_error=batch_held_key:$bk"; exit 1 ;;
    esac
  done < "$W/batch"

  batch_re=$(cut -d= -f1 "$W/batch" | paste -sd'|' -)
  n_pre=$(wc -l < "$PRE" | tr -d " ")
  # Reject if pre already had an active (non-empty) line for any batch key
  if grep -qE "^(($batch_re)=|env:($batch_re)=|web:($batch_re)=.+)" "$PRE"; then
    echo "switches_post_error=batch_key_already_active_in_pre"
    exit 1
  fi
  n_left_web=$(grep -cxE "web:($batch_re)=" "$PRE" || true)
  n_left_ovr=$(grep -cxE "override:($batch_re)" "$PRE" || true)
  want_lines=$((n_pre - n_left_web - n_left_ovr + 4 * n_batch))
  if [ "$n_post" != "$want_lines" ]; then
    echo "switches_post_error=line_count_mismatch got=$n_post want=$want_lines pre=$n_pre leftover_web=$n_left_web leftover_ovr=$n_left_ovr batch=$n_batch"
    exit 1
  fi
  # Re-derive exact post-batch switch set and compare byte-for-byte
  {
    grep -vxE "web:($batch_re)=" "$PRE" || true
    while IFS= read -r bl; do
      bk=${bl%%=*}
      printf '%s\n' "$bl" "env:$bl" "override:$bk" "web:$bl"
    done < "$W/batch"
  } | LC_ALL=C sort -u > "$W/rederived"
  if ! cmp -s "$POST" "$W/rederived"; then
    echo "switches_post_error=content_differs_from_rederived"
    exit 1
  fi
  echo "switches_post=ok lines=$n_post expected=$want_lines pre=$n_pre batch=$n_batch keys=$n_keys held=0"
  exit 0
fi

echo "switches_post=ok lines=$n_post keys=$n_keys held=0"
