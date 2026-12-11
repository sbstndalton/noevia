#!/usr/bin/env bash
# Release start/stop for the CLI runner profile (run as root on the host, from the Compose project directory).
#
#   release-hooks.sh start   unlock and mount the homes (cli-homes.sh open), then start cli-runner
#   release-hooks.sh stop    stop cli-runner, then unmount and lock the homes (cli-homes.sh close)
#
# A web release never needs either: it recreates web only, and the homes stay mounted and untouched. Neither step
# deletes, recreates or chowns anything (check-cli-homes.sh scan passes on this file).
# CLI_RUNNER_COMPOSE: the Compose command (default: docker compose -f compose.yaml -f compose.cli-runner.yaml).
set -euo pipefail
here=$(cd -- "$(dirname -- "$0")" && pwd)
read -r -a compose <<<"${CLI_RUNNER_COMPOSE:-docker compose -f compose.yaml -f compose.cli-runner.yaml}"
case "${1:-}" in
  start)
    bash "$here/cli-homes.sh" open
    "${compose[@]}" --profile cli-runner up -d --no-deps cli-runner
    ;;
  stop)
    "${compose[@]}" --profile cli-runner stop cli-runner
    bash "$here/cli-homes.sh" close
    ;;
  *) echo "usage: release-hooks.sh start|stop" >&2; exit 2 ;;
esac
