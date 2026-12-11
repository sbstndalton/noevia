#!/bin/sh
# Started by ha-hermes.service. The model gate key arrives as a systemd credential and lives only in this
# process's environment; config.yaml names it as ${HA_GATE_KEY}.
set -eu
HA_GATE_KEY=$(cat "${CREDENTIALS_DIRECTORY:?not started by its service}/gate.key")
export HA_GATE_KEY
exec /opt/hermes/.venv/bin/hermes gateway
