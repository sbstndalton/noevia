#!/usr/bin/env bash
# Self-test for memcap.sh and proc-watchdog.py. Never allocates more than ~600 MB; run on the build host (Linux).
#   tools/buildhost/test-buildhost.sh
set -uo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
tmp=$(mktemp -d); pids=()
cleanup() { for p in "${pids[@]:-}"; do [ -n "$p" ] && kill -9 "$p" 2>/dev/null; done; rm -rf "$tmp"; }
trap cleanup EXIT
fail=0; ok() { echo "PASS $*"; }; bad() { echo "FAIL $*"; fail=1; }
HOG='import sys,time; n=int(sys.argv[1])*1024*1024; b=bytearray(n)
for i in range(0,n,4096): b[i]=1
time.sleep(120)'
SMALL='import sys; n=int(sys.argv[1])*1024*1024; b=bytearray(n)
for i in range(0,n,4096): b[i]=1'

# ---- memcap ----
PCRUN_MEM_MAX=300M "$here/memcap.sh" python3 -c "$SMALL" 600 2>"$tmp/e1"; rc=$?
{ [ $rc = 137 ] || [ $rc = 1 ]; } && ok "memcap: 600 MB allocator dies under a 300M cap (rc=$rc; $(head -1 "$tmp/e1"))" || bad "memcap: allocator not stopped rc=$rc"
PCRUN_MEM_MAX=300M "$here/memcap.sh" python3 -c "$SMALL" 50 2>/dev/null; rc=$?
[ $rc = 0 ] && ok "memcap: 50 MB allocator passes under a 300M cap" || bad "memcap: small job failed rc=$rc"
PCRUN_MEM_MAX=0 "$here/memcap.sh" true 2>/dev/null && ok "memcap: PCRUN_MEM_MAX=0 disables" || bad "memcap: disable"
"$here/memcap.sh" --max junk true 2>/dev/null; [ $? = 2 ] && ok "memcap: bad size rejected" || bad "memcap: bad size"
MEMCAP_FORCE_FALLBACK=1 PCRUN_MEM_MAX=300M PCRUN_VMEM_FACTOR=3 "$here/memcap.sh" python3 -c "$SMALL" 2000 2>"$tmp/e2"; rc=$?
[ $rc != 0 ] && grep -q FALLBACK "$tmp/e2" && ok "memcap: fallback (address-space) stops a 2 GB allocation (rc=$rc)" || bad "memcap: fallback rc=$rc"

# ---- watchdog ----
export WATCHDOG_LOGDIR=$tmp/wd THRESH_MB=200 WINDOW_S=2 WATCHDOG_MATCH_EXTRA=hog-test-marker WATCHDOG_LABEL="Test watchdog"
python3 -c "$HOG" 300 hog-test-marker & big=$!; pids+=($big)
python3 -c "$HOG" 50 hog-test-marker & small=$!; pids+=($small)
bash -c 'exec -a llama-server python3 -c "$0" 300 hog-test-marker' "$HOG" & llama=$!; pids+=($llama)
sleep 2
python3 "$here/proc-watchdog.py" --dry >"$tmp/dry.out"
kill -0 $big 2>/dev/null && grep -q "DRY would kill pid=$big " "$tmp/dry.out" && [ ! -s "$tmp/wd/inbox-outbox.txt" ] && ok "watchdog --dry reports pid $big, kills nothing, queues nothing" || bad "watchdog --dry ($(cat "$tmp/dry.out"))"
python3 "$here/proc-watchdog.py"
sleep 0.5
kill -0 $big 2>/dev/null && bad "watchdog: 300 MB hog (over 200 MB) still alive" || ok "watchdog: 300 MB hog killed after the confirmation window"
kill -0 $small 2>/dev/null && ok "watchdog: 50 MB process (under threshold) untouched" || bad "watchdog: killed an under-threshold process"
kill -0 $llama 2>/dev/null && ok "watchdog: llama-named 300 MB process never killed" || bad "watchdog: killed the llama-named process"
grep -E "KILLED pid=$big rss=0\.[0-9]GB cwd=.* cmd='python3" "$tmp/wd/watchdog.log" >/dev/null && ok "watchdog.log has pid, RSS, cwd, cmd" || bad "watchdog.log: $(cat "$tmp/wd/watchdog.log")"
[ "$(wc -l <"$tmp/wd/inbox-outbox.txt")" = 1 ] && grep -q "Test watchdog -> Overseer: killed python3 [0-9]* GB cwd " "$tmp/wd/inbox-outbox.txt" && ok "exactly one inbox line queued: $(cat "$tmp/wd/inbox-outbox.txt")" || bad "inbox line: $(cat "$tmp/wd/inbox-outbox.txt" 2>&1)"
python3 "$here/proc-watchdog.py"; [ "$(wc -l <"$tmp/wd/inbox-outbox.txt")" = 1 ] && ok "second run adds nothing" || bad "second run queued again"
[ $fail = 0 ] && echo "ALL PASS" || { echo "SOME FAILED"; exit 1; }
