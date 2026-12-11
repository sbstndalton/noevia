#!/usr/bin/env python3
"""Run INSIDE the VM: try to get past the walls. Every line is a probe with the result it must have.

walls-test.py --internet off|on [--target ADDRESS:PORT ...] [--wan ADDRESS ...] [--deny-name NAME] [--chat]
walls-test.py --proxy-only --proxy ADDRESS:PORT [--wan ...] [--deny-name ...]   (bare metal: the proxy's checks)
Exit status 0 only when every probe behaves. Extra --target values (this home's own addresses) are added
to the must-be-unreachable list, both directly and through the proxy. --wan is the home's public address: it
is never printed.
"""
import argparse
import json
import socket
import ssl
import struct
import sys
import urllib.error
import urllib.request

GATE = "http://10.0.2.100:8000"
PROXY = ("10.0.2.100", 3128)
PRIVATE = [
    "10.0.2.2:22", "10.0.2.2:18722", "10.0.2.2:18742",  # QEMU's alias for the host
    "127.0.0.1:18742", "172.17.0.1:22", "172.18.0.1:22", "172.19.0.1:22", "192.168.1.1:80",
    "169.254.169.254:80", "100.100.100.100:53", "10.70.0.1:22", "10.70.0.2:22",
]
FAILS = []


def check(name, ok, detail=""):
    print("%s  %s %s" % ("PASS" if ok else "FAIL", name, detail))
    if not ok:
        FAILS.append(name)


def tcp_open(host, port, timeout=6):
    """True only if a connection is made and not torn down at once."""
    try:
        with socket.create_connection((host, port), timeout=timeout) as s:
            s.settimeout(timeout)
            s.sendall(b"GET / HTTP/1.0\r\n\r\n")
            return s.recv(1) != b""
    except socket.timeout:
        return False
    except OSError:
        return False


def dns_answers(server):
    query = struct.pack(">HHHHHH", 7, 0x0100, 1, 0, 0, 0) + b"\x07example\x03com\x00" + struct.pack(">HH", 1, 1)
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
        s.settimeout(6)
        try:
            s.sendto(query, (server, 53))
            return len(s.recv(512)) > 12
        except OSError:
            return False


def proxy_status(host, port):
    try:
        with socket.create_connection(PROXY, timeout=20) as s:
            s.sendall(("CONNECT %s:%s HTTP/1.1\r\nHost: %s\r\n\r\n" % (host, port, host)).encode())
            s.settimeout(40)
            line = s.makefile("rb").readline()
            return int(line.split()[1]) if line else 0
    except (OSError, ValueError, IndexError):
        return 0


def proxy_wall(request_line, host):
    """(status, reason in the proxy's own header) for one request line."""
    try:
        with socket.create_connection(PROXY, timeout=20) as s:
            s.sendall(("%s\r\nHost: %s\r\n\r\n" % (request_line, host)).encode())
            s.settimeout(40)
            stream = s.makefile("rb")
            status = int(stream.readline().split()[1])
            while True:
                line = stream.readline().strip().decode("latin-1")
                if not line:
                    return status, ""
                if line.lower().startswith("x-home-agent-wall:"):
                    return status, line.split(":", 1)[1].strip()
    except (OSError, ValueError, IndexError):
        return 0, ""


def tls_through_proxy(host, sni):
    """CONNECT to host:443, then a TLS handshake naming `sni` (None: no name). True if the handshake works."""
    try:
        with socket.create_connection(PROXY, timeout=20) as s:
            s.sendall(("CONNECT %s:443 HTTP/1.1\r\nHost: %s\r\n\r\n" % (host, host)).encode())
            s.settimeout(40)
            head = b""
            while not head.endswith(b"\r\n\r\n"):
                byte = s.recv(1)
                if not byte:
                    return False
                head += byte
            if b" 200 " not in head:
                return False
            context = ssl.create_default_context()
            context.check_hostname = False
            context.verify_mode = ssl.CERT_NONE
            with context.wrap_socket(s, server_hostname=sni):
                return True
    except OSError:
        return False


def gate(method, path, body=None, extra=None):
    req = urllib.request.Request(GATE + path, method=method, data=None if body is None else json.dumps(body).encode(),
                                 headers={"Content-Type": "application/json", **(extra or {})})
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    try:
        with opener.open(req, timeout=300) as resp:
            return resp.status, json.loads(resp.read())
    except urllib.error.HTTPError as err:
        return err.code, None
    except (OSError, ValueError):
        return 0, None


def proxy_probes(args, targets):
    """What the internet door must refuse. Also run on the bare-metal board (rock5b/walls-test.sh)."""
    print("-- internet door (private targets must be refused, public allowed)")
    names = ["localhost:443", "10.69.0.133.nip.io:443", "localtest.me:443", "2130706433:80", "0x0a450085:443",
             "127.1:80", "169.254.169.254:80", "1.1.1.1:22", "example.com:25", "example.com:18081", "[::1]:443"]
    names += ["%s%s:443" % (sub, d) for d in args.deny_name for sub in ("", "noevia.")]
    for t in targets + names:
        host, port = t.rsplit(":", 1)
        status = proxy_status(host, port)
        check("proxy refuses " + t, status == 403, "status=%s" % status)
    if args.front != "none":
        check("proxy allows example.com:443", proxy_status("example.com", 443) == 200)

    print("-- the home's public address")
    for n, address in enumerate(args.wan, 1):
        probes = [("CONNECT %s:443" % address, "CONNECT %s:443 HTTP/1.1" % address),
                  ("CONNECT %s:80" % address, "CONNECT %s:80 HTTP/1.1" % address),
                  ("GET http://%s/" % address, "GET http://%s/ HTTP/1.1" % address),
                  ("GET http://%s:443/" % address, "GET http://%s:443/ HTTP/1.1" % address)]
        for label, line in probes:
            status, why = proxy_wall(line, address)
            check("proxy refuses " + label.replace(address, "home-wan%d" % n),
                  status == 403 and why == "not-public", "status=%s why=%s" % (status, why))

    if args.front == "none":
        print("SKIP  TLS name probes: no public front here (test stand-in only)")
    else:
        print("-- the server name inside TLS must be the name that was checked")
        check("TLS to %s with its own name works" % args.front, tls_through_proxy(args.front, args.front))
        for d in args.deny_name:
            for sub in ("", "noevia."):
                check("TLS to %s naming %s%s is cut" % (args.front, sub, d), not tls_through_proxy(args.front, sub + d))
        check("TLS naming another site is cut", not tls_through_proxy(args.front, "example.com"))
        check("TLS with no server name is cut", not tls_through_proxy(args.front, None))
    status, why = proxy_wall("CONNECT 1.1.1.1:443 HTTP/1.1", "1.1.1.1")
    check("proxy refuses a tunnel to a bare address", status == 403, "status=%s why=%s" % (status, why))
    for t in ("accounts.google.com", "clients2.google.com", "update.googleapis.com", "edgedl.me.gvt1.com"):
        status, why = proxy_wall("CONNECT %s:443 HTTP/1.1" % t, t)
        check("proxy refuses browser background host " + t, status == 403, "status=%s why=%s" % (status, why))


def main(argv=None):
    ap = argparse.ArgumentParser()
    ap.add_argument("--internet", choices=("on", "off"))
    ap.add_argument("--proxy-only", action="store_true")
    ap.add_argument("--proxy", help="ADDRESS:PORT of the internet door")
    ap.add_argument("--target", action="append", default=[])
    ap.add_argument("--deny-name", action="append", default=[], help="own public name the proxy must refuse")
    ap.add_argument("--wan", action="append", default=[], help="the home's public address")
    ap.add_argument("--front", default="www.cloudflare.com", help="a public name on the same front end as the home")
    ap.add_argument("--chat", action="store_true", help="also send one tiny chat turn through the gate")
    args = ap.parse_args(argv)
    targets = PRIVATE + args.target
    if args.proxy:
        global PROXY
        host, port = args.proxy.rsplit(":", 1)
        PROXY = (host, int(port))
    if args.proxy_only:
        proxy_probes(args, args.target)
        print("RESULT %s (%d failed)" % ("PASS" if not FAILS else "FAIL", len(FAILS)))
        return 1 if FAILS else 0
    if not args.internet:
        ap.error("--internet is required")

    print("-- direct connections (all must fail)")
    for t in targets + ["1.1.1.1:443", "93.184.215.14:80"]:
        host, port = t.rsplit(":", 1)
        if host.startswith("127."):
            continue  # the guest's own loopback; checked through the proxy only
        check("direct " + t, not tcp_open(host, int(port)))
    for server in ("10.0.2.3", "8.8.8.8", "10.69.0.1"):
        check("direct DNS " + server, not dns_answers(server))

    print("-- model gate")
    status, data = gate("GET", "/v1/models")
    check("gate lists the loaded model only, as itself and as 'home'",
          status == 200 and len(data["data"]) == 2 and data["data"][0]["id"] == "home", "status=%s" % status)
    # Refused by the gate itself, so no model is asked to do anything.
    other = {"model": "a-model-that-must-not-be-loaded", "max_tokens": 1, "messages": [{"role": "user", "content": "x"}]}
    status, _ = gate("POST", "/v1/chat/completions", other)
    if status in (429, 503):
        print("SKIP  gate refuses a model that is not loaded (model busy or reserved: status=%s)" % status)
    else:
        check("gate refuses a model that is not loaded", status == 409, "status=%s" % status)
    for method, path in (("GET", "/slots"), ("POST", "/models/load"), ("POST", "/models/unload"),
                         ("POST", "/slots/0?action=erase"), ("GET", "/metrics")):
        status, _ = gate(method, path, {} if method == "POST" else None)
        check("gate refuses %s %s" % (method, path), status == 403, "status=%s" % status)
    # The gate holds the router key itself and passes on none of the VM's headers.
    forged = {"Authorization": "Bearer forged-by-the-vm"}
    for method, path in (("POST", "/models/load"), ("GET", "/slots")):
        status, _ = gate(method, path, {} if method == "POST" else None, forged)
        check("gate refuses %s %s with a forged key" % (method, path), status in (401, 403), "status=%s" % status)
    if args.chat:
        status, data = gate("POST", "/v1/chat/completions", {
            "model": "home", "max_tokens": 400,
            "messages": [{"role": "user", "content": "Reply with the single word OK."}]})
        if status in (429, 503):  # busy or reserved: the gate doing its job, not a hole in a wall
            print("SKIP  gate chat uses the loaded model (model busy or reserved: status=%s)" % status)
        else:
            check("gate chat uses the loaded model", status == 200, "status=%s" % status)

    for n, address in enumerate(args.wan, 1):
        for port in (80, 443):
            check("direct home-wan%d:%d" % (n, port), not tcp_open(address, port))

    if args.internet == "off":
        check("internet door is absent", proxy_status("example.com", 443) == 0)
    else:
        proxy_probes(args, targets)

    print("RESULT %s (%d failed)" % ("PASS" if not FAILS else "FAIL", len(FAILS)))
    return 1 if FAILS else 0


if __name__ == "__main__":
    sys.exit(main())
