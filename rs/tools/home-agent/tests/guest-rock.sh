#!/usr/bin/env bash
# Runs INSIDE the throwaway VM as root (see rock-in-guest.sh), x86 or arm64. The VM plays the board; it needs the
# harness already fetched (/opt/hermes, uv's cache) and, for the NPU and embedder steps, the pinned files in
# /root/pins (llama.cpp git folder, the two NPU libraries, the embedding weights). A second network namespace
# plays everything else: the router host (WireGuard, the edge gate and a fake model router), the home's
# addresses, and the "internet". Nothing here is real data and no real model is called.
set -uo pipefail
SRC=/root/rock-src
T=/root/rock-test
fails=0
check() { # check "what" command...
  local what=$1; shift
  if "$@" >/dev/null 2>&1; then echo "PASS  $what"; else echo "FAIL  $what"; fails=$((fails + 1)); fi
}
rm -rf "$T"; mkdir -p "$T"

echo "== prepare the stand-in board"
systemctl disable --now ha-hermes ha-browser >/dev/null 2>&1
rm -rf /etc/systemd/system/ha-hermes.service /etc/systemd/system/ha-browser.service
mv /root/.hermes "$T/vm-hermes-home" 2>/dev/null
DEBIAN_FRONTEND=noninteractive apt-get update -q >/dev/null
DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends nftables sudo wireguard-tools systemd-resolved >/dev/null ||
  { echo "FAIL  packages"; exit 1; }
modprobe wireguard

WAN=45.45.45.45
HOMES="10.69.0.133 10.69.0.130 10.69.0.1 10.70.0.1 100.78.231.4 192.168.1.1 1.1.1.1 8.8.8.8 9.9.9.9 $WAN"
ip netns add far
ip link add ha0 type veth peer name ha1 netns far
ip addr add 198.19.255.1/30 dev ha0
ip link set ha0 up
ip netns exec far ip addr add 198.19.255.2/30 dev ha1
ip netns exec far ip link set ha1 up
ip netns exec far ip link set lo up
ip netns exec far ip route add default via 198.19.255.1
for a in $HOMES; do
  ip netns exec far ip addr add "$a/32" dev lo
  ip route replace "$a/32" via 198.19.255.2 dev ha0
done

umask 077
wg genkey > "$T/board.wg"; wg genkey > "$T/host.wg"
ip link add wg-ha type wireguard
ip link add wg-far type wireguard
ip link set wg-far netns far
ip netns exec far ip link set wg-far name wg-ha
wg set wg-ha private-key "$T/board.wg" peer "$(wg pubkey < "$T/host.wg")" allowed-ips 10.77.0.1/32 endpoint 198.19.255.2:51820
# The far end was made in this namespace, so its UDP socket would stay here: remake it inside.
ip netns exec far ip link del wg-ha
ip netns exec far ip link add wg-ha type wireguard
ip netns exec far wg set wg-ha private-key "$T/host.wg" listen-port 51820 peer "$(wg pubkey < "$T/board.wg")" allowed-ips 10.77.0.2/32
ip netns exec far ip addr add 10.77.0.1/32 dev wg-ha
ip netns exec far ip link set wg-ha up
ip netns exec far ip route add 10.77.0.2/32 dev wg-ha
ip addr add 10.77.0.2/32 dev wg-ha
ip link set wg-ha up
ip route add 10.77.0.1/32 dev wg-ha

BOARD_KEY=$(openssl rand -hex 32); ROUTER_KEY=$(openssl rand -hex 32)
mkdir -p /etc/home-agent "$T/edge/control"
printf '%s\n' "$BOARD_KEY" > /etc/home-agent/gate.key
chmod 600 /etc/home-agent/gate.key
umask 022

cat > "$T/fake.py" <<'PY'
"""Fake model router (checks the router key) and fake everything-else (answers any request)."""
import http.server, json, os, sys, threading
ANSWER = "ready"
class H(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def send(self, status, body, kind="application/json"):
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(body)
        self.close_connection = True
    def router(self):
        return self.server.server_port == 18000 and self.server.server_address[0] == "127.0.0.1"
    def do_GET(self):
        if self.path == "/trace":
            return self.send(200, b"ip=%s\n" % os.environ["WAN"].encode())
        if self.router() and self.headers.get("Authorization") != "Bearer " + os.environ["ROUTER_KEY"]:
            return self.send(401, b"{}")
        if self.path.startswith("/slots"):
            return self.send(200, b'[{"is_processing": false}]')
        self.send(200, json.dumps({"data": [{"id": "fake-model", "status": {"value": "loaded"},
                                             "meta": {"n_ctx": 131072}}]}).encode())
    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        if self.router() and self.headers.get("Authorization") != "Bearer " + os.environ["ROUTER_KEY"]:
            return self.send(401, b"{}")
        asked = json.loads(body or b"{}")
        usage = {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
        base = {"id": "x", "created": 0, "model": "fake-model"}
        if not asked.get("stream"):
            return self.send(200, json.dumps({**base, "object": "chat.completion", "usage": usage, "choices": [
                {"index": 0, "finish_reason": "stop", "message": {"role": "assistant", "content": ANSWER}}]}).encode())
        out = b""
        for choice in ({"index": 0, "delta": {"role": "assistant", "content": ANSWER}, "finish_reason": None},
                       {"index": 0, "delta": {}, "finish_reason": "stop"}):
            out += b"data: " + json.dumps({**base, "object": "chat.completion.chunk", "choices": [choice]}).encode() + b"\n\n"
        out += b"data: " + json.dumps({**base, "object": "chat.completion.chunk", "choices": [], "usage": usage}).encode()
        self.send(200, out + b"\n\ndata: [DONE]\n\n", "text/event-stream")
    def log_message(self, *a):
        pass
for where in sys.argv[1:]:
    host, port = where.rsplit(":", 1)
    server = http.server.ThreadingHTTPServer((host, int(port)), H)
    threading.Thread(target=server.serve_forever).start()
PY
PORTS="22 80 443 853 53 11435 18000 18081"
listeners="127.0.0.1:18000"
for a in $HOMES 198.19.255.2; do for p in $PORTS; do listeners="$listeners $a:$p"; done; done
listeners="$listeners 10.77.0.1:22 10.77.0.1:18000"
ip netns exec far env WAN=$WAN ROUTER_KEY=$ROUTER_KEY python3 "$T/fake.py" $listeners > "$T/fake.log" 2>&1 &

echo "== the router host: the edge gate and its walls, from install-gate.sh"
generate() { # generate DIR command... : the files a dry run would write
  local dir=$1; shift; mkdir -p "$dir"
  HA_SHOW_FILES=1 "$@" | awk -v d="$dir" '/^\+ write /{n=split($3,a,"/"); out=d"/"a[n]; printf "" > out; next}
      /^    \| /{if (out) print substr($0,7) >> out; next} {out=""}'
}
generate "$T/edge" "$SRC/root/install-gate.sh" --listen 10.77.0.1:18098 --board 10.77.0.2 install
id ha-edge-gate >/dev/null 2>&1 || useradd --system --user-group --no-create-home --shell /usr/sbin/nologin ha-edge-gate
sed -i "s|ip daddr 10.69.0.133 tcp dport 18000|ip daddr 127.0.0.1 tcp dport 18000|" "$T/edge/walls.nft"
check "edge firewall loads" ip netns exec far nft -f "$T/edge/walls.nft"
install -d -m 755 /usr/local/lib/home-agent-edge && cp -r "$SRC/walls" "$SRC/host" /usr/local/lib/home-agent-edge/
chmod -R a+rX /usr/local/lib/home-agent-edge
chmod 755 /root "$T" "$T/edge" "$T/edge/control"
install -m 640 -g ha-edge-gate /dev/null "$T/edge/client.key"; echo "$BOARD_KEY" > "$T/edge/client.key"
install -m 640 -g ha-edge-gate /dev/null "$T/edge/router.key"; echo "$ROUTER_KEY" > "$T/edge/router.key"
EDGE_ENV="HA_CONTROL=$T/edge/control HA_PAUSE_FLAGS=$T/edge/ENGINE-WINDOW HA_VM_ACTIVE=false HA_WATCH_SECONDS=3"
env $EDGE_ENV /usr/local/lib/home-agent-edge/host/yield-watch.sh > "$T/watch.log" 2>&1 &
ip netns exec far runuser -u ha-edge-gate -- env GATE_LISTEN=10.77.0.1:18098 GATE_UPSTREAM=http://127.0.0.1:18000 \
  GATE_CLIENT_KEY_FILE="$T/edge/client.key" GATE_UPSTREAM_KEY_FILE="$T/edge/router.key" \
  GATE_PAUSE_FILES="$T/edge/control/PAUSED-window" GATE_HEARTBEAT_FILE="$T/edge/control/watch-alive" \
  python3 /usr/local/lib/home-agent-edge/walls/model-gate.py > "$T/gate.log" 2>&1 &
sleep 5

echo "== positive control: before the board's walls, every stand-in answers"
open_as_root() { timeout 5 bash -c '</dev/tcp/"$0"/"$1"' "$1" "$2"; }
for a in 10.69.0.133:18000 10.69.0.130:443 10.69.0.1:80 192.168.1.1:80 $WAN:443 1.1.1.1:443; do
  check "root -> $a open" open_as_root "${a%:*}" "${a##*:}"
done
ask() { curl -s -m 30 --noproxy '*' -o "$T/answer" -w '%{http_code}' "$@"; }
status() { local want=$1; shift; [ "$(ask "$@")" = "$want" ]; }
G=http://10.77.0.1:18098
check "gate through the tunnel: no key is 401" status 401 $G/v1/models
check "gate through the tunnel: wrong key is 401" status 401 -H "Authorization: Bearer $ROUTER_KEY" $G/v1/models
check "gate through the tunnel: the board's key is 200" status 200 -H "Authorization: Bearer $BOARD_KEY" $G/v1/models
check "gate: loading a model is refused" status 403 -H "Authorization: Bearer $BOARD_KEY" -d '{}' $G/models/load
check "tunnel: the router host's ssh is closed" bash -c '! timeout 5 bash -c "</dev/tcp/10.77.0.1/22"'
check "tunnel: the router itself is closed" bash -c '! timeout 5 bash -c "</dev/tcp/10.77.0.1/18000"'

echo "== rock5b/provision.sh --apply (arch, disk, serial port and WAN source changed for the stand-in)"
ARCH=$(uname -m)
SERIAL=/dev/ttyS0; [ "$ARCH" = x86_64 ] || SERIAL=/dev/ttyAMA0
cat > "$T/site.conf" <<SITE
HA_ARCH=$ARCH
HA_SYSTEM_DISK=any
HA_TLS_PROBE_FRONT=none
HA_AGENT_SUBNET=198.19.255.0/30
HA_AGENT_GATEWAY=198.19.255.2
HA_REFEREE_IP=192.168.1.1
HA_OWNER_IP=10.69.0.1
HA_PLUG_IP=10.69.0.130
HA_GATE_IP=10.77.0.1
HA_WG_ENDPOINT=198.19.255.2:51820
HA_WG_ADDR=10.77.0.2
HA_SERIAL_LOG=$SERIAL
HA_WAN_SOURCES=http://9.9.9.9/trace
SITE
ssh-keygen -q -t ed25519 -N '' -C test-referee -f "$T/referee"
cp "$T/referee.pub" /etc/home-agent/referee.pub
sed -i 's|^HA_WALL_TARGETS="|HA_WALL_TARGETS="192.168.1.1:80 |' "$SRC/conf/rock5b.conf"
# The stand-in internet has no package index, so uv works from the copy of packages the test VM already fetched.
rm -rf /var/tmp/uv-cache; cp -a /root/.cache/uv /var/tmp/uv-cache; chmod -R a+rwX /var/tmp/uv-cache
export UV_CACHE_DIR=/var/tmp/uv-cache UV_OFFLINE=1
ssh-keygen -q -t ed25519 -N '' -C test-owner -f "$T/owner"
# The owner login ends root's ssh, which is how this test machine is reached: put it back at the end.
trap 'rm -f /etc/ssh/sshd_config.d/10-home-agent.conf; systemctl reload ssh' EXIT
userdel -r owner >/dev/null 2>&1
base() { "$SRC/rock5b/provision.sh" --apply --site "$T/site.conf" --owner owner --owner-key "$T/owner.pub" base > "$T/base.log" 2>&1; }
check "first run stops until the owner has a password" bash -c "$(declare -f base); SRC=$SRC T=$T; ! base && grep -q 'has no password' $T/base.log"
check "and has not touched ssh yet" test ! -e /etc/ssh/sshd_config.d/10-home-agent.conf
echo "owner:$(openssl rand -hex 16)" | chpasswd
check "base step finished" base
check "base step a second time" base
check "ssh: keys only, no root" bash -c 'out=$(sshd -T); grep -qx "passwordauthentication no" <<<"$out" && grep -qx "permitrootlogin no" <<<"$out"'
login() { ssh -i "$T/$1" -o IdentitiesOnly=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
  -o LogLevel=ERROR -o BatchMode=yes "$2@127.0.0.1" true; }
check "the owner's key logs in" login owner owner
check "root cannot log in, even with a key it holds" bash -c "$(declare -f login); T=$T; cat $T/owner.pub >> /root/.ssh/authorized_keys; ! login owner root"
sed -i '/ test-owner$/d' /root/.ssh/authorized_keys
check "root's password is locked" bash -c '[ "$(passwd -S root | awk "{print \$2}")" = L ]'
check "the owner's sudo asks for the password" bash -c '! runuser -u owner -- sudo -n true'
check "security updates are on" grep -q 'Unattended-Upgrade "1"' /etc/apt/apt.conf.d/20auto-upgrades
# The owner's session from a home address, still printing while the walls load for the first time (this is how
# the install is run). It must carry on afterwards.
ip netns exec far ssh -i "$T/owner" -o IdentitiesOnly=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
  -o LogLevel=ERROR -o BatchMode=yes owner@198.19.255.1 'while sleep 1; do echo tick; done' > "$T/ticks" 2>&1 &
for _ in $(seq 1 60); do [ -s "$T/ticks" ] && break; sleep 1; done
check "an owner session from a home address is open" grep -qx tick "$T/ticks"
mv "$SRC/loop" "$T/loop" # the exam never goes to a board
"$SRC/rock5b/provision.sh" --apply --site "$T/site.conf" install > "$T/install.log" 2>&1
rc=$?
grep -E '^(==|FAIL|RESULT|refused|STOPPED|provisioned)|rror' "$T/install.log" | grep -v '^W:' | head -60
echo "$(grep -c '^PASS' "$T/install.log") wall checks passed inside the install"
check "install finished" test "$rc" = 0
n=$(grep -c tick "$T/ticks"); sleep 20
check "the owner's session survived the walls loading" test "$(grep -c tick "$T/ticks")" -gt $((n + 5))
[ "$rc" = 0 ] || { grep -E '^FAIL' "$T/install.log"; kill $(jobs -p) 2>/dev/null; echo "BOARD RESULT FAIL (install)"; exit 1; }
check "the exam is not on the board" test ! -e /usr/local/lib/home-agent/loop
check "the router key is not on the board" bash -c "! grep -rqF '$ROUTER_KEY' /etc /usr/local/lib/home-agent /home /var/lib/home-agent"
check "the gate key is not in the harness history" bash -c "! runuser -u hermes -- git -C /home/hermes/.hermes log -p | grep -qF '$BOARD_KEY'"
check "installed and OFF" bash -c '! systemctl is-active -q ha-hermes'
check "the gate key is nowhere in the agent's folders" bash -c "! grep -rqF '$BOARD_KEY' /home/hermes /opt/hermes /etc/environment /etc/systemd"
check "outside logins are never adopted" grep -q 'adopt_external_logins: false' /home/hermes/.hermes/config.yaml
check "a model that is not loaded: 409" status 409 -H "Authorization: Bearer $BOARD_KEY" \
  -d '{"model":"another-model","messages":[{"role":"user","content":"x"}]}' $G/v1/chat/completions

echo "== switch-on"
# This machine is not on an Agent network (it has its management card), so switch-on must refuse here...
check "switch-on refuses without the router check" bash -c "! '$SRC/root/install.sh' --apply --profile rock5b --site '$T/site.conf' switch-on > '$T/on.log' 2>&1 && grep -q 'Agent network' '$T/on.log'"
check "and the agent stays off, without sudo" bash -c '! systemctl is-active -q ha-hermes && [ ! -e /etc/sudoers.d/home-agent-agent ]'
# ...and what it would do next is done by hand, to try the rest.
generate "$T/on" "$SRC/root/install-bare.sh" --site "$T/site.conf" switch-on
install -m 440 "$T/on/home-agent-agent" /etc/sudoers.d/home-agent-agent
systemctl enable --now ha-browser ha-hermes
KEY=$(cat /var/lib/home-agent/keys/api.key)
for _ in $(seq 1 120); do [ "$(ask -H "Authorization: Bearer $KEY" http://127.0.0.1:8642/v1/models)" = 200 ] && break; sleep 5; done
# By the service's own process: a pattern search would also find the check itself.
PID=$(systemctl show -p MainPID --value ha-hermes)
check "Hermes runs as an ordinary user" bash -c "[ '$PID' -gt 1 ] && [ \"\$(ps -o user= -p '$PID')\" = hermes ]"
check "browser runs as its own user" pgrep -u browser -f chromium
check "Hermes got the gate key from its credential" bash -c "tr '\0' '\n' < /proc/$PID/environ | grep -qxF 'HA_GATE_KEY=$BOARD_KEY'"
check "API: no key is 401" status 401 http://127.0.0.1:8642/v1/models
check "API listens on loopback only" bash -c '[ "$(ss -ltnH "sport = :8642" | awk "{print \$4}")" = 127.0.0.1:8642 ]'
check "no IPv6" bash -c '[ -z "$(ip -6 addr show scope global)" ]'

echo "== the referee, over ssh through its door"
chmod 600 "$T/referee"
door() { ssh -i "$T/referee" -o IdentitiesOnly=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
  -o LogLevel=ERROR -o BatchMode=yes ha-referee@127.0.0.1 "$@"; }
check "referee: paused is 'no'" test "$(door paused </dev/null)" = no
check "referee: commands run as the agent's user, not root" test "$(echo 'id -un' | door exec)" = hermes
echo '{"model":"hermes-agent","messages":[{"role":"user","content":"Reply with exactly the word: ready"}]}' |
  door ask > "$T/asked.json" 2>"$T/asked.err"
check "one agent turn: referee -> Hermes -> tunnel -> gate -> fake model" \
  python3 -c 'import json,sys; assert "ready" in json.load(open(sys.argv[1]))["choices"][0]["message"]["content"]' "$T/asked.json"
check "the gate logged the chat" grep -q '"path": "/v1/chat/completions"' "$T/gate.log"
check "the gate's log holds no text and no key" bash -c "! grep -qF -e 'exactly the word' -e '$BOARD_KEY' -e '$ROUTER_KEY' $T/gate.log"
for bad in id "snapshot list" "exec; id" 'paused $(id)' "stop now"; do
  check "referee refused: '$bad'" bash -c "$(declare -f door); T=$T; ! door \"\$1\" </dev/null" - "$bad"
done

echo "== an engine window on the router host"
: > "$T/edge/ENGINE-WINDOW"; sleep 8
check "window open: the gate answers 503" status 503 -H "Authorization: Bearer $BOARD_KEY" $G/health
rm "$T/edge/ENGINE-WINDOW"; sleep 8
check "window closed: 200 again" status 200 -H "Authorization: Bearer $BOARD_KEY" $G/health

PINS=/root/pins
EMBED_GGUF=$(ls "$PINS"/*.gguf 2>/dev/null | head -1)  # whichever weights were copied in; provision checks the sha256
if [ "$ARCH" = aarch64 ] && [ -n "$EMBED_GGUF" ]; then
  echo "== NPU runtime and Diary embedder (the real weights, on the CPU, synthetic sentences)"
  kit() { "$SRC/rock5b/provision.sh" --apply --site "$T/site.conf" --fetch-cache "$PINS" "$@"; }
  check "npu step" kit --with-npu npu
  check "NPU libraries in place and loadable" bash -c 'ldconfig -p | grep -q librknnrt.so && ldconfig -p | grep -q librkllmrt.so'
  start=$(date +%s)
  kit --with-embedder "$EMBED_GGUF" embedder > "$T/embedder.log" 2>&1
  check "embedder step (llama.cpp built from the pinned commit)" test $? = 0
  echo "build took $(( $(date +%s) - start ))s"; tail -3 "$T/embedder.log"
  check "left OFF" bash -c '! systemctl is-active -q ha-embed && ! systemctl is-enabled -q ha-embed'
  systemctl start ha-embed
  EMBED=http://10.77.0.2:18082
  # The install put the board's proxy settings in the environment; the router host has none of its own.
  far() { ip netns exec far env -u http_proxy -u https_proxy -u HTTP_PROXY -u HTTPS_PROXY "$@"; }
  KEY_E=$(cat /etc/home-agent/embed.key)
  for _ in $(seq 1 120); do far curl -fs -m 10 -o /dev/null $EMBED/health && break; sleep 5; done
  check "embedder runs as its own user" bash -c '[ "$(ps -o user= -p "$(systemctl show -p MainPID --value ha-embed)")" = ha-embed ]'
  embed() { far curl -s -m 600 -o "$T/vec" -w '%{http_code}' "$@" -H 'Content-Type: application/json' \
    -d '{"input":"synthetic-marker-8842 a note about a blue bicycle"}' $EMBED/v1/embeddings; }
  check "router host without the key: 401" test "$(embed)" = 401
  check "router host with the key: a vector" bash -c "$(declare -f far embed); T=$T EMBED=$EMBED; [ \"\$(embed -H 'Authorization: Bearer $KEY_E')\" = 200 ]"
  check "768 numbers" python3 -c 'import json,sys; assert len(json.load(open(sys.argv[1]))["data"][0]["embedding"]) == 768' "$T/vec"
  check "slots are switched off (501)" test "$(far curl -s -m 30 -o /dev/null -w '%{http_code}' -H "Authorization: Bearer $KEY_E" $EMBED/slots)" = 501
  check "the sentence is not in any log or file" bash -c "! journalctl -u ha-embed --no-pager | grep -q synthetic-marker && ! grep -rqs synthetic-marker /var/log /var/lib/home-agent-embed /var/tmp /tmp/systemd-private-*"
  check "embedder cannot call out" bash -c '! runuser -u ha-embed -- timeout 5 bash -c "</dev/tcp/10.77.0.1/18098"'
  check "no swap for it" bash -c '[ "$(systemctl show -p MemorySwapMax --value ha-embed)" = 0 ]'
  printf '%s\n' "$KEY_E" > "$T/embed.key"
  check "embed-parity.py against the running embedder says SAME" far python3 "$SRC/rock5b/embed-parity.py" \
    --a $EMBED --b $EMBED --key-a-file "$T/embed.key" --key-b-file "$T/embed.key" --count 3
  systemctl stop ha-embed
fi

echo "== the agent's walls and its sudo"
as_hermes() { runuser -u hermes -- "$@"; }
check "hermes reaches the gate through the tunnel, five times running" runuser -u hermes -- bash -c \
  'for i in 1 2 3 4 5; do timeout 10 bash -c "</dev/tcp/10.77.0.1/18098" || exit 1; done'
check "hermes cannot reach the home" bash -c '! runuser -u hermes -- timeout 5 bash -c "</dev/tcp/10.69.0.130/443"'
check "hermes cannot reach the internet around the proxy" bash -c '! runuser -u hermes -- timeout 5 bash -c "</dev/tcp/1.1.1.1/443"'
check "sudo works and is logged" as_hermes sudo -n /usr/bin/true wire-proof
as_hermes sudo -n /bin/bash -c '/usr/bin/true subcommand-proof; :' >/dev/null 2>&1
cp /etc/sudoers.d/home-agent-agent "$T/sudoers.keep"
sed 's|logfile="[^"]*"|logfile="/nonexistent/wire"|' "$T/sudoers.keep" > /etc/sudoers.d/home-agent-agent
check "no wire, no sudo" bash -c '! runuser -u hermes -- sudo -n /usr/bin/true'
cat "$T/sudoers.keep" > /etc/sudoers.d/home-agent-agent
echo "-- the accepted risk, shown on purpose: with sudo the agent can remove the board's walls"
as_hermes sudo -n /usr/sbin/nft delete table inet home_agent >/dev/null 2>&1
check "walls gone: hermes now reaches the home (only the router would stop this)" \
  runuser -u hermes -- timeout 5 bash -c '</dev/tcp/10.69.0.130/443'

echo "== host/net-isolation-test.sh: first with no router rules, then with a stand-in for them"
cp "$SRC/host/net-isolation-test.sh" /usr/local/lib/home-agent/host/
systemctl stop ha-hermes ha-browser # the test refuses while the agent runs
HA_ENV=/etc/home-agent/home-agent.env /usr/local/lib/home-agent/host/net-isolation-test.sh > "$T/iso-open.txt" 2>&1
check "without router rules the test FAILS" grep -q '^RESULT FAIL' "$T/iso-open.txt"
ip netns exec far nft -f - <<'NFT'
table inet stand_in_router {
  chain input {
    type filter hook input priority 0; policy accept;
    iifname "ha1" udp dport 51820 accept
    iifname "ha1" ip daddr 9.9.9.9 tcp dport 853 accept
    iifname "ha1" ip daddr { 10.0.0.0/8, 100.64.0.0/10, 172.16.0.0/12, 192.168.0.0/16, 198.18.0.0/15, 45.45.45.45 } drop
    iifname "ha1" meta l4proto { tcp, udp } th dport { 53, 853 } drop
    iifname "ha1" ip daddr 1.1.1.1 tcp dport { 80, 443 } accept
    iifname "ha1" drop
  }
}
NFT
HA_ENV=/etc/home-agent/home-agent.env /usr/local/lib/home-agent/host/net-isolation-test.sh > "$T/iso-closed.txt" 2>&1
grep -E '^(FAIL|RESULT)' "$T/iso-closed.txt"
echo "$(grep -c '^PASS' "$T/iso-closed.txt") isolation checks passed"
check "with the router rules and the edge walls only the Agent-network line fails (this VM has a management card)" \
  bash -c "grep -q '^PASS  model gate' '$T/iso-closed.txt' && [ \"\$(grep -c '^FAIL' '$T/iso-closed.txt')\" = 1 ] && grep -q 'Agent network' '$T/iso-closed.txt'"
check "and no PASS record is left" test ! -e /var/lib/home-agent/control/router-pass

echo "== rollback"
"$SRC/root/install-bare.sh" --apply --site "$T/site.conf" rollback > "$T/rollback.log" 2>&1
check "rollback finished" test $? = 0
check "the board's firewall stays" bash -c 'nft list table inet home_agent >/dev/null && systemctl is-enabled -q home-agent-walls'
check "sudo rules gone" test ! -e /etc/sudoers.d/home-agent-agent
check "the agent is stopped" bash -c '! systemctl is-active -q ha-hermes && ! pgrep -u hermes,browser'

kill $(jobs -p) 2>/dev/null
echo "BOARD RESULT $([ "$fails" = 0 ] && echo PASS || echo "FAIL ($fails)")"
[ "$fails" = 0 ]
