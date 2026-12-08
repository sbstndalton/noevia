#!/usr/bin/env bash
# On the agent board, for the referee on another machine. The referee's SSH key may run this and nothing else
# (forced command + one sudo rule). It can stop and start the agent, run commands as the agent's user, ask the
# agent, and read the proxy's decisions. It never gives the referee a root command. Keys stay on this side.
# What comes back is only a report: the agent is this board's administrator and could have altered it.
# usage: referee-door.sh "VERB [ARG...]"   (payloads on stdin)
set -euo pipefail
. "$(dirname "$(readlink -f "$0")")/lib.sh"
AGENT=${HA_AGENT_USER:-hermes}
[ $# = 1 ] || { echo "refused" >&2; exit 2; }
words='^[A-Za-z0-9 ._-]{1,80}$'
[[ $1 =~ $words ]] || { echo "refused" >&2; exit 2; }
read -r verb a extra <<<"$1"
[ -z "${extra:-}" ] || { echo "refused" >&2; exit 2; }
case "$verb ${a:-}" in
  "stop ") systemctl stop ha-hermes ha-browser ;;
  "start ") systemctl start ha-browser ha-hermes ;;
  "exec ") head -c 400000 | runuser -u "$AGENT" -- bash -s ;;
  "ask ") head -c 400000 | curl -sS -m 1800 --noproxy '*' -H 'Content-Type: application/json' \
      -H @<(printf 'Authorization: Bearer %s' "$(cat "$HA_KEYS/api.key")") --data-binary @- \
      "http://127.0.0.1:$HA_API_PORT/v1/chat/completions" | head -c 4000000 ;;
  "paused ") if systemctl is-active -q ha-hermes; then echo no; else echo yes; fi ;;
  "disk-free ") df --output=pcent / | tail -1 | tr -dc 0-9; echo ;;
  egress\ *) [[ $a =~ ^[0-9]{1,12}$ ]] || { echo "refused" >&2; exit 2; }
    journalctl -u home-agent-proxy --since "@$a" -o cat --no-pager | grep ' egress ' | tail -n 5000 ;;
  *) echo "refused: unknown verb" >&2; exit 2 ;;
esac
