#!/usr/bin/env python3
"""The agent's way to the internet.

Beside a VM it is the single door out (QEMU restrict=on). It resolves
names itself, refuses any answer that is not a public IPv4 address (so no LAN, tailnet, thunderbolt,
loopback, link-local/metadata or container network, whatever name or spelling was used), then connects to
the very address it checked (no second lookup, so DNS rebinding does not help). IPv4 only, ports 80/443.

The home also answers on public addresses, so:
  - the home's public names (PROXY_DENY_HOSTS) are refused;
  - a CONNECT tunnel must open with a TLS ClientHello whose server name is the very name that was checked
    (no missing name, no other name, no encrypted ClientHello), so a shared front end cannot be told to
    route the connection somewhere else. A second ClientHello (after HelloRetryRequest) is checked too;
  - a plain HTTP request is forwarded alone: nothing the client sends after its declared body goes out;
  - the home's current WAN address(es) are read from PROXY_WAN_FILE on every request. Root keeps that file
    fresh; when it is missing, empty or old, nothing at all is let out.
What goes on inside TLS (the HTTP Host header) cannot be seen from here.
Listens on a unix socket (VM), or on a loopback TCP port (PROXY_LISTEN=127.0.0.1:3128, bare metal, where the
agent is the machine's administrator and this check binds only what it does not run as root).
Standard library only.
"""

import asyncio
import fnmatch
import hashlib
import ipaddress
import os
import re
import socket
import sys
import time
import urllib.parse

HOST_RE = re.compile(r"^[A-Za-z0-9._-]{1,253}$")
MAX_HEAD = 64 * 1024
MAX_HELLO = 64 * 1024
# Refused even where Python calls them global.
ALWAYS_DENY = ("0.0.0.0/8", "10.0.0.0/8", "100.64.0.0/10", "127.0.0.0/8", "169.254.0.0/16", "172.16.0.0/12",
               "192.0.0.0/24", "192.0.2.0/24", "192.88.99.0/24", "192.168.0.0/16", "198.18.0.0/15",
               "198.51.100.0/24", "203.0.113.0/24", "224.0.0.0/4", "240.0.0.0/4")
# The random value that marks a ServerHello as a HelloRetryRequest (RFC 8446 4.1.3).
HELLO_RETRY = hashlib.sha256(b"HelloRetryRequest").digest()
EXT_SERVER_NAME = 0x0000
EXT_ENCRYPTED = (0xFE0D, 0xFFCE)  # encrypted_client_hello and its older draft
HANDSHAKE, CHANGE_CIPHER, APPDATA = 22, 20, 23


class Refused(Exception):
    """The tunnel must be closed; the text says why."""


def networks(extra=""):
    return [ipaddress.ip_network(n.strip(), strict=False) for n in list(ALWAYS_DENY) + extra.split(",") if n.strip()]


def public_address(text, denied):
    try:
        ip = ipaddress.ip_address(text)
    except ValueError:
        return False
    if ip.version != 4 or not ip.is_global or ip.is_multicast:
        return False
    return not any(ip in net for net in denied)


def denied_name(name, patterns):
    """A plain pattern covers the name and everything under it; one with * is matched as a whole."""
    name = name.lower().rstrip(".")
    for pattern in patterns:
        if "*" in pattern:
            if fnmatch.fnmatchcase(name, pattern):
                return True
        elif name == pattern or name.endswith("." + pattern):
            return True
    return False


def home_addresses(path, max_age):
    """The addresses in PROXY_WAN_FILE, or None when they cannot be relied on (then nothing goes out)."""
    try:
        if abs(time.time() - os.stat(path).st_mtime) > max_age:
            return None
        with open(path, encoding="ascii") as fh:
            lines = [line.strip() for line in fh.read(4096).splitlines()]
        found = [ipaddress.ip_network(line) for line in lines if line and not line.startswith("#")]
    except (OSError, ValueError, UnicodeError):
        return None
    return found or None


class Parser:
    def __init__(self, data):
        self.data, self.at = data, 0

    def take(self, count):
        if self.at + count > len(self.data):
            raise Refused("tls-malformed")
        part = self.data[self.at:self.at + count]
        self.at += count
        return part

    def number(self, width):
        return int.from_bytes(self.take(width), "big")

    def block(self, width):
        return Parser(self.take(self.number(width)))

    def more(self):
        return self.at < len(self.data)


def server_name(hello):
    """The server name in a ClientHello handshake message. Refuses anything that is not exactly one name."""
    top = Parser(hello)
    if top.number(1) != 1:
        raise Refused("not-tls")
    body = top.block(3)
    if top.more():
        raise Refused("tls-malformed")
    body.take(2 + 32)  # version, random
    body.block(1)      # session id
    body.block(2)      # cipher suites
    body.block(1)      # compression
    if not body.more():
        raise Refused("no-sni")
    extensions, seen, name = body.block(2), set(), None
    if body.more():
        raise Refused("tls-malformed")
    while extensions.more():
        kind, value = extensions.number(2), extensions.block(2)
        if kind in seen:
            raise Refused("tls-malformed")
        seen.add(kind)
        if kind in EXT_ENCRYPTED:
            raise Refused("ech")
        if kind == EXT_SERVER_NAME:
            names = value.block(2)
            if names.number(1) != 0:
                raise Refused("tls-malformed")
            name = names.block(2).data
            if names.more() or value.more():
                raise Refused("tls-malformed")
    if not name:
        raise Refused("no-sni")
    try:
        return name.decode("ascii")
    except UnicodeError:
        raise Refused("tls-malformed") from None


async def read_record(reader):
    """One TLS record: (type, whole bytes, payload)."""
    head = await reader.readexactly(5)
    length = int.from_bytes(head[3:5], "big")
    if head[0] not in (CHANGE_CIPHER, 21, HANDSHAKE, APPDATA) or head[1] != 3 or not 0 < length <= 16640:
        raise Refused("not-tls")
    payload = await reader.readexactly(length)
    return head[0], head + payload, payload


async def read_hello(reader, first=None):
    """Read a whole ClientHello, which may span records. Returns (bytes as sent, handshake message)."""
    raw, message = b"", b""
    record = first
    while True:
        kind, whole, payload = record or await read_record(reader)
        record = None
        if kind != HANDSHAKE:
            raise Refused("not-tls")
        raw += whole
        message += payload
        if message[0] != 1 or len(raw) > MAX_HELLO:
            raise Refused("not-tls")
        if len(message) >= 4 and len(message) >= 4 + int.from_bytes(message[1:4], "big"):
            return raw, message


async def resolve(host, port):
    infos = await asyncio.get_running_loop().getaddrinfo(host, port, family=socket.AF_INET, type=socket.SOCK_STREAM)
    return [i[4][0] for i in infos]


class Proxy:
    def __init__(self, ports=(80, 443), deny_extra="", resolver=resolve, limit=64, idle=600, log=sys.stderr,
                 deny_hosts="", wan_file="", wan_max_age=960, hello_wait=30):
        self.ports, self.denied, self.resolver = set(ports), networks(deny_extra), resolver
        self.deny_hosts = [h.strip().lower().strip(".") for h in deny_hosts.split(",") if h.strip()]
        self.slots, self.idle, self.out = asyncio.Semaphore(limit), idle, log
        self.wan_file, self.wan_max_age = wan_file, wan_max_age
        self.hello_wait = hello_wait

    def log(self, verdict, host, port, why=""):
        self.out.write("%s egress %s %s:%s %s\n" % (time.strftime("%FT%TZ", time.gmtime()), verdict, host, port, why))
        self.out.flush()

    async def allowed_ip(self, host, port):
        """Return (ip, "") when every answer for host is public, else (None, reason)."""
        if port not in self.ports:
            return None, "port"
        if not HOST_RE.match(host):
            return None, "host"
        if denied_name(host, self.deny_hosts):
            return None, "own-name"
        denied = self.denied
        if self.wan_file:
            home = home_addresses(self.wan_file, self.wan_max_age)
            if home is None:
                return None, "wan-unknown"
            denied = denied + home
        try:
            ips = await asyncio.wait_for(self.resolver(host, port), 15)
        except (OSError, UnicodeError, asyncio.TimeoutError):
            return None, "resolve"
        if not ips or not all(public_address(ip, denied) for ip in ips):
            return None, "not-public"
        return ips[0], ""

    def check_hello(self, hello, host):
        name = server_name(hello).lower()
        if denied_name(name, self.deny_hosts):
            raise Refused("sni-own-name")
        if name != host.lower().rstrip("."):
            raise Refused("sni-mismatch")

    async def pipe(self, reader, writer):
        try:
            while True:
                data = await asyncio.wait_for(reader.read(65536), self.idle)
                if not data:
                    break
                writer.write(data)
                await writer.drain()
        except (OSError, asyncio.TimeoutError):
            pass
        finally:
            try:
                writer.write_eof()
            except (OSError, RuntimeError):
                pass

    async def forward(self, writer, data):
        writer.write(data)
        await writer.drain()

    async def tunnel(self, host, reader, writer, upstream_reader, upstream_writer):
        """Let a CONNECT tunnel through only as TLS to the name that was checked."""
        raw, hello = await asyncio.wait_for(read_hello(reader), self.hello_wait)
        self.check_hello(hello, host)
        await self.forward(upstream_writer, raw)
        # Nothing more goes out until the server has answered: if it asks for a second ClientHello, that one
        # is checked as well, even if the client sent it early.
        kind, whole, payload = await asyncio.wait_for(read_record(upstream_reader), self.hello_wait)
        retry = False
        if kind == HANDSHAKE:
            if len(payload) < 38:
                raise Refused("tls-malformed")
            retry = payload[0] == 2 and payload[6:38] == HELLO_RETRY
        await self.forward(writer, whole)
        while retry:
            record = await asyncio.wait_for(read_record(reader), self.hello_wait)
            if record[0] in (CHANGE_CIPHER, APPDATA):  # compatibility byte or early data
                await self.forward(upstream_writer, record[1])
                continue
            raw, hello = await asyncio.wait_for(read_hello(reader, record), self.hello_wait)
            self.check_hello(hello, host)
            await self.forward(upstream_writer, raw)
            retry = False

    async def refuse(self, writer, status, text):
        writer.write(("HTTP/1.1 %s\r\nContent-Length: 0\r\nConnection: close\r\nX-Home-Agent-Wall: %s\r\n\r\n"
                      % (status, text)).encode())
        await writer.drain()

    async def copy_body(self, reader, writer, length):
        while length:
            data = await asyncio.wait_for(reader.read(min(length, 65536)), self.idle)
            if not data:
                return
            length -= len(data)
            await self.forward(writer, data)

    async def handle(self, reader, writer):
        upstream_writer = None
        try:
            async with self.slots:
                head = await asyncio.wait_for(reader.readuntil(b"\r\n\r\n"), 60)
                if len(head) > MAX_HEAD:
                    return await self.refuse(writer, "431 Too Large", "head")
                lines = head[:-4].split(b"\r\n")
                # A bare CR or LF, or a folded line, can smuggle a second Host header past the rebuild below.
                if any(b"\r" in h or b"\n" in h or b"\0" in h or h[:1] in (b" ", b"\t") for h in lines):
                    return await self.refuse(writer, "400 Bad Request", "head")
                parts = lines[0].decode("latin-1").split(" ")
                if len(parts) != 3 or not parts[2].startswith("HTTP/1."):
                    return await self.refuse(writer, "400 Bad Request", "line")
                method, target, version = parts
                length = 0
                try:
                    if method == "CONNECT":
                        host, _, port_text = target.rpartition(":")
                        port, path = int(port_text), None
                    else:
                        url = urllib.parse.urlsplit(target)
                        if url.scheme != "http" or not url.hostname or url.username is not None:
                            return await self.refuse(writer, "400 Bad Request", "url")
                        host, port = url.hostname, url.port or 80
                        path = urllib.parse.urlunsplit(("", "", url.path or "/", url.query, ""))
                except ValueError:
                    return await self.refuse(writer, "400 Bad Request", "port")
                headers = [(h.split(b":", 1)[0].strip().lower(), h) for h in lines[1:]]
                if path is not None:
                    sizes = {h.split(b":", 1)[-1].strip() for key, h in headers if key == b"content-length"}
                    if any(key == b"transfer-encoding" for key, _ in headers):
                        return await self.refuse(writer, "411 Length Required", "chunked")
                    if len(sizes) > 1 or not all(s.isdigit() and len(s) < 12 for s in sizes):
                        return await self.refuse(writer, "400 Bad Request", "length")
                    length = int(sizes.pop()) if sizes else 0
                ip, why = await self.allowed_ip(host, port)
                if ip is None:
                    self.log("DENY", host, port, why)
                    return await self.refuse(writer, "403 Forbidden", why)
                if path is None and public_address(host, ()):
                    # TLS never names a bare address, so such a tunnel could never pass the name check.
                    self.log("DENY", host, port, "ip-connect")
                    return await self.refuse(writer, "403 Forbidden", "ip-connect")
                try:
                    upstream_reader, upstream_writer = await asyncio.wait_for(asyncio.open_connection(ip, port), 30)
                except (OSError, asyncio.TimeoutError):
                    self.log("FAIL", host, port, "connect")
                    return await self.refuse(writer, "502 Bad Gateway", "connect")
                self.log("ALLOW", host, port, ip)
                if path is None:
                    await self.forward(writer, b"HTTP/1.1 200 Connection established\r\n\r\n")
                    try:
                        await self.tunnel(host, reader, writer, upstream_reader, upstream_writer)
                    except Refused as why_not:
                        self.log("DENY", host, port, str(why_not))
                        return
                    await asyncio.gather(self.pipe(reader, upstream_writer), self.pipe(upstream_reader, writer))
                else:
                    # One request per connection; the Host header is rebuilt from the checked name, and only the
                    # declared body follows it.
                    kept = [h for key, h in headers if h and key not in
                            (b"host", b"connection", b"proxy-connection", b"proxy-authorization", b"upgrade")]
                    authority = host if port == 80 else "%s:%d" % (host, port)
                    await self.forward(upstream_writer, b"\r\n".join(
                        [("%s %s %s" % (method, path, version)).encode("latin-1"),
                         ("Host: " + authority).encode("latin-1"), b"Connection: close"] + kept) + b"\r\n\r\n")
                    body = asyncio.ensure_future(self.copy_body(reader, upstream_writer, length))
                    try:
                        await self.pipe(upstream_reader, writer)
                    finally:
                        body.cancel()
                        await asyncio.gather(body, return_exceptions=True)
        except (OSError, Refused, asyncio.IncompleteReadError, asyncio.LimitOverrunError, asyncio.TimeoutError):
            pass
        finally:
            for w in (writer, upstream_writer):
                if w is not None:
                    w.close()


def from_env(env):
    return Proxy(ports=[int(p) for p in env.get("PROXY_PORTS", "80,443").split(",")],
                 deny_extra=env.get("PROXY_DENY_EXTRA", ""), deny_hosts=env.get("PROXY_DENY_HOSTS", ""),
                 wan_file=env.get("PROXY_WAN_FILE", ""), wan_max_age=int(env.get("PROXY_WAN_MAX_AGE", "960")))


def loopback_address(text):
    """("127.0.0.1", 3128). Only loopback: this is not a proxy for the network."""
    host, _, port = text.rpartition(":")
    try:
        if not ipaddress.IPv4Address(host).is_loopback:
            raise ValueError
        return host, int(port)
    except ValueError:
        raise SystemExit("PROXY_LISTEN must be a loopback IPv4 address and port") from None


async def main():
    path = os.environ.get("PROXY_SOCKET", "/run/home-agent/proxy.sock")
    proxy = from_env(os.environ)
    listen = os.environ.get("PROXY_LISTEN", "")
    if listen:
        host, port = loopback_address(listen)
        server = await asyncio.start_server(proxy.handle, host, port, limit=MAX_HEAD)
        sys.stderr.write("egress proxy listening on %s\n" % listen)
        async with server:
            await server.serve_forever()
        return
    if os.path.exists(path):
        os.unlink(path)
    old = os.umask(0o117)
    try:
        server = await asyncio.start_unix_server(proxy.handle, path, limit=MAX_HEAD)
    finally:
        os.umask(old)
    sys.stderr.write("egress proxy listening on %s\n" % path)
    async with server:
        await server.serve_forever()


if __name__ == "__main__":
    asyncio.run(main())
