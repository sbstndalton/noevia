#!/usr/bin/env bash
# Runs INSIDE a throwaway home-agent VM as root (see root-parts-in-guest.sh). Loads the files the root install
# would write and tries them: per-user nftables rules, the WAN updater, the walls/gate/proxy/yield units under
# their hardening, the router key credential, the improve unit's qemu-img step, and
# host/walls-host-test.sh. Every home address (and the "WAN" address) is faked in a second network namespace.
set -uo pipefail
P=/root/rootparts
fails=0
check() { # check "what" command...
  local what=$1; shift
  if "$@" >/dev/null 2>&1; then echo "PASS  $what"; else echo "FAIL  $what"; fails=$((fails + 1)); fi
}
need=
command -v nft >/dev/null || need=nftables
command -v qemu-img >/dev/null || need="$need qemu-utils"
command -v nc >/dev/null || need="$need netcat-openbsd"
[ -z "$need" ] || { apt-get update -q >/dev/null && DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends $need >/dev/null; }

groupadd -f --system ha-door
for u in ha-vm ha-gate ha-proxy; do
  id "$u" >/dev/null 2>&1 || useradd --system --user-group --no-create-home --shell /usr/sbin/nologin "$u"
  usermod -aG ha-door "$u"
done
V=/var/lib/home-agent
mkdir -p /usr/local/lib/home-agent /etc/home-agent $V/control $V/keys $V/vm $V/receipts
cp -r "$P/walls" "$P/host" "$P/loop" /usr/local/lib/home-agent/
chmod -R a+rX,go-w /usr/local/lib/home-agent
cp "$P/units/walls.nft" "$P/units/home-agent.env" /etc/home-agent/
cp "$P"/units/*.service "$P"/units/*.timer /etc/systemd/system/
KEY=test-router-key-0123456789
(umask 077; echo $KEY > /etc/home-agent/router.key)
systemctl daemon-reload
set -a; . /etc/home-agent/home-agent.env; set +a

WAN=45.45.45.45
EXTRA="192.168.1.1:80 172.17.0.1:80 100.100.100.100:80 169.254.169.254:80 1.1.1.1:22"
FAKED="$HA_WALL_TARGETS $EXTRA 1.1.1.1:443 9.9.9.9:80 $WAN:80 $WAN:443"
ip netns add far
ip link add ha0 type veth peer name ha1 netns far
ip addr add 198.19.255.1/30 dev ha0
ip link set ha0 up
ip netns exec far ip addr add 198.19.255.2/30 dev ha1
ip netns exec far ip link set ha1 up
ip netns exec far ip link set lo up
ip netns exec far ip route add default via 198.19.255.1
ports=
for t in $FAKED; do
  ip netns exec far ip addr add "${t%:*}/32" dev lo 2>/dev/null
  ip route replace "${t%:*}/32" via 198.19.255.2 dev ha0
  ports="$ports ${t##*:}"
done
# The "local" router address must count as a faraway one here, so it is reached over the veth.
cat > "$P/fake.py" <<'PY'
import http.server, json, os, sys, threading
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        status = 200
        if self.path == "/trace":
            body = b"ip=%s\n" % os.environ["WAN"].encode()
        elif self.server.server_port == int(os.environ["ROUTER_PORT"]) and \
                self.headers.get("Authorization") != "Bearer " + os.environ["KEY"]:
            status, body = 401, b"{}"
        elif self.path.startswith("/slots"):
            body = b'[{"is_processing": false}]'
        else:
            body = json.dumps({"status": "ok", "data": [{"id": "fake-model", "status": {"value": "loaded"}}]}).encode()
        self.send_response(status)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def do_POST(self):
        self.rfile.read(int(self.headers["Content-Length"]))
        self.do_GET()
    def log_message(self, *a):
        pass
for port in sorted({int(p) for p in sys.argv[1:]}):
    server = http.server.ThreadingHTTPServer(("0.0.0.0", port), H)
    threading.Thread(target=server.serve_forever).start()
PY
ip netns exec far env WAN=$WAN KEY=$KEY ROUTER_PORT="$HA_ROUTER_PORT" python3 "$P/fake.py" $ports >/dev/null 2>&1 &
fake=$!
sleep 3

echo "== positive control: without the rules every fake address answers"
for t in $FAKED; do
  check "root -> $t open" timeout 5 bash -c "</dev/tcp/${t%:*}/${t##*:}"
done
check "ha-vm -> 10.69.0.130:22 open before the walls" runuser -u ha-vm -- timeout 5 bash -c '</dev/tcp/10.69.0.130/22'
check "ha-proxy -> the WAN address open before the walls" runuser -u ha-proxy -- timeout 5 bash -c "</dev/tcp/$WAN/443"

echo "== walls unit and WAN updater"
check "home-agent-walls starts (nft file parses)" systemctl start home-agent-walls
check "home-agent-wan runs under its hardening" systemctl restart home-agent-wan
check "WAN file written" grep -qx "$WAN" $V/control/wan-deny
check "WAN address is in the firewall set" bash -c "nft list set inet home_agent home_wan | grep -q $WAN"
check "ha-proxy -> the WAN address now blocked (443)" bash -c "! runuser -u ha-proxy -- timeout 5 bash -c '</dev/tcp/$WAN/443'"
check "ha-proxy -> the WAN address now blocked (80)" bash -c "! runuser -u ha-proxy -- timeout 5 bash -c '</dev/tcp/$WAN/80'"
check "ha-proxy -> a public address still open" runuser -u ha-proxy -- timeout 5 bash -c '</dev/tcp/1.1.1.1/443'

sed "s|^HA_WALL_TARGETS=\"\(.*\)\"|HA_WALL_TARGETS=\"\1 $EXTRA\"|" /etc/home-agent/home-agent.env > "$P/test.env"
echo "== host/walls-host-test.sh"
HA_ENV="$P/test.env" /usr/local/lib/home-agent/host/walls-host-test.sh > "$P/host-test.txt" 2>&1
rc=$?
grep -v '^PASS' "$P/host-test.txt"
echo "$(grep -c '^PASS' "$P/host-test.txt") passed"
check "walls-host-test.sh passes" test "$rc" = 0

echo "== the VM user may answer and may not call"
runuser -u ha-vm -- python3 -m http.server 19999 --bind 0.0.0.0 --directory /usr/local/lib/home-agent >/dev/null 2>&1 &
sleep 5
check "a ha-vm listener is up" pgrep -u ha-vm -f "http.server 19999"
check "owner reaches a ha-vm listener on 127.0.0.1" curl -sS --noproxy '*' -m 5 http://127.0.0.1:19999/
check "a peer reaches a ha-vm listener (reply allowed)" ip netns exec far curl -sS --noproxy '*' -m 5 http://198.19.255.1:19999/
pkill -u ha-vm -f 'http.server 19999'

echo "== gate and proxy units under their hardening"
check "home-agent-gate starts" systemctl start home-agent-gate
check "home-agent-proxy starts" systemctl start home-agent-proxy
sleep 3
check "gate unit active" systemctl is-active -q home-agent-gate
check "proxy unit active" systemctl is-active -q home-agent-proxy
ask() { # ask USER SOCKET REQUEST-LINE [BODY] -> the whole answer
  local body=${4:-}
  printf '%s\r\nHost: x\r\nContent-Length: %d\r\nConnection: close\r\n\r\n%s' "$3" ${#body} "$body" |
    runuser -u "$1" -- timeout 20 nc -U "$2" 2>/dev/null
}
G=/run/home-agent-gate/gate.sock X=/run/home-agent-proxy/proxy.sock
says() { case $(ask "$1" "$2" "$3" "${5:-}" | head -1) in *" $4"*) return 0 ;; *) return 1 ;; esac; }
why() { ask "$1" "$2" "$3" | grep -qi "x-home-agent-wall: $4"; }
CHAT='{"messages":[]}'
check "ha-vm -> gate door, router answers through it (key credential works)" says ha-vm $G "GET /v1/models HTTP/1.1" 200
check "ha-vm -> gate refuses model load" says ha-vm $G "POST /models/load HTTP/1.1" 403
check "ha-gate cannot read the key file itself" bash -c '! runuser -u ha-gate -- cat /etc/home-agent/router.key'
check "no watcher yet: chat is refused" says ha-vm $G "POST /v1/chat/completions HTTP/1.1" 503 "$CHAT"
check "home-agent-yield starts" systemctl start home-agent-yield
sleep 3
check "watcher alive: chat goes through" says ha-vm $G "POST /v1/chat/completions HTTP/1.1" 200 "$CHAT"
systemctl stop home-agent-yield
touch -d '5 minutes ago' $V/control/watch-alive
check "watcher gone: chat is refused again" says ha-vm $G "POST /v1/chat/completions HTTP/1.1" 503 "$CHAT"
check "ha-vm -> proxy door, public address allowed" says ha-vm $X "GET http://1.1.1.1:443/ HTTP/1.1" 200
check "ha-vm -> proxy refuses DaServer" says ha-vm $X "CONNECT 10.69.0.130:443 HTTP/1.1" 403
check "ha-vm -> proxy refuses the router" says ha-vm $X "CONNECT 10.69.0.133:18000 HTTP/1.1" 403
check "ha-vm -> proxy refuses the WAN address" why ha-vm $X "GET http://$WAN/ HTTP/1.1" not-public
touch -d '1 hour ago' $V/control/wan-deny
check "old WAN file: the proxy lets nothing out" why ha-vm $X "GET http://1.1.1.1:443/ HTTP/1.1" wan-unknown
check "another user cannot open the gate door" bash -c "! printf 'x' | runuser -u nobody -- timeout 5 nc -U $G"
check "another user cannot open the proxy door" bash -c "! printf 'x' | runuser -u nobody -- timeout 5 nc -U $X"

echo "== improve unit: root service, qemu-img as ha-vm"
qemu-img create -q -f qcow2 $V/vm/disk.qcow2 16M
chown ha-vm:ha-vm $V/vm/disk.qcow2; chmod 600 $V/vm/disk.qcow2
cat > /usr/local/lib/home-agent/qemu-img-seen <<'W'
#!/bin/sh
id -un > /var/lib/home-agent/vm/.who 2>/dev/null || id -un >&2
exec qemu-img "$@"
W
chmod 755 /usr/local/lib/home-agent/qemu-img-seen
chmod 777 $V/vm
sed -e '/^ConditionPathExists=/d' -e '/^Requires=/d' -e '/^After=/d' \
    -e "s|^ExecStart=.*|ExecStart=/bin/bash -c '. /usr/local/lib/home-agent/host/lib.sh; HA_QEMU_IMG=/usr/local/lib/home-agent/qemu-img-seen; snap -c pre-20261207T000000Z'|" \
    /etc/systemd/system/home-agent-improve.service > /etc/systemd/system/ha-improve-probe.service
systemctl daemon-reload
check "snapshot works under the improve unit's hardening" systemctl start ha-improve-probe
check "qemu-img ran as ha-vm" grep -qx ha-vm $V/vm/.who
check "the snapshot is there" bash -c "qemu-img snapshot -l $V/vm/disk.qcow2 | grep -q pre-20261207T000000Z"
chmod 755 $V/vm
journalctl -u ha-improve-probe --no-pager -o cat | grep -iv '^Start\|Finished\|Deactivated' | head -5

echo "== no fresh WAN address: the firewall closes by itself"
sed -i 's|^HA_WAN_SOURCES=.*|HA_WAN_SOURCES=http://9.9.9.9:1/trace|' /etc/home-agent/home-agent.env
check "updater fails when no source answers" bash -c '! systemctl restart home-agent-wan'
sleep 100
check "ha-proxy -> public address blocked after expiry" bash -c "! runuser -u ha-proxy -- timeout 5 bash -c '</dev/tcp/1.1.1.1/443'"

echo "== negative control: stopping the walls unit removes the rules"
systemctl stop home-agent-gate home-agent-proxy home-agent-walls
check "table gone" bash -c '! nft list table inet home_agent'
check "ha-vm -> 10.69.0.130:22 open again" runuser -u ha-vm -- timeout 5 bash -c '</dev/tcp/10.69.0.130/22'

echo "== systemd-analyze verify (qemu is not installed in this VM)"
rm -f /etc/systemd/system/ha-improve-probe.service
systemd-analyze verify /etc/systemd/system/home-agent-*.service /etc/systemd/system/home-agent-*.timer 2>&1 |
  grep -i home-agent || echo "no complaints"
kill "$fake" 2>/dev/null
echo "RESULT $([ "$fails" = 0 ] && echo PASS || echo "FAIL ($fails)")"
