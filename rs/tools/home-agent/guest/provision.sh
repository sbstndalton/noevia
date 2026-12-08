#!/usr/bin/env bash
# Run as root on the agent's machine once its internet door is open: Chromium, uv, the pinned Hermes and the two
# services. Safe to run again. Keys arrive on stdin: the agent API key, then (bare metal) the model gate key.
#   in the VM:   no settings; Hermes is root, the machine is its own
#   bare metal:  HA_AGENT_USER, HA_PROXY_URL, HA_GATE_URL, HA_API_BIND=127.0.0.1  (set by root/install-bare.sh)
set -euo pipefail
AGENT_USER=${HA_AGENT_USER:-root}
PROXY=${HA_PROXY_URL:-http://10.0.2.100:3128}
GATE=${HA_GATE_URL:-http://10.0.2.100:8000}
API_BIND=${HA_API_BIND:-0.0.0.0}
API_PORT=${HA_API_PORT:-8642}
GATE_HOST=${GATE#*://}; GATE_HOST=${GATE_HOST%%[:/]*}
HERMES_COMMIT=a6d60eda2aa6d0bf59189a79647ca8e35600a141   # v0.23.6, the commit measured on this host
UV_VERSION=0.13.1
HERE=$(cd "$(dirname "$0")" && pwd)
read -r API_KEY
[[ $API_KEY =~ ^[0-9a-f]{64}$ ]] || { echo "no API key on stdin" >&2; exit 1; }
GATE_KEY=
if [ "$AGENT_USER" != root ]; then
  read -r GATE_KEY
  [[ $GATE_KEY =~ ^[A-Za-z0-9]{32,128}$ ]] || { echo "no model gate key on stdin" >&2; exit 1; }
fi
AGENT_HOME=$(getent passwd "$AGENT_USER" | cut -d: -f6)
[ -n "$AGENT_HOME" ] || { echo "no user $AGENT_USER" >&2; exit 1; }
as_agent() { if [ "$AGENT_USER" = root ]; then "$@"; else runuser -u "$AGENT_USER" -- "$@"; fi; }
ask_gate() { # ask_gate PATH  (the key goes in a file descriptor, never on a command line)
  if [ -n "$GATE_KEY" ]; then curl -fsS --noproxy '*' -H @<(printf 'Authorization: Bearer %s' "$GATE_KEY") "$GATE$1"
  else curl -fsS --noproxy '*' "$GATE$1"; fi
}

export HTTP_PROXY=$PROXY HTTPS_PROXY=$PROXY http_proxy=$PROXY https_proxy=$PROXY
export NO_PROXY=127.0.0.1,localhost,$GATE_HOST no_proxy=127.0.0.1,localhost,$GATE_HOST
export DEBIAN_FRONTEND=noninteractive

# The proxy forwards one plain request per connection, so apt must not pipeline.
printf 'Acquire::http::Proxy "%s";\nAcquire::https::Proxy "%s";\nAcquire::http::Pipeline-Depth "0";\n' "$PROXY" "$PROXY" > /etc/apt/apt.conf.d/90home-agent-proxy
cat > /etc/environment <<ENV
HTTP_PROXY=$PROXY
HTTPS_PROXY=$PROXY
http_proxy=$PROXY
https_proxy=$PROXY
NO_PROXY=$NO_PROXY
no_proxy=$NO_PROXY
ENV

echo "== packages"
apt-get update -q
apt-get install -y -q --no-install-recommends chromium git curl ca-certificates ripgrep xz-utils fonts-liberation >/dev/null

echo "== browser policy"
# Stops the browser's own background calls (sign-in, component and variation updates) and encrypted ClientHello,
# which the proxy refuses because it hides the server name.
install -d -m 755 /etc/chromium/policies/managed
install -m 644 "$HERE/chromium-policy.json" /etc/chromium/policies/managed/home-agent.json

echo "== uv $UV_VERSION"
case $(uname -m) in
  x86_64) UV_ARCH=x86_64; UV_SHA256=eadd9d27c134ab5ac1ffd4473b97a741407f3ea238288f03121fc4deddf90220 ;;
  aarch64) UV_ARCH=aarch64; UV_SHA256=9041c73c99fdc5892cf128140beb354eca9231d502068cc36e6cb53a8e59ad14 ;;
  *) echo "unsupported architecture $(uname -m)" >&2; exit 1 ;;
esac
if ! /usr/local/bin/uv --version 2>/dev/null | grep -q "$UV_VERSION"; then
  tmp=$(mktemp -d)
  name=uv-$UV_ARCH-unknown-linux-gnu
  curl -fsSL -o "$tmp/$name.tar.gz" "https://github.com/astral-sh/uv/releases/download/$UV_VERSION/$name.tar.gz"
  echo "$UV_SHA256  $tmp/$name.tar.gz" | sha256sum -c - >/dev/null
  tar -xzf "$tmp/$name.tar.gz" -C "$tmp"
  install -m 755 "$tmp/$name/uv" /usr/local/bin/uv
  rm -rf "$tmp"
fi

echo "== Hermes ${HERMES_COMMIT:0:8}"
if [ ! -d /opt/hermes/.git ]; then
  git init -q /opt/hermes
  git -C /opt/hermes remote add origin https://github.com/NousResearch/hermes-agent
  git -C /opt/hermes fetch -q --depth 1 origin "$HERMES_COMMIT"
  git -C /opt/hermes checkout -q -b harness FETCH_HEAD
  [ "$(git -C /opt/hermes rev-parse HEAD)" = "$HERMES_COMMIT" ] || { echo "wrong commit" >&2; exit 1; }
fi
# The harness is the agent's own to change: its code and its Python belong to it.
mkdir -p /opt/python
[ "$AGENT_USER" = root ] || chown -R "$AGENT_USER:" /opt/hermes /opt/python
(cd /opt/hermes && as_agent env UV_PYTHON_INSTALL_DIR=/opt/python /usr/local/bin/uv sync -q --frozen --python 3.14 --no-dev --extra mcp --extra ddgs)

echo "== harness home"
MODEL=$(ask_gate /v1/models | python3 -c 'import json,sys; print(json.load(sys.stdin)["data"][0]["id"])')
CTX=$(ask_gate /v1/models | python3 -c 'import json,sys; print(json.load(sys.stdin)["data"][0]["context_length"])')
[[ $MODEL =~ ^[A-Za-z0-9._:/-]+$ && $CTX =~ ^[0-9]+$ ]] || { echo "no loaded model at the gate" >&2; exit 1; }
H=$AGENT_HOME/.hermes
as_agent mkdir -p "$H/skills" "$H/plugins" "$H/hooks" "$AGENT_HOME/workspace"
chmod 700 "$H"
if [ ! -f "$H/config.yaml" ] || [ ! -d "$H/.git" ]; then
  KEY_REF=no-key-required SOUL=$HERE/SOUL.md
  # Bare metal: the key is not written under the home at all; the service passes it in (rock5b/hermes-start.sh).
  [ -z "$GATE_KEY" ] || KEY_REF='${HA_GATE_KEY}' SOUL=$HERE/../rock5b/SOUL.md
  sed -e "s|@MODEL@|$MODEL|" -e "s|@CONTEXT_LENGTH@|$CTX|" -e "s|@BASE_URL@|$GATE/v1|" -e "s|@API_KEY@|$KEY_REF|" \
    "$HERE/config.yaml" | as_agent tee "$H/config.yaml" >/dev/null
  as_agent tee "$H/SOUL.md" < "$SOUL" >/dev/null
fi
printf 'API_SERVER_ENABLED=true\nAPI_SERVER_HOST=%s\nAPI_SERVER_PORT=%s\nAPI_SERVER_KEY=%s\n' "$API_BIND" "$API_PORT" "$API_KEY" |
  as_agent sh -c 'umask 077; cat > "$1"' - "$H/.env"
if [ ! -d "$H/.git" ]; then
  printf '*\n!.gitignore\n!config.yaml\n!SOUL.md\n!skills/\n!skills/**\n!plugins/\n!plugins/**\n!hooks/\n!hooks/**\n**/.install-*\n**/__pycache__/\n' | as_agent tee "$H/.gitignore" >/dev/null
  as_agent git -C "$H" init -q -b harness
  as_agent git -C "$H" config user.name home-agent
  as_agent git -C "$H" config user.email home-agent@localhost
  as_agent git -C "$H" add -A
  as_agent git -C "$H" commit -q -m "harness: first install"
fi
as_agent git config --global user.name home-agent
as_agent git config --global user.email home-agent@localhost

echo "== services"
id browser >/dev/null 2>&1 || useradd --system --create-home --shell /usr/sbin/nologin browser
# The browser is the same everywhere (its switches are what stop the background calls); only the proxy differs.
sed "s|http://10.0.2.100:3128|$PROXY|" "$HERE/ha-browser.service" > /etc/systemd/system/ha-browser.service
if [ "$AGENT_USER" = root ]; then
  install -m 644 "$HERE/ha-hermes.service" /etc/systemd/system/
else
  sed -e "s|@USER@|$AGENT_USER|g" -e "s|@HOME@|$AGENT_HOME|g" -e "s|@PROXY@|$PROXY|g" -e "s|@NO_PROXY@|$NO_PROXY|g" \
    -e "s|@MEM_MAX@|${HA_AGENT_MEM_MAX:-3G}|g" "$HERE/../rock5b/ha-hermes.service" > /etc/systemd/system/ha-hermes.service
  mkdir -p /etc/systemd/system/ha-browser.service.d
  printf '[Service]\nMemoryMax=%s\n' "${HA_BROWSER_MEM_MAX:-2G}" > /etc/systemd/system/ha-browser.service.d/memory.conf
  printf '[Unit]\nRequires=home-agent-walls.service home-agent-proxy.service\nAfter=home-agent-walls.service home-agent-proxy.service\n' \
    > /etc/systemd/system/ha-browser.service.d/walls.conf
fi
chmod 644 /etc/systemd/system/ha-browser.service /etc/systemd/system/ha-hermes.service
systemctl daemon-reload
systemctl enable -q ha-browser ha-hermes
systemctl restart ha-browser ha-hermes
# Hermes copies its bundled skills in on first start; record them too.
for _ in $(seq 1 180); do ss -ltn | grep -q ":$API_PORT " && break; sleep 2; done
as_agent git -C "$H" add -A
as_agent git -C "$H" diff --cached --quiet || as_agent git -C "$H" commit -q -m "harness: bundled skills and plugins"
echo "provisioned model=$MODEL context=$CTX"
