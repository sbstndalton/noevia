#!/usr/bin/env bash
# sccache-slot.sh: run a build/test command with a shared, size-limited sccache compile cache and
# a freshly wiped per-slot Cargo target directory (NEVER a shared Cargo target directory).
#
# Why: Cargo passes --out-dir and -L dependency=<CARGO_TARGET_DIR>/... to rustc. Unique per-worktree
# target dirs cause 0% cross-worktree sccache hits for Rust. Holding an exclusive flock on a fixed
# slot path (<target-root>/slot-<1..N>) and wiping it BEFORE start and on EXIT gives sccache stable
# target paths (high foreign-crate hit rate across worktrees) while guaranteeing zero stale artifacts
# and zero mtime-based rebuild hazards.
#
# Usage:
#   sccache-slot.sh [--cache-dir DIR] [--max-size SIZE] [--target-root DIR] [--lock-dir DIR]
#                   [--slots N] [--no-cache-evict | --offline-evict] [--disable] -- <command...>
#
# Environment:
#   SCCACHE_DIR                 shared cache directory (default: /cache/sccache)
#   SCCACHE_CACHE_SIZE          cache size cap, e.g. 32G, 40G, 512M (default: 32G)
#   SCCACHE_SLOT_ROOT           parent for wiped slot-* target dirs (default: /cache/targets)
#   SCCACHE_SLOT_LOCKS          lock directory (default: /cache/locks)
#   SCCACHE_SLOTS               max concurrent slot target dirs (default: 3)
#   SCCACHE_SLOT_NO_EVICT       set to 1 to skip manual file eviction (daemon manages its own LRU cap)
#   SCCACHE_SLOT_OFFLINE_EVICT  set to 1 to request manual file eviction when no live daemon owns cache
#   SCCACHE_SYSTEMD_UNIT        user systemd unit to probe (default: noevia-sccache.service; empty disables)
#   SCCACHE_SERVER_HOST         daemon host to probe (default: 127.0.0.1)
#   SCCACHE_SERVER_PORT         daemon port to probe (default: 4226)
#   SCCACHE_SERVER_UDS          optional Unix domain socket path to probe
#   NOEVIA_SCCACHE_SLOT         set to 0 to disable sccache and use a unique wiped target dir (way back)
set -uo pipefail

CACHE_DIR="${SCCACHE_DIR:-/cache/sccache}"
MAX_SIZE="${SCCACHE_CACHE_SIZE:-32G}"
TARGET_ROOT="${SCCACHE_SLOT_ROOT:-/cache/targets}"
LOCK_DIR="${SCCACHE_SLOT_LOCKS:-/cache/locks}"
SLOTS="${SCCACHE_SLOTS:-3}"
SYSTEMD_UNIT="${SCCACHE_SYSTEMD_UNIT-noevia-sccache.service}"
NO_CACHE_EVICT=0
[ "${SCCACHE_SLOT_NO_EVICT:-0}" = "1" ] && NO_CACHE_EVICT=1
OFFLINE_EVICT=0
[ "${SCCACHE_SLOT_OFFLINE_EVICT:-0}" = "1" ] && OFFLINE_EVICT=1
DISABLE=0
[ "${NOEVIA_SCCACHE_SLOT:-1}" = "0" ] && DISABLE=1

die() { echo "sccache-slot: $*" >&2; exit 2; }

while [ $# -gt 0 ]; do
  case "$1" in
    --cache-dir) [ $# -ge 2 ] || die "--cache-dir needs a path"; CACHE_DIR=$2; shift 2 ;;
    --max-size) [ $# -ge 2 ] || die "--max-size needs a size (e.g. 32G)"; MAX_SIZE=$2; shift 2 ;;
    --target-root) [ $# -ge 2 ] || die "--target-root needs a path"; TARGET_ROOT=$2; shift 2 ;;
    --lock-dir) [ $# -ge 2 ] || die "--lock-dir needs a path"; LOCK_DIR=$2; shift 2 ;;
    --slots) [ $# -ge 2 ] || die "--slots needs an integer"; SLOTS=$2; shift 2 ;;
    --no-cache-evict) NO_CACHE_EVICT=1; OFFLINE_EVICT=0; shift ;;
    --offline-evict) OFFLINE_EVICT=1; NO_CACHE_EVICT=0; shift ;;
    --disable) DISABLE=1; shift ;;
    --) shift; break ;;
    -h|--help) sed -n '2,27p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) die "unknown option '$1' (put the command after --)" ;;
  esac
done
[ $# -gt 0 ] || die "no command given (put the command after --)"
[[ "$SLOTS" =~ ^[1-9][0-9]*$ ]] || die "--slots must be a positive integer (got '$SLOTS')"

parse_bytes() {
  local raw=$1
  if [[ "$raw" =~ ^([0-9]+)[Gg][Ii]?[Bb]?$ ]]; then
    echo $(( 10#${BASH_REMATCH[1]} * 1024 * 1024 * 1024 ))
  elif [[ "$raw" =~ ^([0-9]+)[Mm][Ii]?[Bb]?$ ]]; then
    echo $(( 10#${BASH_REMATCH[1]} * 1024 * 1024 ))
  elif [[ "$raw" =~ ^([0-9]+)[Kk][Ii]?[Bb]?$ ]]; then
    echo $(( 10#${BASH_REMATCH[1]} * 1024 ))
  elif [[ "$raw" =~ ^([0-9]+)[Bb]?$ ]]; then
    echo $(( 10#${BASH_REMATCH[1]} ))
  else
    return 1
  fi
}

MAX_BYTES=$(parse_bytes "$MAX_SIZE") || die "invalid --max-size '$MAX_SIZE' (use e.g. 32G, 512M)"
[ "$MAX_BYTES" -gt 0 ] || die "--max-size must be > 0"
MAX_MB=$(( MAX_BYTES / 1048576 ))

dir_bytes() {
  local d=$1
  [ -d "$d" ] || { echo 0; return; }
  python3 - "$d" <<'PY'
import os, sys
root = sys.argv[1]
total = 0
for base, _, files in os.walk(root):
    for f in files:
        p = os.path.join(base, f)
        try:
            total += os.lstat(p).st_size
        except OSError:
            pass
print(total)
PY
}

# Return 0 and print a short reason if a live sccache daemon appears to manage $1.
# Never starts an sccache daemon (uses direct socket probes and SCCACHE_START_SERVER=0).
live_daemon_reason() {
  local d=$1
  local target_real
  target_real=$(python3 -c 'import os, sys; print(os.path.realpath(sys.argv[1]))' "$d" 2>/dev/null || echo "$d")

  _stats_cache_relation() {
    if [ -n "${_SCCACHE_STATS_TIMEOUT_FILE:-}" ] && [ -s "$_SCCACHE_STATS_TIMEOUT_FILE" ]; then
      echo "unknown"
      return
    fi
    python3 - "$SCCACHE_CMD" "$target_real" "$d" "${_SCCACHE_STATS_TIMEOUT_FILE:-}" <<'PY'
import os, re, signal, subprocess, sys

cmd, target_arg, cache_dir, flag_file = sys.argv[1:5]
target = os.path.realpath(target_arg)
env = os.environ.copy()
env["SCCACHE_START_SERVER"] = "0"
env["SCCACHE_DIR"] = cache_dir

try:
    p = subprocess.Popen(
        [cmd, "--show-stats"],
        env=env,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )
except OSError:
    print("unknown")
    sys.exit(0)

try:
    out_bytes, _ = p.communicate(timeout=5)
except subprocess.TimeoutExpired:
    try:
        os.killpg(p.pid, signal.SIGKILL)
    except OSError:
        try:
            p.kill()
        except OSError:
            pass
    try:
        p.wait(timeout=1)
    except Exception:
        pass
    if flag_file:
        try:
            with open(flag_file, "w") as f:
                f.write("timeout\n")
        except OSError:
            pass
    print("unknown")
    sys.exit(0)
except Exception:
    print("unknown")
    sys.exit(0)

if p.returncode != 0:
    print("unknown")
    sys.exit(0)

out = out_bytes.decode("utf-8", errors="replace")
m = re.search(r'^\s*Cache location\s+Local disk:\s+"([^"]+)"', out, re.M)
if not m:
    print("unknown")
else:
    loc = os.path.realpath(m.group(1))
    print("match" if loc == target else "other")
PY
  }

  # 1. Systemd user service managing the cache.
  if [ -n "$SYSTEMD_UNIT" ] && command -v systemctl >/dev/null 2>&1; then
    # A non-interactive ssh has no user-session variables; point at the user manager if its socket exists.
    local _uid sd_rc
    _uid=$(id -u)
    : "${XDG_RUNTIME_DIR:=/run/user/$_uid}"; export XDG_RUNTIME_DIR
    if [ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ] && [ -S "$XDG_RUNTIME_DIR/bus" ]; then
      export DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/bus"
    fi
    sd_rc=$(python3 - "$SYSTEMD_UNIT" <<'PY'
import os, signal, subprocess, sys

try:
    p = subprocess.Popen(
        ["systemctl", "--user", "is-active", "--quiet", sys.argv[1]],
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )
except OSError as e:
    print(f"oserror-{e.errno or 0}")
    sys.exit(0)

try:
    print(p.wait(timeout=5))
except subprocess.TimeoutExpired:
    try:
        os.killpg(p.pid, signal.SIGKILL)
    except OSError:
        try:
            p.kill()
        except OSError:
            pass
    try:
        p.wait(timeout=1)
    except Exception:
        pass
    print("timeout")
except Exception as e:
    print(type(e).__name__)
PY
    )
    if [ "$sd_rc" = "0" ]; then
      local unit_cache_dir rel
      unit_cache_dir=$(python3 - "$SYSTEMD_UNIT" <<'PY'
import os, re, signal, subprocess, sys

try:
    p = subprocess.Popen(
        ["systemctl", "--user", "show", "-p", "Environment", "--value", sys.argv[1]],
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )
except OSError:
    sys.exit(0)

try:
    out_bytes, _ = p.communicate(timeout=5)
except subprocess.TimeoutExpired:
    try:
        os.killpg(p.pid, signal.SIGKILL)
    except OSError:
        try:
            p.kill()
        except OSError:
            pass
    try:
        p.wait(timeout=1)
    except Exception:
        pass
    sys.exit(0)
except Exception:
    sys.exit(0)

if p.returncode != 0:
    sys.exit(0)

out = out_bytes.decode("utf-8", errors="replace")
for tok in out.split():
    m = re.match(r'^"?SCCACHE_DIR=([^"]*)"?$', tok)
    if m:
        print(m.group(1))
        break
PY
      )
      if [ -n "$unit_cache_dir" ]; then
        local unit_real
        unit_real=$(python3 -c 'import os, sys; print(os.path.realpath(sys.argv[1]))' "$unit_cache_dir" 2>/dev/null || echo "$unit_cache_dir")
        if [ "$unit_real" = "$target_real" ]; then
          echo "systemd-unit:$SYSTEMD_UNIT"
          return 0
        fi
        # Active unit explicitly owns a different directory; continue checking UDS/TCP probes.
      else
        rel=$(_stats_cache_relation)
        if [ "$rel" != "other" ]; then
          echo "systemd-unit:$SYSTEMD_UNIT"
          return 0
        fi
      fi
    elif [ "$sd_rc" = "3" ] || [ "$sd_rc" = "4" ]; then
      : # Confirmed inactive / unit not found; continue checking UDS/TCP probes.
    else
      echo "systemd-probe-error:$SYSTEMD_UNIT:rc=${sd_rc:-unknown}"
      return 0
    fi
  fi

  # 2. Explicit Unix domain socket (SCCACHE_SERVER_UDS).
  if [ -n "${SCCACHE_SERVER_UDS:-}" ] && [ -S "$SCCACHE_SERVER_UDS" ]; then
    local uds_err uds_rc
    uds_err=$(python3 - "$SCCACHE_SERVER_UDS" <<'PY' 2>/dev/null
import socket, sys
s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.settimeout(0.2)
try:
    s.connect(sys.argv[1])
except (ConnectionRefusedError, FileNotFoundError):
    sys.exit(1)
except (TimeoutError, socket.timeout, BlockingIOError, PermissionError, OSError, Exception) as e:
    print(type(e).__name__)
    sys.exit(0)
finally:
    s.close()
PY
    )
    uds_rc=$?
    if [ "$uds_rc" -eq 0 ]; then
      if [ -n "$uds_err" ]; then
        echo "uds-probe-error:$SCCACHE_SERVER_UDS:$uds_err"
        return 0
      fi
      local rel
      rel=$(_stats_cache_relation)
      if [ "$rel" != "other" ]; then
        echo "uds:$SCCACHE_SERVER_UDS"
        return 0
      fi
    elif [ "$uds_rc" -ne 1 ]; then
      echo "uds-probe-error:$SCCACHE_SERVER_UDS:rc=$uds_rc"
      return 0
    fi
  fi

  # 3. Shared TCP server port (SCCACHE_SERVER_HOST / SCCACHE_SERVER_PORT, default 127.0.0.1:4226).
  local srv_host="${SCCACHE_SERVER_HOST:-127.0.0.1}"
  local srv_port="${SCCACHE_SERVER_PORT:-4226}"
  if [[ "$srv_port" =~ ^[0-9]+$ ]] && [ "$srv_port" -gt 0 ] && [ "$srv_port" -le 65535 ]; then
    local tcp_err tcp_rc
    tcp_err=$(python3 - "$srv_host" "$srv_port" <<'PY' 2>/dev/null
import socket, sys
try:
    s = socket.create_connection((sys.argv[1], int(sys.argv[2])), timeout=0.2)
except (ConnectionRefusedError, FileNotFoundError):
    sys.exit(1)
except (TimeoutError, socket.timeout, BlockingIOError, PermissionError, OSError, Exception) as e:
    print(type(e).__name__)
    sys.exit(0)
else:
    s.close()
PY
    )
    tcp_rc=$?
    if [ "$tcp_rc" -eq 0 ]; then
      if [ -n "$tcp_err" ]; then
        echo "tcp-probe-error:${srv_host}:${srv_port}:$tcp_err"
        return 0
      fi
      local rel
      rel=$(_stats_cache_relation)
      if [ "$rel" != "other" ]; then
        echo "tcp:${srv_host}:${srv_port}"
        return 0
      fi
    elif [ "$tcp_rc" -ne 1 ]; then
      echo "tcp-probe-error:${srv_host}:${srv_port}:rc=$tcp_rc"
      return 0
    fi
  fi

  return 1
}

enforce_cache_cap() {
  local d=$1 cap=$2
  [ -d "$d" ] || return 0
  if [ "$NO_CACHE_EVICT" = "1" ]; then
    return 0
  fi
  local live_reason
  if live_reason=$(live_daemon_reason "$d"); then
    if [ "$OFFLINE_EVICT" = "1" ]; then
      echo "sccache-slot: refusing --offline-evict for $d (live sccache daemon: $live_reason)" >&2
    else
      echo "sccache-slot: skipping manual cache eviction for $d (live sccache daemon: $live_reason)" >&2
    fi
    return 0
  fi
  local cur
  cur=$(dir_bytes "$d")
  if [ "$cur" -le "$cap" ]; then
    return 0
  fi
  # Prune oldest regular files inside $d only (serialized via cache-prune lock) down to 85% of cap.
  local target_bytes=$(( cap * 85 / 100 ))
  local pruned
  pruned=$(python3 - "$d" "$target_bytes" <<'PY'
import os, stat, sys
root = os.path.realpath(sys.argv[1])
target = int(sys.argv[2])
entries = []
total = 0
for base, _, files in os.walk(root):
    for f in files:
        p = os.path.join(base, f)
        try:
            st = os.lstat(p)
            if not stat.S_ISREG(st.st_mode):
                continue
            total += st.st_size
            entries.append((st.st_mtime, st.st_size, p))
        except OSError:
            pass
entries.sort(key=lambda x: x[0])
removed = 0
for _, sz, p in entries:
    if total <= target:
        break
    rp = os.path.realpath(p)
    if not rp.startswith(root + os.sep):
        continue
    try:
        os.unlink(p)
        total -= sz
        removed += 1
    except OSError:
        pass
print(f"{removed} {total}")
PY
  )
  echo "sccache-slot: pruned cache $d (cap=${MAX_SIZE}): removed_files=${pruned%% *} remaining_bytes=${pruned#* }" >&2
}

SCCACHE_CMD="${SCCACHE_BIN:-sccache}"

read_rust_stats() {
  if [ -n "${_SCCACHE_STATS_TIMEOUT_FILE:-}" ] && [ -s "$_SCCACHE_STATS_TIMEOUT_FILE" ]; then
    echo "0 0"
    return
  fi
  python3 - "$SCCACHE_CMD" "${_SCCACHE_STATS_TIMEOUT_FILE:-}" <<'PY'
import os, signal, subprocess, sys

cmd, flag_file = sys.argv[1], sys.argv[2]
try:
    p = subprocess.Popen(
        [cmd, "--show-stats"],
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )
except OSError:
    print("0 0")
    sys.exit(0)

try:
    out_bytes, _ = p.communicate(timeout=5)
except subprocess.TimeoutExpired:
    try:
        os.killpg(p.pid, signal.SIGKILL)
    except OSError:
        try:
            p.kill()
        except OSError:
            pass
    try:
        p.wait(timeout=1)
    except Exception:
        pass
    if flag_file:
        try:
            with open(flag_file, "w") as f:
                f.write("timeout\n")
        except OSError:
            pass
    print("0 0")
    sys.exit(0)
except Exception:
    print("0 0")
    sys.exit(0)

if p.returncode != 0:
    print("0 0")
    sys.exit(0)

out = out_bytes.decode("utf-8", errors="replace")
hits = "0"
misses = "0"
for line in out.splitlines():
    if line.startswith("Cache hits (Rust)"):
        parts = line.split()
        if parts and parts[-1].isdigit():
            hits = parts[-1]
    elif line.startswith("Cache misses (Rust)"):
        parts = line.split()
        if parts and parts[-1].isdigit():
            misses = parts[-1]
print(f"{hits} {misses}")
PY
}

mkdir -p "$TARGET_ROOT" "$LOCK_DIR" || die "failed to create $TARGET_ROOT or $LOCK_DIR"

# Way back: disable sccache and use a unique, freshly wiped target dir cleaned on exit.
if [ "$DISABLE" = "1" ]; then
  uniq_tgt=$(mktemp -d "$TARGET_ROOT/noscc-XXXXXX") || die "failed to create temp target dir"
  cleanup_noscc() { rm -rf -- "$uniq_tgt"; }
  trap cleanup_noscc EXIT
  export CARGO_TARGET_DIR="$uniq_tgt"
  export CARGO_INCREMENTAL=0
  unset RUSTC_WRAPPER || true
  "$@"
  rc=$?
  cleanup_noscc
  trap - EXIT
  wiped=1; [ -e "$uniq_tgt" ] && wiped=0
  echo "SCCACHE_SLOT_SUMMARY slot=disabled cache_dir=$CACHE_DIR size_mb=0 limit_mb=$MAX_MB rust_hits_delta=0 rust_misses_delta=0 hit_rate=n/a target_wiped=$wiped rc=$rc"
  exit "$rc"
fi

mkdir -p "$CACHE_DIR" || die "failed to create cache dir $CACHE_DIR"
export SCCACHE_DIR="$CACHE_DIR"
export SCCACHE_CACHE_SIZE="$MAX_SIZE"
export CARGO_INCREMENTAL=0

_SCCACHE_STATS_TIMEOUT_FILE=$(mktemp "${TMPDIR:-/tmp}/sccache-slot-stats.XXXXXX" 2>/dev/null || true)
cleanup_stats_flag() {
  [ -n "${_SCCACHE_STATS_TIMEOUT_FILE:-}" ] && rm -f -- "$_SCCACHE_STATS_TIMEOUT_FILE"
}
trap cleanup_stats_flag EXIT

# Enforce cap under a dedicated prune lock before starting sccache (unless disabled or a live
# daemon already owns CACHE_DIR), and start the shared daemon INSIDE the cap lock (closing fd 9
# via 9>&-) and BEFORE acquiring slot flock fd 8 so the daemon never inherits either lock fd.
have_sccache=0
evict_mode="manual"
[ "$NO_CACHE_EVICT" = "1" ] && evict_mode="disabled"
if command -v "$SCCACHE_CMD" >/dev/null 2>&1; then
  have_sccache=1
  started_in_lock=0
  if [ "$NO_CACHE_EVICT" = "0" ]; then
    if pre_live_reason=$(live_daemon_reason "$CACHE_DIR"); then
      evict_mode="skipped-live"
      if [ "$OFFLINE_EVICT" = "1" ]; then
        echo "sccache-slot: refusing --offline-evict for $CACHE_DIR (live sccache daemon: $pre_live_reason)" >&2
      else
        echo "sccache-slot: skipping manual cache eviction for $CACHE_DIR (live sccache daemon: $pre_live_reason)" >&2
      fi
    elif command -v flock >/dev/null 2>&1; then
      cap_out=$(
        if ! exec 9>"$LOCK_DIR/sccache-cap.lock"; then
          echo "sccache-slot: warning: failed to open sccache-cap.lock; skipping manual cache eviction" >&2
          "$SCCACHE_CMD" --start-server >/dev/null 2>&1 || true
          echo "skipped-live:cap-lock-error"
          exit 0
        fi
        if flock -w 30 9; then
          if live_reason=$(live_daemon_reason "$CACHE_DIR" 9>&-); then
            echo "skipped-live:$live_reason"
          else
            enforce_cache_cap "$CACHE_DIR" "$MAX_BYTES" 9>&-
          fi
          "$SCCACHE_CMD" --start-server 9>&- >/dev/null 2>&1 || true
        else
          echo "sccache-slot: warning: timed out waiting for sccache-cap.lock; skipping manual cache eviction" >&2
          "$SCCACHE_CMD" --start-server 9>&- >/dev/null 2>&1 || true
          echo "skipped-live:cap-lock-timeout"
        fi
      )
      started_in_lock=1
      case "$cap_out" in
        skipped-live:*)
          evict_mode="skipped-live"
          r="${cap_out#skipped-live:}"
          if [ "$r" != "cap-lock-timeout" ] && [ "$r" != "cap-lock-error" ]; then
            if [ "$OFFLINE_EVICT" = "1" ]; then
              echo "sccache-slot: refusing --offline-evict for $CACHE_DIR (live sccache daemon: $r)" >&2
            else
              echo "sccache-slot: skipping manual cache eviction for $CACHE_DIR (live sccache daemon: $r)" >&2
            fi
          fi
          ;;
      esac
    else
      enforce_cache_cap "$CACHE_DIR" "$MAX_BYTES"
    fi
  fi
  if [ "$started_in_lock" = "0" ]; then
    "$SCCACHE_CMD" --start-server >/dev/null 2>&1 || true
  fi
  export RUSTC_WRAPPER="$SCCACHE_CMD"
else
  echo "sccache-slot: warning: $SCCACHE_CMD not found in PATH, running without compiler cache" >&2
  unset RUSTC_WRAPPER || true
fi

# Acquire an exclusive slot lock (1..SLOTS); fallback to a unique temp target dir if all slots busy.
slot_name="fallback"
tgt=""
lock_fd_open=0
if command -v flock >/dev/null 2>&1; then
  for k in $(seq 1 "$SLOTS"); do
    exec 8>"$LOCK_DIR/scc-slot-$k.lock"
    if flock -n 8; then
      slot_name="slot-$k"
      tgt="$TARGET_ROOT/slot-$k"
      lock_fd_open=1
      break
    fi
    exec 8>&-
  done
fi
if [ -z "$tgt" ]; then
  tgt=$(mktemp -d "$TARGET_ROOT/scc-fallback-XXXXXX") || die "failed to create fallback target dir"
fi

# NEVER reuse a Cargo target directory: wipe before start AND on exit, failing closed if wipe fails.
rm -rf -- "$tgt"
[ ! -e "$tgt" ] || die "failed to wipe target dir $tgt before start"
mkdir -p "$tgt" || die "failed to create clean target dir $tgt"

wiped=0
cleanup_slot() {
  rm -rf -- "$tgt"
  if [ ! -e "$tgt" ]; then wiped=1; else wiped=0; fi
  cleanup_stats_flag
  if [ "$lock_fd_open" = "1" ]; then
    exec 8>&- 2>/dev/null || true
    lock_fd_open=0
  fi
}
trap cleanup_slot EXIT

export CARGO_TARGET_DIR="$tgt"

before_hits=0; before_misses=0
if [ "$have_sccache" = "1" ]; then
  read -r before_hits before_misses <<<"$(read_rust_stats 8>&-)"
fi

# Close flock fd 8 in the child so neither a restarted sccache daemon nor any test subprocess can hold the slot lock.
"$@" 8>&-
rc=$?

# Enforce cap after build as well when no live daemon owns CACHE_DIR (never unlink under a live daemon).
if [ "$have_sccache" = "1" ] && [ "$NO_CACHE_EVICT" = "0" ]; then
  if [ "$evict_mode" = "skipped-live" ]; then
    : # Already logged live-daemon ownership before build; never unlink under the running daemon.
  elif post_live_reason=$(live_daemon_reason "$CACHE_DIR"); then
    evict_mode="skipped-live"
    echo "sccache-slot: skipping manual cache eviction for $CACHE_DIR (live sccache daemon: $post_live_reason)" >&2
  elif command -v flock >/dev/null 2>&1; then
    (
      exec 9>"$LOCK_DIR/sccache-cap.lock"
      flock -w 30 9 && enforce_cache_cap "$CACHE_DIR" "$MAX_BYTES"
    ) 8>&-
  else
    enforce_cache_cap "$CACHE_DIR" "$MAX_BYTES" 8>&-
  fi
fi

after_hits=0; after_misses=0
if [ "$have_sccache" = "1" ]; then
  read -r after_hits after_misses <<<"$(read_rust_stats 8>&-)"
fi

dh=$(( after_hits - before_hits ))
dm=$(( after_misses - before_misses ))
[ "$dh" -lt 0 ] && dh=0
[ "$dm" -lt 0 ] && dm=0
tot=$(( dh + dm ))
if [ "$tot" -gt 0 ]; then
  hit_rate=$(awk -v h="$dh" -v t="$tot" 'BEGIN { printf "%.1f", (h * 100.0) / t }')
else
  hit_rate="0.0"
fi
size_mb=$(( $(dir_bytes "$CACHE_DIR") / 1048576 ))

cleanup_slot
trap - EXIT

echo "SCCACHE_SLOT_SUMMARY slot=$slot_name cache_dir=$CACHE_DIR size_mb=$size_mb limit_mb=$MAX_MB rust_hits_delta=$dh rust_misses_delta=$dm hit_rate=${hit_rate}% target_wiped=$wiped rc=$rc cache_evict=$evict_mode"
exit "$rc"
