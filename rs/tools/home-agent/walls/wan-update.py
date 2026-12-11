#!/usr/bin/env python3
"""Root, on a timer: learn the home's current public (WAN) address and block it in both locks.

The home's own public address is an ordinary public address, so "public only" lets it through, straight back
to the router and any forwarded port. It changes, so it is read at run time, never written in the repo:
  HA_WAN_SOURCES  URLs that answer with the caller's address (plain, or an "ip=" line)
  HA_WAN_DDNS     optional names that point at the home
  HA_WAN_FILE     read by the proxy on every request; too old means it lets nothing out
  HA_WAN_NFT      "off" skips the firewall (rootless testing)
  HA_WAN_TTL      seconds the firewall keeps the web ports open after a successful read (default 960)
If no source answers, nothing is refreshed: the file ages, the firewall entry expires, the door closes.
The last few addresses stay blocked too. Addresses are never printed.
"""
import ipaddress
import os
import re
import socket
import subprocess
import sys
import urllib.request

KEEP = 4


def public_v4(text):
    try:
        ip = ipaddress.ip_address(text.strip())
    except ValueError:
        return None
    return str(ip) if ip.version == 4 and ip.is_global and not ip.is_multicast else None


def parse(body):
    found = re.search(r"^ip=(\S+)$", body, re.M)
    return public_v4(found.group(1) if found else body)


def fetch(url):
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    request = urllib.request.Request(url, headers={"User-Agent": "wan-check"})
    with opener.open(request, timeout=10) as response:
        return response.read(4096).decode("ascii", "replace")


def lookup(name):
    return [i[4][0] for i in socket.getaddrinfo(name, None, socket.AF_INET)]


def current(sources, names, fetcher=fetch, resolver=lookup):
    """Addresses seen now. Empty when the sources (or, with none, the names) gave nothing usable."""
    seen, named = [], []
    for url in sources:
        try:
            ip = parse(fetcher(url))
        except (OSError, ValueError):
            continue
        if ip:
            seen.append(ip)
    for name in names:
        try:
            named += [ip for ip in map(public_v4, resolver(name)) if ip]
        except (OSError, UnicodeError):
            continue
    if sources and not seen:
        return []
    return list(dict.fromkeys(seen + named))


def remembered(path):
    try:
        with open(path, encoding="ascii") as fh:
            return [ip for ip in map(public_v4, fh.read(4096).split("\n")) if ip]
    except (OSError, UnicodeError):
        return []


def write(path, addresses):
    temp = path + ".new"
    with open(temp, "w", encoding="ascii") as fh:
        fh.write("# home WAN addresses, newest first; written by wan-update.py\n" + "".join(a + "\n" for a in addresses))
    os.chmod(temp, 0o644)
    os.replace(temp, path)


def nft_script(addresses, ttl):
    """One transaction: the block list and the (expiring) permission to use the web ports at all."""
    return ("flush set inet home_agent home_wan\n"
            "add element inet home_agent home_wan { %s }\n"
            "flush set inet home_agent web_open\n"
            "add element inet home_agent web_open { 80 timeout %ds, 443 timeout %ds }\n"
            % (", ".join(addresses), ttl, ttl))


def update(env, fetcher=fetch, resolver=lookup, nft=None):
    path = env["HA_WAN_FILE"]
    now = current(env.get("HA_WAN_SOURCES", "").split(), env.get("HA_WAN_DDNS", "").split(), fetcher, resolver)
    if not now:
        sys.stderr.write("wan-update: could not learn the WAN address; the internet door will close\n")
        return 1
    addresses = (now + [a for a in remembered(path) if a not in now])[:max(KEEP, len(now))]
    write(path, addresses)
    if env.get("HA_WAN_NFT", "on") != "off":
        run = nft or (lambda script: subprocess.run(["nft", "-f", "-"], input=script, text=True, timeout=30).returncode)
        if run(nft_script(addresses, int(env.get("HA_WAN_TTL", "960")))):
            sys.stderr.write("wan-update: the firewall did not take the new list\n")
            return 1
    sys.stderr.write("wan-update: %d address(es) blocked\n" % len(addresses))
    return 0


if __name__ == "__main__":
    sys.exit(update(os.environ))
