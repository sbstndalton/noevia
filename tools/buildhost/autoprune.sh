#!/usr/bin/env bash
# autoprune.sh: keep the build host's build disks from filling during heavy Rust builds. User-space, run from cron.
#
# What it does: for each disk that holds Rust build caches (/cache = the cache disk, /srv/noevia-ssd = the SSD, which
# /cache/target points to), when it is more than HIGH% used it deletes whole cargo target directories, oldest first,
# until the disk is below LOW% used. A directory counts as a cargo target dir only if it is a direct child of one of
# the roots below and holds `.rustc_info.json` or `CACHEDIR.TAG`. Nothing else is ever touched (no sccache, no
# CARGO_HOME, no worktrees, no node caches).
#
# Safety (a directory is SKIPPED, never deleted, when any of these hold; the skip reason is logged):
#   1. a lock named after it is held (flock) in /cache/locks or /srv/noevia-build/locks (`<name>.lock`, which is how
#      pcrun names a worktree's sync lock), or the directory is the target of a held lock-holder's process tree;
#   2. any running process mentions its path in cmdline, environment (CARGO_TARGET_DIR, TMPDIR), cwd or exe, holds
#      an open file under it, or has a mapping from it (cargo, rustc, rustdoc, nextest, test binaries, anything);
#   3. anything under it (depth <= 3: debug/deps, .fingerprint, ...) changed within the last GUARD_MIN minutes.
# Deleting is two-phase: the directory is first renamed into `<root>/.prune-trash/` (same filesystem, atomic), the
# in-use check is repeated on the renamed path, and only then is it removed. If a job grabbed it in between, it is
# renamed back and left alone.
#
# Top-level /cache/tgt-* directories (2026-12-10): also candidates, whole, when the disk is above its threshold, because
# they are cargo target dirs that sit directly under /cache, not inside a root above. Extra rules for them: not a symlink,
# real path directly under /cache, name not hidden, not in PROTECT (/cache/tgt-ngs-bench is protected while a nextest run is
# active), no process uses it (same scan as above) and nothing in it changed within TGT_GUARD_MIN (60) minutes. Every
# deletion is logged with its size. Nothing else under /cache is ever touched (tmp, sccache, cargo, tools, ms-playwright,
# npm, pip, oracles...). --tgt-glob PATTERN replaces /cache/tgt-* (self-test), --protect PATH adds to PROTECT.
#
# Usage: autoprune.sh [--high N] [--low N] [--mount-limit MOUNT=HIGH:LOW]... [--no-mount-limits] [--guard-min N] [--dry-run] [--root DIR]... [--heartbeat-min N]
#   --root replaces the default roots (used by the self-test). Exit 0 always unless misused.
set -uo pipefail
export LC_ALL=C

HIGH=80
LOW=65
GUARD_MIN=30
DRY=0
HEARTBEAT_MIN=55
LOGDIR=${DAPC_PRUNE_LOGDIR:-$HOME/autoprune}
LOCKDIRS=(/cache/locks /srv/noevia-build/locks)
ROOTS=()
# Per-disk limits "MOUNT=HIGH:LOW" (percent used). The SSD is kept about half full on purpose (owner, 2026-12-07: SSD wear),
# so it is pruned from above 50% down to below 45%; every other disk uses --high/--low.
declare -A LIMIT_HIGH=() LIMIT_LOW=()
LIMIT_HIGH[/srv/noevia-ssd]=50; LIMIT_LOW[/srv/noevia-ssd]=45
TGT_GLOB='/cache/tgt-*'
TGT_GUARD_MIN=60
PROTECT=()
DEFAULT_ROOTS=(/cache/tmp /cache/s3-target-ports /srv/noevia-ssd/target)

while [ $# -gt 0 ]; do
  case "$1" in
    --high) HIGH=$2; shift 2 ;;
    --low) LOW=$2; shift 2 ;;
    --guard-min) GUARD_MIN=$2; shift 2 ;;
    --dry-run) DRY=1; shift ;;
    --root) ROOTS+=("$2"); shift 2 ;;
    --tgt-glob) TGT_GLOB=$2; shift 2 ;;
    --protect) PROTECT+=("$2"); shift 2 ;;
    --heartbeat-min) HEARTBEAT_MIN=$2; shift 2 ;;
    --mount-limit) ml=${2#*=}; LIMIT_HIGH[${2%%=*}]=${ml%%:*}; LIMIT_LOW[${2%%=*}]=${ml##*:}; shift 2 ;;
    --no-mount-limits) LIMIT_HIGH=(); LIMIT_LOW=(); shift ;;
    -h|--help) sed -n '2,24p' "$0"; exit 0 ;;
    *) echo "autoprune: unknown argument $1" >&2; exit 2 ;;
  esac
done
[ ${#ROOTS[@]} -eq 0 ] && ROOTS=("${DEFAULT_ROOTS[@]}")
case "$HIGH$LOW$GUARD_MIN" in *[!0-9]*) echo "autoprune: numbers only" >&2; exit 2 ;; esac

mkdir -p "$LOGDIR" || exit 2
LOG=$LOGDIR/prune.log
log() { printf '%s %s\n' "$(date -u +%FT%TZ)" "$*" >> "$LOG"; }

# One run at a time (cron every 10 min, a prune of a 170 GB tree can take a few minutes).
exec 9>"$LOGDIR/.run.lock"
flock -n 9 || exit 0

# Small rotating log: 256 KB, keep 3 old ones.
rotate() {
  [ -f "$LOG" ] || return 0
  local size; size=$(stat -c %s "$LOG" 2>/dev/null || echo 0)
  [ "$size" -gt 262144 ] || return 0
  [ -f "$LOG.2" ] && mv -f "$LOG.2" "$LOG.3"
  [ -f "$LOG.1" ] && mv -f "$LOG.1" "$LOG.2"
  mv -f "$LOG" "$LOG.1"
}
rotate

pct() { # integer percent used of the filesystem holding $1
  df -B1 --output=used,size "$1" 2>/dev/null | awk 'NR==2 { if ($2 > 0) printf "%d", $1 * 100 / $2 }'
}
used_bytes() { df -B1 --output=used "$1" 2>/dev/null | awk 'NR==2 {print $1}'; }
mount_of() { df --output=target "$1" 2>/dev/null | awk 'NR==2 {print $1}'; }

# Is any running process using $1 (a real path)? Prints the reason and returns 0 when it is in use.
proc_uses() {
  local d=$1 hit tmp
  tmp=$(mktemp "${TMPDIR:-/tmp}/autoprune.XXXXXX") || { echo "mktemp-failed"; return 0; }
  local p
  for p in /proc/[0-9]*; do
    [ "${p#/proc/}" = "$$" ] && continue
    { tr '\0' '\n' < "$p/cmdline"; tr '\0' '\n' < "$p/environ"; readlink "$p/cwd"; readlink "$p/exe"; } 2>/dev/null
  done > "$tmp"
  if grep -F -q -e "$d" "$tmp"; then rm -f "$tmp"; echo "process-mentions-path"; return 0; fi
  rm -f "$tmp"
  hit=$(find /proc/[0-9]*/fd -lname "$d/*" -print -quit 2>/dev/null)
  if [ -n "$hit" ]; then echo "open-file($hit)"; return 0; fi
  if grep -l -F -s -e "$d/" /proc/[0-9]*/maps 2>/dev/null | grep -q .; then echo "mapped-by-process"; return 0; fi
  return 1
}

# A lock `<name>.lock` for this directory that is held right now.
lock_held() {
  local name=$1 ld f
  for ld in "${LOCKDIRS[@]}"; do
    [ -d "$ld" ] || continue
    f="$ld/$name.lock"
    if [ -e "$f" ] && ! flock -n "$f" true 2>/dev/null; then echo "lock-held($f)"; return 0; fi
  done
  return 1
}

# Skip reason for a candidate, or nothing when it may be deleted. $1 = directory.
skip_reason() {
  local d=$1 real name r guard=$GUARD_MIN
  real=$(readlink -f "$d") || { echo "unresolvable"; return; }
  name=$(basename "$real")
  if [ -n "${TGT_SET[$real]:-}" ]; then
    guard=$TGT_GUARD_MIN
    [ -L "$d" ] && { echo "symlink"; return; }
    case "$real" in /cache/?*) ;; *) echo "outside-/cache"; return ;; esac
    [ "$(dirname "$real")" = /cache ] || { echo "not-top-level"; return; }
    local pr
    for pr in "${PROTECT[@]}"; do [ "$real" = "$pr" ] && { echo "protected"; return; }; done
    if [ "$real" = /cache/tgt-ngs-bench ] && pgrep -f '[n]extest' >/dev/null 2>&1; then echo "protected(nextest-running)"; return; fi
  fi
  r=$(lock_held "$name") && { echo "$r"; return; }
  r=$(proc_uses "$real") && { echo "$r"; return; }
  if [ -n "$(find "$real" -maxdepth 3 -mmin "-$guard" -print -quit 2>/dev/null)" ]; then
    echo "modified-within-${guard}m"; return
  fi
}

newest_mtime() { find "$1" -maxdepth 3 -printf '%T@\n' 2>/dev/null | sort -n | tail -1 | cut -d. -f1; }

is_target_dir() { [ -d "$1" ] && [ ! -L "$1" ] && { [ -e "$1/.rustc_info.json" ] || [ -e "$1/CACHEDIR.TAG" ]; }; }

# Clear trash a crashed run left behind (renamed away earlier, after its in-use check).
clean_trash() {
  local root=$1 t
  for t in "$root"/.prune-trash/*; do
    [ -e "$t" ] || continue
    if [ "$DRY" = 1 ]; then log "DRYRUN would clear leftover trash $t"; continue; fi
    log "TRASH clearing leftover $t"
    nice -n 19 rm -rf -- "$t"
  done
}

declare -A TGT_SET=()
# Unique mount points of the roots.
declare -A MOUNT_ROOTS=()
for r in "${ROOTS[@]}"; do
  [ -d "$r" ] || continue
  m=$(mount_of "$r"); [ -n "$m" ] || continue
  MOUNT_ROOTS[$m]="${MOUNT_ROOTS[$m]:-} $r"
done

# Hourly heartbeat so the log shows the timer is alive and what the disks look like.
HB="$LOGDIR/.heartbeat"
if [ ! -f "$HB" ] || [ -n "$(find "$HB" -mmin "+$HEARTBEAT_MIN" -print 2>/dev/null)" ]; then
  line="OK"
  for m in "${!MOUNT_ROOTS[@]}"; do line="$line $m=$(pct "$m")%(>${LIMIT_HIGH[$m]:-$HIGH}->${LIMIT_LOW[$m]:-$LOW})"; done
  log "$line"
  : > "$HB"
fi

for m in "${!MOUNT_ROOTS[@]}"; do
  HIGH_M=${LIMIT_HIGH[$m]:-$HIGH}; LOW_M=${LIMIT_LOW[$m]:-$LOW}
  used=$(pct "$m")
  [ -n "$used" ] || continue
  [ "$used" -gt "$HIGH_M" ] || continue
  log "TRIGGER $m is ${used}% used (high ${HIGH_M}%, low ${LOW_M}%)$([ "$DRY" = 1 ] && echo ' DRY-RUN')"

  start_used=$(used_bytes "$m")
  list=$(mktemp "${TMPDIR:-/tmp}/autoprune-list.XXXXXX") || continue
  for root in ${MOUNT_ROOTS[$m]}; do
    clean_trash "$root"
    for d in "$root"/*/; do
      d=${d%/}
      case "$(basename "$d")" in .prune-*) continue ;; esac
      is_target_dir "$d" || continue
      mt=$(newest_mtime "$d"); [ -n "$mt" ] || mt=0
      printf '%s\t%s\n' "$mt" "$d" >> "$list"
    done
  done
  for d in $TGT_GLOB; do   # top-level tgt-* dirs on this mount (unquoted on purpose: the glob)
    [ -d "$d" ] && [ ! -L "$d" ] || continue
    case "$(basename "$d")" in .*) continue ;; esac
    [ "$(dirname "$d")" = "$(dirname "$TGT_GLOB")" ] || continue
    [ "$(mount_of "$d")" = "$m" ] || continue
    TGT_SET[$(readlink -f "$d")]=1
    mt=$(newest_mtime "$d"); [ -n "$mt" ] || mt=0
    printf '%s\t%s\n' "$mt" "$d" >> "$list"
  done
  sort -n "$list" -o "$list"   # oldest first

  freed_est=0
  size_m=$(df -B1 --output=size "$m" | awk 'NR==2 {print $1}')
  while IFS=$'\t' read -r mt d; do
    now=$(pct "$m")
    if [ "$DRY" = 1 ]; then
      # projected usage after the deletions listed so far
      now=$(awk -v u="$start_used" -v f="$freed_est" -v s="$size_m" 'BEGIN { printf "%d", (u - f) * 100 / s }')
    fi
    [ "$now" -lt "$LOW_M" ] && break
    real=$(readlink -f "$d")
    age_h=$(( ( $(date +%s) - mt ) / 3600 ))
    reason=$(skip_reason "$d")
    if [ -n "$reason" ]; then log "SKIP $real (newest file ${age_h}h old): $reason"; continue; fi
    if [ "$DRY" = 1 ]; then
      sz=$(du -sB1 "$real" 2>/dev/null | cut -f1); sz=${sz:-0}
      freed_est=$((freed_est + sz))
      log "DRYRUN would delete $real (newest file ${age_h}h old, $(awk -v b="$sz" 'BEGIN{printf "%.1f", b/1e9}') GB)"
      continue
    fi
    root=$(dirname "$real")
    trash="$root/.prune-trash"
    dest="$trash/$(basename "$real").$(date +%s)"
    case "$dest" in "$root"/.prune-trash/?*) ;; *) log "SKIP $real: bad trash path"; continue ;; esac
    mkdir -p "$trash" || continue
    before=$(used_bytes "$m")
    if ! mv -- "$real" "$dest" 2>/dev/null; then log "SKIP $real: rename failed"; continue; fi
    # Second check on the renamed directory (a job may have grabbed it since the first check); the old path
    # still shows in a new process's cmdline/env, so test both.
    if reason=$(proc_uses "$real") || reason=$(proc_uses "$dest"); then
      if [ ! -e "$real" ] && mv -- "$dest" "$real" 2>/dev/null; then
        log "RESTORED $real: became in use during the prune ($reason)"
      else
        log "WARN $real moved to $dest and could not be restored; it is in use ($reason), left in trash for the next run"
      fi
      continue
    fi
    tsz=$(du -sB1 "$dest" 2>/dev/null | cut -f1); tsz=${tsz:-0}
    nice -n 19 $(command -v ionice >/dev/null 2>&1 && echo "ionice -c3") rm -rf -- "$dest"
    after=$(used_bytes "$m")
    freed=$(awk -v b="$before" -v a="$after" 'BEGIN { printf "%.1f", (b - a) / 1e9 }')
    log "PRUNED $real size=$(awk -v b="$tsz" 'BEGIN{printf "%.1f", b/1e9}')GB freed=${freed}GB $m now ${pct_now:-$(pct "$m")}% used"
  done < "$list"
  rm -f "$list"

  end=$(pct "$m")
  if [ "$DRY" = 1 ]; then
    log "DRYRUN done $m: would free about $(awk -v f="$freed_est" 'BEGIN{printf "%.1f", f/1e9}') GB"
  elif [ "$end" -ge "$LOW_M" ]; then
    log "WARN $m is still ${end}% used (low ${LOW_M}%): nothing more could be deleted safely (all remaining dirs in use, recent, or not cargo target dirs)"
  else
    log "DONE $m ${used}% -> ${end}% used, freed $(awk -v b="$start_used" -v a="$(used_bytes "$m")" 'BEGIN{printf "%.1f", (b - a)/1e9}') GB in total"
  fi
done
exit 0
