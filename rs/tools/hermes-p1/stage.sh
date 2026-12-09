#!/usr/bin/env bash
# Staging bring-up on the Hermes host. DRY unless --apply. Nothing here touches DaServer or the inference containers.
#   stage.sh preflight
#   stage.sh up [--apply]
#   stage.sh status
#   stage.sh down [--apply]
#   stage.sh rollback [--apply] [--remove-net-rules]
#   stage.sh watch            (started by `up`: stops every instance while the pause file exists)
. "$(dirname "$0")/lib.sh"
CMD=${1:-preflight}; shift || true
APPLY=0 REMOVE_NET=0
for a in "$@"; do
  case $a in --apply) APPLY=1 ;; --remove-net-rules) REMOVE_NET=1 ;; *) die "unknown argument $a" ;; esac
done
PIDFILE=$ROOT/watchdog.pid
FAIL=0
check() { # check <label> <command...>
  local label=$1; shift
  if "$@" >/dev/null 2>&1; then say "ok    $label"; else say "FAIL  $label"; FAIL=1; fi
}
not() { ! "$@"; }
net_check() {
  local pre=(); [ "$(id -u)" = 0 ] || pre=(sudo -n)
  "${pre[@]}" env "NOEVIA_HERMES_MODEL_BASE_URL=${NOEVIA_HERMES_MODEL_BASE_URL:-}" "NOEVIA_HERMES_ALLOW=${NOEVIA_HERMES_ALLOW:-}" \
    "NOEVIA_HERMES_BIND_IP=$BIND_IP" "NOEVIA_HERMES_PEER_IP=$PEER_IP" "NOEVIA_HERMES_LINK_IF=$LINK_IF" "$HERE/net-rules.sh" check
}
has_ip() { ip -4 -o addr show dev "$LINK_IF" | grep -qF " $BIND_IP/"; }
disk_ok() { [ "$(df --output=pcent / | tail -1 | tr -dc 0-9)" -lt 92 ]; }

preflight() {
  check "not paused" not paused
  check "outside the 07:20-09:30 UTC blackout" not blackout
  check "disk below 92%" disk_ok
  check "pinned image present" docker image inspect "$HERMES_IMAGE"
  check "venv volume $VENV_VOLUME" docker volume inspect "$VENV_VOLUME"
  check "ripgrep volume $RG_VOLUME" docker volume inspect "$RG_VOLUME"
  check "interpreter directory" test -d "$PYTHON_DIR"
  check "Hermes code is upstream 2e0157dd, unmodified" "$HERE/verify-pin.sh"
  check "at least one provisioned instance" test -s "$ROOT/registry.tsv"
  check "$BIND_IP is on $LINK_IF" has_ip
  check "firewall rules installed (needs root)" net_check
}

expect() { # expect <status> <profile> [with-key]
  local want=$1 p=$2 url got
  url=http://$BIND_IP:$((PORT_BASE + $(slot_of "$p")))/p/$p/v1/capabilities
  if [ "${3:-}" = with-key ]; then
    got=$(printf 'header = "Authorization: Bearer %s"\n' "$(profile_key "$p")" | curl -s -o /dev/null -w '%{http_code}' -m 5 -K - "$url" || true)
  else
    got=$(curl -s -o /dev/null -w '%{http_code}' -m 5 "$url" || true)
  fi
  [ "$got" = "$want" ]
}

stop_watchdog() {
  [ -f "$PIDFILE" ] || return 0
  local pid; pid=$(cat "$PIDFILE")
  if [ -r "/proc/$pid/cmdline" ] && tr '\0' ' ' < "/proc/$pid/cmdline" | grep -q 'stage.sh watch'; then kill "$pid" || true; fi
  rm -f "$PIDFILE"
}

down_all() {
  local p
  for p in $(profiles); do
    if [ "$APPLY" = 1 ]; then compose "$p" down; else say "DRY: would stop and remove containers of $p (data kept)"; fi
  done
}

case $CMD in
  preflight) preflight; exit $FAIL ;;
  up)
    preflight
    if [ "$APPLY" != 1 ]; then
      for p in $(profiles); do say "DRY: would start $PROJECT_PREFIX-$p on $BIND_IP:$((PORT_BASE + $(slot_of "$p")))"; done
      say "DRY: would verify 401 without a key and 200 with it, then start the pause watchdog"
      exit 0
    fi
    [ "$FAIL" = 0 ] || die "preflight failed; nothing started"
    for p in $(profiles); do
      compose "$p" up -d
      ok=0
      for _ in $(seq 60); do expect 200 "$p" with-key && { ok=1; break; }; sleep 2; done
      if [ "$ok" != 1 ] || ! expect 401 "$p"; then
        compose "$p" logs --tail 30 || true
        down_all
        die "$p did not pass the key check; all instances removed"
      fi
      say "up    $p (401 without key, 200 with key)"
    done
    stop_watchdog
    nohup "$HERE/stage.sh" watch >>"$ROOT/watchdog.log" 2>&1 &
    echo $! > "$PIDFILE"
    say "watchdog started (pid $!)" ;;
  watch)
    while true; do
      if paused; then
        for p in $(profiles); do running "$p" && { echo "$(date -u +%FT%TZ) paused: stopping $p"; compose "$p" stop || echo "stop failed for $p"; }; done
      fi
      sleep 10
    done ;;
  status)
    for p in $(profiles); do
      if running "$p"; then s=running; else s=stopped; fi
      say "$p $BIND_IP:$((PORT_BASE + $(slot_of "$p"))) $s"
    done ;;
  down) [ "$APPLY" = 1 ] && stop_watchdog; down_all ;;
  rollback)
    [ "$APPLY" = 1 ] && stop_watchdog
    down_all
    if [ "$REMOVE_NET" = 1 ]; then
      if [ "$APPLY" = 1 ]; then
        pre=(); [ "$(id -u)" = 0 ] || pre=(sudo)
        "${pre[@]}" "$HERE/net-rules.sh" remove
      else say "DRY: would remove the firewall chains"; fi
    fi
    say "DaServer (by hand): set NOEVIA_HERMES_GATEWAY=0 and recreate cowork-web; revoke app keys if one leaked."
    say "Instance data under $ROOT is left in place. The existing Noevia chat path is not involved." ;;
  *) die "usage: stage.sh preflight|up|status|down|rollback|watch" ;;
esac
