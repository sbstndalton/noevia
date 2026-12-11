#!/usr/bin/env python3
"""Tell the owner when the agent board uploads more than a set amount in an hour. UniFi has no such alert, so this
Pi reads a byte counter from the UniFi controller on the home network (a read-only API key) every few minutes: the
counter of the SWITCH PORT the board is plugged into, which the board cannot change (its MAC address it can). It
also tells when any other machine shows up in the Agent network. Alerts go to alerts.log and, if set, to
HA_ALERT_CMD. NOT YET TRIED against a real controller: check
the counter moves the right way with a test upload before trusting it."""

import hashlib
import http.client
import ipaddress
import json
import os
import ssl
import sys
import time
import urllib.parse

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import refconf  # noqa: E402


def client_counter(data, mac):
    """Bytes the switch or access point has RECEIVED from the board, which is what the board uploaded."""
    for entry in data.get("data", []):
        if str(entry.get("mac", "")).lower() == mac.lower():
            for field in ("wired-rx_bytes", "rx_bytes"):
                if isinstance(entry.get(field), (int, float)):
                    return int(entry[field])
    return None


def port_counter(data, switch_mac, port):
    """Bytes the switch has received on that port: everything sent by whatever is plugged into it."""
    for device in data.get("data", []):
        if str(device.get("mac", "")).lower() == switch_mac.lower():
            for entry in device.get("port_table") or []:
                if entry.get("port_idx") == port and isinstance(entry.get("rx_bytes"), (int, float)):
                    return int(entry["rx_bytes"])
    return None


def strangers(data, board_mac, network):
    """MAC addresses in the Agent network that are not the board's."""
    net, found = ipaddress.ip_network(network), set()
    for entry in data.get("data", []):
        try:
            inside = ipaddress.ip_address(str(entry.get("ip") or "")) in net
        except ValueError:
            continue
        mac = str(entry.get("mac", "")).lower()
        if inside and mac != board_mac.lower():
            found.add(mac)
    return found


class Meter:
    def __init__(self, limit_bytes, window=3600):
        self.limit, self.window, self.last, self.sent = limit_bytes, window, None, []

    def add(self, counter, now):
        """Bytes uploaded in the last hour. A counter that went down means it started again from zero."""
        if self.last is not None:
            self.sent.append((now, counter - self.last if counter >= self.last else counter))
        self.last = counter
        self.sent = [(t, n) for t, n in self.sent if now - t < self.window]
        return sum(n for _, n in self.sent)

    def over(self, total):
        return total > self.limit


def fetch(conf, what="sta"):
    """The controller's client list (or "device": its switches). Its certificate is self-signed, so its fingerprint is pinned instead."""
    url = urllib.parse.urlsplit(conf["HA_UNIFI_URL"])
    path = "/proxy/network/api/s/%s/stat/%s" % (urllib.parse.quote(conf.get("HA_UNIFI_SITE", "default")), what)
    with open(conf["HA_UNIFI_KEY_FILE"], encoding="ascii") as fh:
        key = fh.read().strip()
    if url.scheme == "https":
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
        context.check_hostname, context.verify_mode = False, ssl.CERT_NONE
        conn = http.client.HTTPSConnection(url.hostname, url.port or 443, timeout=30, context=context)
        conn.connect()
        seen = hashlib.sha256(conn.sock.getpeercert(binary_form=True)).hexdigest()
        if seen != conf.get("HA_UNIFI_CERT_SHA256", "").replace(":", "").lower():
            conn.close()
            raise OSError("the controller's certificate is not the pinned one")
    elif url.hostname == "127.0.0.1":
        conn = http.client.HTTPConnection(url.hostname, url.port, timeout=30)
    else:
        raise OSError("HA_UNIFI_URL must be https://")
    try:
        conn.request("GET", path, headers={"X-API-KEY": key, "Accept": "application/json"})
        response = conn.getresponse()
        if response.status != 200:
            raise OSError("the controller answered %d" % response.status)
        return json.load(response)
    finally:
        conn.close()


def alert(conf, text):
    return refconf.alert(conf, refconf.stamp(text))


def by_port(conf):
    return bool(conf.get("HA_UNIFI_SWITCH_MAC") and str(conf.get("HA_UNIFI_SWITCH_PORT", "")).isdigit())


def check(conf, meter, state, now):
    """One reading. Alerts on too much upload, on another machine in the Agent network, and when the board cannot
    be watched for 6 readings."""
    try:
        clients = fetch(conf)
        if conf.get("HA_AGENT_NET"):
            new = strangers(clients, conf["HA_BOARD_MAC"], conf["HA_AGENT_NET"]) - state.setdefault("strangers", set())
            if new:
                state["strangers"] |= new
                alert(conf, "another machine is in the Agent network: " + ", ".join(sorted(new))[:200])
        if by_port(conf):
            counter = port_counter(fetch(conf, "device"), conf["HA_UNIFI_SWITCH_MAC"], int(conf["HA_UNIFI_SWITCH_PORT"]))
        else:
            counter = client_counter(clients, conf["HA_BOARD_MAC"])
    except (OSError, ValueError, KeyError, http.client.HTTPException) as e:
        counter, why = None, "%s" % (e if isinstance(e, OSError) else type(e).__name__)
    else:
        why = "the switch port or the board is not in the controller's list"
    if counter is None:
        state["blind"] = state.get("blind", 0) + 1
        if state["blind"] == 6:
            alert(conf, "cannot watch the board's uploads: " + why)
        return None
    state["blind"] = 0
    total = meter.add(counter, now)
    if meter.over(total) and ("told" not in state or now - state["told"] >= meter.window):
        state["told"] = now
        alert(conf, "the agent board uploaded %d MB in the last hour" % (total // 1_000_000))
    return total


def main():
    conf = refconf.settings()
    meter = Meter(int(conf.get("HA_UPLOAD_MB_PER_HOUR", "200")) * 1_000_000)
    state = {}
    if not by_port(conf):
        alert(conf, "watching uploads by the board's MAC address only, which it can change: set "
                    "HA_UNIFI_SWITCH_MAC and HA_UNIFI_SWITCH_PORT")
    while True:
        check(conf, meter, state, time.time())
        time.sleep(int(conf.get("HA_UPLOAD_SECONDS", "300")))


if __name__ == "__main__":
    main()
