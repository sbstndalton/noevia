# shellcheck shell=bash
# deploy/release-kit/lib.sh: helpers shared by the release kit scripts (sourced, never run). See README.md.
# Every time a kit script prints or records is taken from the clock here (`date -u`), never written by hand (#2632).

kit_now() { date -u +%Y-%m-%dT%H:%M:%SZ; }
kit_stamp() { date -u +%Y%m%dT%H%M%SZ; }
kit_epoch() { date -u +%s; }
log() { echo "[$(date -u +%H:%M:%SZ)] $*"; }

# Every key a kit.conf may hold (one kit.conf serves every script of a release kit; README.md describes each).
KIT_CONF_KEYS="APPDATA COMPOSE_DIR PROJECT FLIPS_DIR GATE WEB EGRESS WEB_URL WEB_ANCHOR_KEY WEB_VERSION WEB_IMAGE RELEASE_ID RELEASE_VERSION ROLLBACK_VERSION ROLLBACK_IMAGE RELEASE_KEYS PREFLIGHT_FILES TARGET_TREE DIARY DIARY_VERSION DIARY_IMAGE DIARY_OLD_TAG DIARY_OLD_IMAGE DIARY_STATE DIARY_FLIPS_DIR BACKUP_ROOT DIARY_BACKUP_PREFIX DIARY_HEALTH_URL"
# kit_conf <file>: reads KEY=VALUE lines of a kit.conf (never sourced: no shell runs from it) into
# CONF_<KEY> variables. Blank lines and # comments are skipped; an unknown key, a repeated key or a value with a
# character outside [A-Za-z0-9_./:@+,-] is refused, so a path or id can never carry a command.
kit_conf() {
  local file=$1 line k v allowed=" $KIT_CONF_KEYS " seen=" "
  for k in $KIT_CONF_KEYS; do unset "CONF_$k"; done   # nothing from the caller's environment counts as configuration
  [ -f "$file" ] || { echo "kit_error=conf_missing:$file"; return 1; }
  while IFS= read -r line || [ -n "$line" ]; do
    case "$line" in '' | '#'*) continue ;; esac
    [[ "$line" =~ ^([A-Z][A-Z0-9_]*)=([A-Za-z0-9_./:@+,-]*)$ ]] || { echo "kit_error=conf_line_unreadable"; return 1; }
    k=${BASH_REMATCH[1]}; v=${BASH_REMATCH[2]}
    [[ "$allowed" == *" $k "* ]] || { echo "kit_error=conf_key_unknown:$k"; return 1; }
    [[ "$seen" != *" $k "* ]] || { echo "kit_error=conf_key_repeated:$k"; return 1; }
    seen="$seen$k "
    printf -v "CONF_$k" '%s' "$v"
  done <"$file"
  return 0
}

# kit_clock <forward|rollback>: no kit step inside the nightly backup window (04:00-04:30 America/New_York); forward
# steps also never 08:00-09:30Z (the host's maintenance window). Prints <prefix>_error=... and returns 1 inside one.
kit_clock() {
  local hm u
  hm=$(TZ=America/New_York date +%H%M)
  if ((10#$hm >= 400 && 10#$hm < 430)); then echo "${KIT_PREFIX:-kit}_error=window_new_york_$hm"; return 1; fi
  [ "$1" = rollback ] && return 0
  u=$(date -u +%H%M)
  if ((10#$u >= 800 && 10#$u < 930)); then echo "${KIT_PREFIX:-kit}_error=window_utc_$u"; return 1; fi
  return 0
}

# kit_running <name...>: how many shell processes run one of these kit scripts: the shell's script argument (its first
# argument that is not an option; never a `-c` command string) has one of these base names. An editor, a pager or a
# process whose command line merely mentions a name is not counted.
kit_running() {
  ps -eo args | awk -v names=" $* " '$1 ~ /(^|\/)(ba|da)?sh$/ {
    for (i = 2; i <= NF; i++) { if ($i == "-c") next; if ($i == "-o" || $i == "+o" || $i == "-O" || $i == "+O" || $i == "--rcfile" || $i == "--init-file") { i++; continue } if ($i !~ /^[-+]/) break }
    if (i > NF) next; b = $i; sub(/^.*\//, "", b); if (index(names, " " b " ")) n++
  } END { print n + 0 }'
}

# .env helpers. env_get <file> <key>: the value of the first KEY= line, or '-' when there is none.
env_get() { awk -v k="$2" 'index($0, k "=") == 1 { print substr($0, length(k) + 2); f = 1; exit } END { if (!f) print "-" }' "$1"; }
# env_put <file> <key> <value|-> : the file with KEY's line replaced (or appended, or removed for '-'), on stdout.
env_put() {
  if [ "$3" = - ]; then awk -v k="$2" 'index($0, k "=") != 1' "$1"
  elif [ "$(env_get "$1" "$2")" = - ]; then cat "$1"; printf '%s=%s\n' "$2" "$3"
  else awk -v k="$2" -v v="$3" 'index($0, k "=") == 1 { print k "=" v; next } { print }' "$1"; fi
}
# Rollback readers (#3213): a rollback must be able to remove a KEY line in ANY form the loader reads, never only a clean
# `KEY=value` at column 0. A KEY line is: optional indent, optional `export` and blanks, KEY, optional blanks, `=` (the same
# reading as kit_env_held). A comment (`# KEY=1`) is never one. env_get/env_put stay the strict forward-flip readers.
# env_key_count <file|-> <key>: how many KEY lines the file has, in any form.
env_key_count() { awk -v k="$2" '{ l = $0; sub(/^[ \t]+/, "", l); sub(/^export[ \t]+/, "", l); i = index(l, "="); if (i < 2) next
  x = substr(l, 1, i - 1); sub(/[ \t]+$/, "", x); if (x == k) n++ } END { print n + 0 }' "$1"; }
# env_drop <file> <key>: the file without any KEY line, on stdout (every other line byte for byte).
env_drop() { awk -v k="$2" '{ l = $0; sub(/^[ \t]+/, "", l); sub(/^export[ \t]+/, "", l); i = index(l, "="); if (i >= 2) {
  x = substr(l, 1, i - 1); sub(/[ \t]+$/, "", x); if (x == k) next } print }' "$1"; }
# env_roll_old <file> <key>: the value of the first KEY line, read as a rollback label: blanks, a CR and one pair of quotes taken
# off, an empty value as <empty>, a value of "-" as <dash>, anything outside printable ASCII as ?. Returns 1 (prints nothing)
# when the file has no KEY line.
env_roll_old() { awk -v k="$2" '{ l = $0; sub(/^[ \t]+/, "", l); sub(/^export[ \t]+/, "", l); i = index(l, "="); if (i < 2) next
  x = substr(l, 1, i - 1); sub(/[ \t]+$/, "", x); if (x != k) next
  v = substr(l, i + 1); sub(/\r$/, "", v); sub(/^[ \t]+/, "", v); sub(/[ \t]+$/, "", v); n = length(v); q = substr(v, 1, 1)
  if (n >= 2 && (q == "\"" || q == "\x27") && substr(v, n, 1) == q) v = substr(v, 2, n - 2)
  if (v == "") v = "<empty>"; else if (v == "-") v = "<dash>"
  gsub(/[^ -~]/, "?", v); print v; f = 1; exit } END { exit !f }' "$1"; }
# env_keys_differing <a> <b>: key names whose lines differ between two .env files (sorted, one per line; a line that is
# not KEY=... is reported as (non-key-line)). Never prints a value.
env_keys_differing() {
  diff <(LC_ALL=C sort "$1") <(LC_ALL=C sort "$2") | grep -E '^[<>]' \
    | sed -E 's/^[<>] ([A-Za-z_][A-Za-z0-9_]*)=.*/\1/; t; s/^[<>] .*/(non-key-line)/' | LC_ALL=C sort -u || true
}

# Held switches (#3200): keys that must not be set in the live .env until their flip is approved (held-switches.txt).
# kit_held_keys [file]: the key names of the table, one per line (default: held-switches.txt beside this file, or
# KIT_HELD_SWITCHES). Fails (returns 1) when the table is missing, empty, unreadable or lacks its final newline: a guard
# without its table must refuse, never pass.
kit_held_keys() {
  local f=${1:-${KIT_HELD_SWITCHES:-$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)/held-switches.txt}} k n=0
  [ -f "$f" ] && [ -r "$f" ] && [ -z "$(tail -c1 "$f")" ] || return 1
  while read -r k _ || [ -n "$k" ]; do
    case "$k" in '' | '#'*) continue ;; esac
    [[ "$k" =~ ^[A-Z][A-Z0-9_]*$ ]] || return 1
    echo "$k"; n=$((n + 1))
  done <"$f"
  [ "$n" -gt 0 ]
}
# kit_env_held <env-file> [table]: the held keys the .env carries, space separated, key names only (never a value).
# Carried = a `KEY=value` line (`export ` prefix, spaces around the key and quotes around the value allowed) whose value is
# not empty after the quotes and spaces are taken off. Prints nothing for a clean file. Returns 1 when the table or the
# file cannot be read.
kit_env_held() {
  local keys; [ -r "$1" ] && keys=$(kit_held_keys "${2:-}" | tr '\n' ' ') && [ -n "$keys" ] || return 1
  awk -v keys=" $keys" '{
    l = $0; sub(/^[ \t]+/, "", l); sub(/^export[ \t]+/, "", l); i = index(l, "="); if (i < 2) next
    k = substr(l, 1, i - 1); sub(/[ \t]+$/, "", k); if (index(keys, " " k " ") == 0) next
    v = substr(l, i + 1); gsub(/["\x27 \t\r]/, "", v)
    if (v != "" && !(k in seen)) { seen[k] = 1; printf "%s ", k }
  }' "$1"
}
# kit_is_held <key> [table]: 0 when the key is in the table (a table that cannot be read counts as held).
kit_is_held() { local keys; keys=$(kit_held_keys "${2:-}") || return 0; [[ $'\n'"$keys"$'\n' == *$'\n'"$1"$'\n'* ]]; }

# The dry-run gate (#2632): a DRY run records a digest of exactly what the real run would write; the real run needs that
# digest's first 12 characters in CONFIRM_DRY, from a DRY at least 60 and at most 3600 seconds old, over byte-identical
# inputs; a confirmation works once. So a dry run and the real run can never be chained in one command line: somebody
# has to read the dry run and come back. Only removals (rollbacks to absent) do without it. The ages are fixed (no
# environment override).
KIT_DRY_MIN_AGE=60; KIT_DRY_MAX_AGE=3600
kit_digest() { cat "$@" | sha256sum | cut -c1-64; }
kit_dry_record() {  # kit_dry_record <state dir> <scope> <digest>
  install -d -m 0700 "$1/dry"; printf '%s %s\n' "$(kit_epoch)" "$3" >"$1/dry/$2"
  echo "DRY recorded at $(kit_now): to run it for real, read the diff above, wait at least $KIT_DRY_MIN_AGE s, then run the same command again with CONFIRM_DRY=${3:0:12} in front (valid for $KIT_DRY_MAX_AGE s while nothing changes)"
}
kit_dry_check() {  # kit_dry_check <state dir> <scope> <digest>: returns 0 when a matching, aged DRY exists
  local f="$1/dry/$2" at dg age
  [ -n "${CONFIRM_DRY:-}" ] || { echo "${KIT_PREFIX:-kit}_error=dry_run_first (run with DRY=1, read it, then CONFIRM_DRY=<digest>)"; return 1; }
  [ -f "$f" ] || { echo "${KIT_PREFIX:-kit}_error=no_dry_run_recorded"; return 1; }
  read -r at dg <"$f"
  [ "$dg" = "$3" ] && [ "${CONFIRM_DRY}" = "${3:0:12}" ] || { echo "${KIT_PREFIX:-kit}_error=dry_run_digest_differs (the files changed since the DRY, or another command): run DRY=1 again"; return 1; }
  age=$(($(kit_epoch) - at))
  [ "$age" -ge "$KIT_DRY_MIN_AGE" ] || { echo "${KIT_PREFIX:-kit}_error=dry_run_too_recent_${age}s (read it first; at least $KIT_DRY_MIN_AGE s)"; return 1; }
  [ "$age" -le "$KIT_DRY_MAX_AGE" ] || { echo "${KIT_PREFIX:-kit}_error=dry_run_too_old_${age}s"; return 1; }
  rm -f "$f"; return 0
}

# Strict switch values (#3208): a web switch is 1 (or the value its row allows) or EMPTY/absent. Any other reading (0, true,
# on, " 1", "1" in quotes) is refused, never read as off: an operator who wrote it believes the switch is on.
# kit_env_bad_values <env-file> [web-switches.txt]: the web-switches.txt keys the .env gives a non-empty value that does not
# match the key's row pattern (a `0`, explicit off, is also accepted on a ^1$ row unless the key is held: held keys refuse any
# value; every line of the key counts, not only the first; `export ` prefix allowed), space separated,
# key names only, never a value. Returns 1 when the .env or the table cannot be read (callers refuse).
kit_env_bad_values() {
  local tbl=${2:-${KIT_WEB_SWITCHES:-$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)/web-switches.txt}} k re side _x v pat out=" " seen=" "
  local -A rows=()
  [ -r "$1" ] && [ -f "$tbl" ] && [ -r "$tbl" ] && [ -z "$(tail -c1 "$tbl")" ] || return 1
  while read -r k re side _x; do
    case "$k" in '' | '#'*) continue ;; esac
    [[ "$k" =~ ^[A-Z][A-Z0-9_]*$ && "$re" == ^*$ ]] || return 1
    rows[$k]=$re
  done <"$tbl"
  [ "${#rows[@]}" -gt 0 ] || return 1
  while IFS=$'\t' read -r k v; do
    pat=${rows[$k]-}; [ -n "$pat" ] || continue
    v=${v%$'\r'}
    [ -z "$v" ] || [[ "$v" =~ $pat ]] || { [ "$pat" = '^1$' ] && [ "$v" = 0 ] && ! kit_is_held "$k"; } || { [[ "$out" == *" $k "* ]] || out="$out$k "; }
  done < <(awk -v keys="${!rows[*]}" 'BEGIN { n = split(keys, a, " "); for (i = 1; i <= n; i++) want[a[i]] = 1 }
    { l = $0; sub(/^[ \t]+/, "", l); sub(/^export[ \t]+/, "", l); i = index(l, "="); if (i < 2) next
      k = substr(l, 1, i - 1); sub(/[ \t]+$/, "", k); if (k in want) printf "%s\t%s\n", k, substr(l, i + 1) }' "$1")
  out=${out# }; echo "${out% }"
}

# Switch dependencies (PB23): a dependent switch that is ON needs its required switch exactly 1 (both are read by Compose, the last
# assignment of a key wins). One row per pair: "<dependent> <required>"; add rows here, with a test in tests/test-web-kit.sh.
#   NOEVIA_RUST_CHAT_BRIDGES implies CHAT_SAVES, and its usage half (tool-used, usage) needs core's NOEVIA_RUST_USAGE_WRITES=1 beside it so
#   usage.json keeps one writer pairing (rs#723, chat_saves.rs): a front with BRIDGES=1 and USAGE_WRITES unset would split the usage records.
kit_switch_requires() { printf '%s\n' "NOEVIA_RUST_CHAT_BRIDGES NOEVIA_RUST_USAGE_WRITES"; }
# kit_env_last <env-file> <key>: the value of the key's last assignment (`export ` prefix, spaces and quotes allowed), empty when absent.
kit_env_last() {
  awk -v k="$2" '{ l = $0; sub(/^[ \t]+/, "", l); sub(/^export[ \t]+/, "", l); i = index(l, "="); if (i < 2) next
    n = substr(l, 1, i - 1); sub(/[ \t]+$/, "", n); if (n != k) next
    v = substr(l, i + 1); gsub(/["\x27 \t\r]/, "", v); last = v } END { print last }' "$1"
}
# kit_env_dep_gaps <env-file> [KEY NEW]: the dependencies the .env breaks, "<dependent>><required>" space separated, key names only, never a value.
# With KEY NEW the .env is read as if KEY were set to NEW ('-' = absent): the state a flip would leave. A dependent counts as ON for any value
# but empty and 0 (fail closed: the strict-value check refuses the typos); the required key must be exactly 1. Returns 1 when the .env cannot be read.
kit_env_dep_gaps() {
  local env=$1 vk=${2:-} vv=${3:-} d r dv rv out=""
  [ -r "$env" ] || return 1
  while read -r d r; do
    [ -n "$d" ] || continue
    if [ "$d" = "$vk" ]; then dv=$vv; [ "$dv" != - ] || dv=; else dv=$(kit_env_last "$env" "$d"); fi
    if [ "$r" = "$vk" ]; then rv=$vv; [ "$rv" != - ] || rv=; else rv=$(kit_env_last "$env" "$r"); fi
    case "$dv" in '' | 0) continue ;; esac
    [ "$rv" = 1 ] || out="$out$d>$r "
  done < <(kit_switch_requires)
  echo "${out% }"
}

# Compose override lines of one service's environment list (`      KEY: ${KEY:-}`).
ovr_line() { printf '      %s: ${%s:-}' "$1" "$1"; }
# ovr_block <file> <service>: the lines of that service's block (top-level service keys are indented two spaces).
ovr_block() { awk -v s="$2:" '/^  [A-Za-z0-9_-]+:/ { cur = $1 } cur == s' "$1"; }
# ovr_drop <file> <service> <key>: the file without KEY's switch line in that service's block, on stdout.
ovr_drop() { awk -v s="$2:" -v l="$(ovr_line "$3")" '/^  [A-Za-z0-9_-]+:/ { cur = $1 } !(cur == s && $0 == l)' "$1"; }

# The Diary switches: the four DIARY_RUST_* keys and the native leaf selectors (*_IMPL). diary-switch.sh accepts only
# these; rollback-diary.sh removes all of them when the image goes back (#2636).
diary_leaves() { echo DIARY_CORPUS_WRITE_IMPL DIARY_CORPUS_PARSE_IMPL DIARY_CORPUS_BACKEND_IMPL DIARY_SCORE_GAP_IMPL DIARY_TEMPORAL_FOCUS_IMPL DIARY_ENTITY_FOCUS_IMPL DIARY_INDEX_TRANSFORM_IMPL DIARY_STORAGE_BACKOFF_IMPL DIARY_BACKUP_IMPL DIARY_BACKUP_FORMAT_IMPL WORKSPACE_EXPORT_IMPL WORKSPACE_IMPORT_APPLY_IMPL WORKSPACE_RULES_IMPL WORKSPACE_RESTORE_VERIFY_IMPL; }
diary_switch_keys() { echo DIARY_MAIN DIARY_RUST_CONFIG DIARY_RUST_EMBEDDING DIARY_RUST_RECOVERY DIARY_RUST_EXCHANGE DIARY_RUST_ANSWER DIARY_RUST_INDEX DIARY_RUST_ROUTES DIARY_RUST_WRITES "$(diary_leaves)"; }

# diary_idle <container>: no write or exchange in the last 3 minutes besides the web's storage-backup posts, and between
# two of those posts (the web posts about every 2 minutes: the last one 10-80 s ago, or none in 150 s).
# Fails closed: a log that cannot be read is never idle.
diary_idle() { local w last age l3 l150
  l3=$(docker logs --since 3m "$1" 2>&1) && l150=$(docker logs --timestamps --since 150s "$1" 2>&1) || { echo "idle check: the Diary log could not be read"; return 1; }
  w=$(grep -E '"(POST|PUT|DELETE|PATCH) /' <<<"$l3" | grep -vc 'POST /api/storage-backup' || true)
  last=$(grep 'POST /api/storage-backup' <<<"$l150" | tail -1 | cut -d' ' -f1)
  age=999; [ -z "$last" ] || age=$(( $(kit_epoch) - $(date -u -d "$last" +%s) ))
  echo "idle check: diary_writes3m=$w last_backup_post_age=${age}s"; [ "$w" = 0 ] && [ "$age" -ge 10 ] && { [ "$age" -le 80 ] || [ "$age" = 999 ]; }; }
# diary_manifest <dir> <out-prefix>: names, types, modes, sizes and sha256 of a Diary data tree (never contents).
diary_manifest() {
  (cd "$1" && find . -printf '%y %m %s %P\n' | LC_ALL=C sort -k4 >"$2.ls" && find . -type f -print0 | LC_ALL=C sort -z | xargs -0r sha256sum >"$2.sha")
}

# Which side of a release reads a web switch (#2808, #2686): web-switches.txt's third column, front | core | both. It is
# checked against CODE lines only (kit_code_lines: no comment line or block, no trailing // comment, nothing from a Rust
# file's first top-level #[cfg(test)] mod on, as the assembler's code_body reads) and never a test file:
#   front  rs/bins/noevia-server/src and rs/crates/*/src, *.rs, without tests.rs files and tests/ directories, the key
#          as a string literal ("KEY"); other binaries (bins/web-supervisor, bins/noevia-diary, ...) do not count.
#   core   core/server, *.cjs *.js *.mjs, without *.test.* / *.spec.* files and test(s)/ directories, the key as a
#          string literal ('KEY', "KEY", `KEY`) or a property (env.KEY, process.env.KEY).
#   supervisor  noevia/build/web-supervisor.sh of the tree (#3201): the web container's own start script, which reads
#          NOEVIA_RUST_SUPERVISOR and NOEVIA_RUST_SUPERVISOR_ACK before the front or Core exist. The key must stand as a
#          whole word on a code line (kit_sh_code_lines: no comment line, no trailing # comment); NOEVIA_X_NODE or
#          NOEVIA_X_ACK never counts as NOEVIA_X. A tree without that file reads nothing.
# kit_code_lines <file> [js]: the code lines of a file (js: ' and ` quote strings too, for the trailing-comment cut).
# Callers read its whole output (grep >/dev/null, never grep -q): an early exit would fail the pipe under pipefail.
kit_code_lines() {
  [ -f "$1" ] || return 0
  awk -v js="${2:-0}" '
    function cut(l,   i, c, q, o) { q = ""; o = ""
      for (i = 1; i <= length(l); i++) { c = substr(l, i, 1)
        if (q != "") { o = o c; if (c == "\\") { i++; o = o substr(l, i, 1) } else if (c == q) q = ""; continue }
        if (c == "\"" || (js && (c == "\x27" || c == "`"))) { q = c; o = o c; continue }
        if (c == "/" && substr(l, i + 1, 1) == "/") break
        o = o c }
      return o }
    # a top-level test module ends the file; a declared one (`mod x;`, its own file) is only skipped (kit_rs_test_file)
    function testmod(l) { if (cut(l) ~ /;[ \t]*$/) return 1; exit }
    block { if (index($0, "*/")) block = 0; next }
    /^#\[cfg\(test\)\]/ { r = $0; sub(/^#\[cfg\(test\)\][ \t]*/, "", r)
      if (r ~ /^(pub(\([a-z]+\))? )?mod[ \t]/) { testmod(r); next } if (r == "") { pend = 1; next } }
    pend && /^[ \t]*#\[/ { next }
    pend { pend = 0; if ($0 ~ /^(pub(\([a-z]+\))? )?mod[ \t]/) { testmod($0); next } }
    { line = $0; sub(/^[ \t]+/, "", line) }
    line ~ /^\/\// { next }
    line ~ /^\/\*/ { if (!index(line, "*/")) block = 1; next }
    { print cut($0) }
  ' "$1"
}
# kit_sh_code_lines <file>: the code lines of a shell script: no comment line and no trailing ` #` comment outside quotes.
kit_sh_code_lines() {
  [ -f "$1" ] || return 0
  awk '
    function cut(l,   i, c, q, o) { q = ""; o = ""
      for (i = 1; i <= length(l); i++) { c = substr(l, i, 1)
        if (q != "") { o = o c; if (c == "\\" && q == "\"") { i++; o = o substr(l, i, 1) } else if (c == q) q = ""; continue }
        if (c == "\"" || c == "\x27") { q = c; o = o c; continue }
        if (c == "#" && (i == 1 || substr(l, i - 1, 1) ~ /[ \t;|&(]/)) break
        o = o c }
      return o }
    { line = $0; sub(/^[ \t]+/, "", line) }
    line ~ /^#/ { next }
    { print cut($0) }
  ' "$1"
}
# kit_rs_test_file <file>: 0 when the Rust file is a module its parent declares under #[cfg(test)] (`mod x;` in
# lib.rs/main.rs/mod.rs beside it, or in the <dir>.rs whose module directory holds it; attributes may come between).
kit_rs_test_file() { local f=$1 d n p
  case "$f" in */mod.rs) d=${f%/mod.rs}; n=${d##*/}; d=${d%/*} ;; *) d=${f%/*}; n=${f##*/}; n=${n%.rs} ;; esac
  [[ "$n" =~ ^[A-Za-z0-9_]+$ ]] || return 1
  for p in "$d/lib.rs" "$d/main.rs" "$d/mod.rs" "$d.rs"; do
    [ -f "$p" ] && [ "$p" != "$f" ] || continue
    awk -v n="$n" 'BEGIN { m = "^[ \t]*(pub(\\([a-z]+\\))? )?mod[ \t]+" n "[ \t]*;([ \t]*//.*)?$" }
      /^[ \t]*#\[cfg\(test\)\]/ { r = $0; sub(/^[ \t]*#\[cfg\(test\)\][ \t]*/, "", r); if (r ~ m) { f = 1; exit } if (r == "") pend = 1; next }
      pend && /^[ \t]*#\[/ { next }
      pend { pend = 0; if ($0 ~ m) { f = 1; exit } }
      END { exit !f }' "$p" && return 0
  done; return 1; }
# kit_side_reads <tree> <key> <front|core>: 0 when a code line of that side of the tree reads KEY (see above).
kit_side_reads() {
  local t=$1 k=$2 f
  [[ "$k" =~ ^[A-Z][A-Z0-9_]*$ ]] || return 1
  case "$3" in
    front) while IFS= read -r -d '' f; do ! kit_rs_test_file "$t/$f" || continue; kit_code_lines "$t/$f" 0 | grep -F -- "\"$k\"" >/dev/null && return 0
           done < <(cd "$t" 2>/dev/null && find rs/bins/noevia-server/src rs/crates/*/src -type f -name '*.rs' ! -name tests.rs ! -path '*/tests/*' -print0 2>/dev/null | xargs -0r grep -lZF -- "$k" 2>/dev/null) ;;
    supervisor) [[ "$k" =~ ^[A-Z][A-Z0-9_]*$ ]] && kit_sh_code_lines "$t/noevia/build/web-supervisor.sh" | grep -E -- "(^|[^A-Za-z0-9_])$k([^A-Za-z0-9_]|\$)" >/dev/null && return 0 ;;
    core)  while IFS= read -r -d '' f; do kit_code_lines "$t/$f" 1 | grep -E -- "[\"'\`]$k[\"'\`]|(^|[^A-Za-z0-9_\$])env\\??\\.$k([^A-Za-z0-9_\$]|\$)" >/dev/null && return 0
           done < <(cd "$t" 2>/dev/null && find core/server -type f \( -name '*.cjs' -o -name '*.js' -o -name '*.mjs' \) ! -name '*.test.*' ! -name '*.spec.*' ! -path '*/test/*' ! -path '*/tests/*' ! -path '*/__tests__/*' ! -path '*/node_modules/*' -print0 2>/dev/null | xargs -0r grep -lZF -- "$k" 2>/dev/null) ;;
  esac
  return 1
}
# kit_reads_sides <tree> <key>: which sides read KEY: front, core, both, supervisor or none; a supervisor key that the
# front or Core also read is named with both (supervisor+front, supervisor+core, supervisor+both), which no row declares.
kit_reads_sides() { local fr=0 co=0 su=0 r; kit_side_reads "$1" "$2" front && fr=1; kit_side_reads "$1" "$2" core && co=1; kit_side_reads "$1" "$2" supervisor && su=1
  case "$fr$co" in 11) r=both ;; 10) r=front ;; 01) r=core ;; *) r= ;; esac
  case "$su:$r" in 0:) echo none ;; 0:*) echo "$r" ;; 1:) echo supervisor ;; *) echo "supervisor+$r" ;; esac; }
# kit_reads <tree> <key> <front|core|both|supervisor>: 0 when every side named reads KEY (an unknown side never does).
kit_reads() { case "$3" in front | core | supervisor) kit_side_reads "$1" "$2" "$3" ;; both) kit_side_reads "$1" "$2" front && kit_side_reads "$1" "$2" core ;; *) return 1 ;; esac; }
# kit_row_holds <tree> <switch-code.txt> <key>: every switch-code.txt row of KEY holds in the tree: the file is there and,
# when the row names a string, one of its code lines carries it.
kit_row_holds() { local k p s js
  while read -r k p s || [ -n "$k" ]; do
    case "$k" in '' | '#'*) continue ;; esac; [ "$k" = "$3" ] || continue
    [ -f "$1/$p" ] || return 1; [ -n "$s" ] || continue
    js=0; case "$p" in *.cjs | *.js | *.mjs) js=1 ;; esac
    kit_code_lines "$1/$p" "$js" | grep -F -- "$s" >/dev/null || return 1
  done <"$2"; return 0; }
