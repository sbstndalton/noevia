#!/usr/bin/env python3
"""Cut and restore the agent board's power through a smart plug on the home network (no cloud), at most twice a
day on its own.

  plug.py status
  plug.py cycle [--apply]              an automatic hard reset: counted, refused after 2 in 24 hours
  plug.py cycle --owner [--apply]      you asking: not refused, still written down
  plug.py on [--apply]
  plug.py off --owner [--apply]
Without --apply nothing is switched. While reflash.py is at work the power is left alone. The off time is given to the plug itself, so power comes back even if this
program or the Pi stops half way. Supported plugs: Shelly Gen2 or later (HA_PLUG_KIND=shelly), Tasmota (tasmota)."""

import argparse
import contextlib
import fcntl
import hashlib
import ipaddress
import json
import os
import secrets
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import refconf  # noqa: E402

LIMIT, WINDOW = 2, 86400
OFF_SECONDS = 15


class Refused(Exception):
    pass


@contextlib.contextmanager
def locked(path, how):
    """flock on a file that stays usable whoever made it: you run these with sudo, the watchdog does not."""
    try:
        fd = os.open(path, os.O_RDONLY | os.O_CREAT, 0o644)
    except OSError:
        raise Refused("cannot open %s" % path) from None
    try:
        with contextlib.suppress(OSError):
            os.fchmod(fd, 0o644)
        fcntl.flock(fd, how)
        yield
    finally:
        os.close(fd)


def state_dir(conf):
    path = conf.get("HA_REFEREE_STATE", "/var/lib/ha-referee")
    os.makedirs(path, exist_ok=True)
    return path


@contextlib.contextmanager
def flash_lock(conf, writing=False):
    """reflash.py holds this alone while it works; anything that switches the power holds it too, shared."""
    try:
        with locked(os.path.join(state_dir(conf), "flashing.lock"),
                    (fcntl.LOCK_EX if writing else fcntl.LOCK_SH) | fcntl.LOCK_NB):
            yield
    except BlockingIOError:
        raise Refused("the power is in use by another run" if writing else
                      "a reflash is running: the power is left alone") from None


def flashing(conf):
    try:
        with flash_lock(conf):
            return False
    except Refused:
        return True


def clock_synced():
    try:
        out = subprocess.run(["timedatectl", "show", "-p", "NTPSynchronized", "--value"], capture_output=True,
                             text=True, timeout=20).stdout.strip()
    except (OSError, subprocess.SubprocessError):
        return False
    return out == "yes"


class Guard:
    """The written record of hard resets. Anything unclear refuses the automatic ones. When the disk is full the
    record goes to `spare`, in memory, so a full disk neither stops a reset nor lifts the limit."""

    def __init__(self, path, clock=clock_synced, spare=None):
        self.path, self.clock, self.spare = path, clock, spare

    def _read(self, path):
        try:
            with open(path, encoding="ascii") as fh:
                data = json.load(fh)
        except FileNotFoundError:
            return []
        except (OSError, ValueError):
            raise Refused("the reset record %s cannot be read" % path) from None
        if not isinstance(data, list) or not all(isinstance(e, dict) and isinstance(e.get("t"), (int, float))
                                                 for e in data):
            raise Refused("the reset record %s is not understood" % path)
        return data

    def history(self):
        data = self._read(self.path)
        if self.spare:
            data = data + [e for e in self._read(self.spare) if e not in data]
        return data

    def _write(self, path, data):
        os.makedirs(os.path.dirname(path) or ".", exist_ok=True)
        try:
            with open(path + ".new", "w", encoding="ascii") as fh:
                json.dump(data[-50:], fh)
                fh.flush()
                os.fsync(fh.fileno())
            os.replace(path + ".new", path)
        except OSError:
            with contextlib.suppress(OSError):
                os.remove(path + ".new")
            raise

    def take(self, owner=False, now=None):
        """Write the reset down BEFORE it happens, or refuse it. The owner's own reset (and a restore) is never
        stopped by the record."""
        now = time.time() if now is None else now
        try:
            self._take(owner, now)
        except (OSError, Refused) as e:
            if not owner:
                if isinstance(e, Refused):
                    raise
                raise Refused("the reset cannot be written down: %s" % type(e).__name__) from None
            print("warning: this reset is not written down: %s" % e, file=sys.stderr)

    def _take(self, owner, now):
        os.makedirs(os.path.dirname(self.path) or ".", exist_ok=True)
        with locked(self.path + ".lock", fcntl.LOCK_EX):
            try:
                data = self.history()
            except Refused:
                if not owner:
                    raise
                with contextlib.suppress(OSError):
                    os.replace(self.path, self.path + ".bad")
                data = []
            if not owner:
                if not self.clock():
                    raise Refused("this Pi's clock is not synchronised, so 24 hours cannot be counted")
                if data and now < max(e["t"] for e in data) - 60:
                    raise Refused("the clock went backwards since the last reset")
                if sum(1 for e in data if now - e["t"] < WINDOW) >= LIMIT:
                    raise Refused("%d hard resets in the last 24 hours already: ask the owner" % LIMIT)
            data.append({"t": now, "by": "owner" if owner else "auto"})
            try:
                self._write(self.path, data)
            except OSError:
                if not self.spare:
                    raise
                self._write(self.spare, data)


def digest_header(challenge, user, password, method, uri, cnonce=None):
    """Authorization header for the plug's SHA-256 digest challenge."""
    fields = urllib.request.parse_keqv_list(urllib.request.parse_http_list(challenge.partition(" ")[2]))
    h = lambda text: hashlib.sha256(text.encode()).hexdigest()
    nc, cnonce = "00000001", cnonce or secrets.token_hex(8)
    response = h(":".join((h("%s:%s:%s" % (user, fields["realm"], password)), fields["nonce"], nc, cnonce,
                           fields.get("qop", "auth"), h("%s:%s" % (method, uri)))))
    return ('Digest username="%s", realm="%s", nonce="%s", uri="%s", algorithm=SHA-256, qop=auth, nc=%s, '
            'cnonce="%s", response="%s"' % (user, fields["realm"], fields["nonce"], uri, nc, cnonce, response))


class Plug:
    def __init__(self, kind, url, password=""):
        split = urllib.parse.urlsplit(url)
        try:
            address = ipaddress.ip_address(split.hostname or "")
        except ValueError:
            raise Refused("HA_PLUG_URL must be the plug's address on the home network, e.g. http://192.168.1.50") from None
        if split.scheme != "http" or not (address.is_private or address.is_loopback):
            raise Refused("HA_PLUG_URL must be http:// and a private address: no cloud")
        if kind not in ("shelly", "tasmota"):
            raise Refused("HA_PLUG_KIND must be shelly or tasmota")
        self.kind, self.base, self.password = kind, url.rstrip("/"), password
        self.opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    def get(self, uri):
        headers = {}
        for attempt in (1, 2):
            try:
                with self.opener.open(urllib.request.Request(self.base + uri, headers=headers), timeout=10) as r:
                    return json.load(r)
            except urllib.error.HTTPError as e:
                challenge = e.headers.get("WWW-Authenticate", "")
                if e.code != 401 or attempt == 2 or not challenge.startswith("Digest"):
                    raise Refused("the plug answered %d" % e.code) from None
                headers["Authorization"] = digest_header(challenge, "admin", self.password, "GET", uri)
            except (OSError, ValueError) as e:
                raise Refused("the plug cannot be reached: %s" % type(e).__name__) from None

    def tasmota(self, command):
        query = {"cmnd": command}
        if self.password:
            query.update(user="admin", password=self.password)
        return self.get("/cm?" + urllib.parse.urlencode(query, quote_via=urllib.parse.quote))

    def is_on(self):
        if self.kind == "shelly":
            return bool(self.get("/rpc/Switch.GetStatus?id=0")["output"])
        return self.tasmota("Power").get("POWER") == "ON"

    def switch(self, on):
        if self.kind == "shelly":
            self.get("/rpc/Switch.Set?id=0&on=%s" % ("true" if on else "false"))
        else:
            self.tasmota("Power On" if on else "Power Off")

    def cycle(self, seconds=OFF_SECONDS, sleep=time.sleep):
        if self.kind == "shelly":
            self.get("/rpc/Switch.Set?id=0&on=false&toggle_after=%d" % seconds)
        else:
            self.tasmota("Backlog Power Off; Delay %d; Power On" % (seconds * 10))
        sleep(seconds + 3)
        if not self.is_on():
            self.switch(True)


def from_settings(conf):
    password = ""
    if conf.get("HA_PLUG_PASSWORD_FILE"):
        try:
            with open(conf["HA_PLUG_PASSWORD_FILE"], encoding="utf-8") as fh:
                password = fh.read().strip()
        except OSError:
            raise Refused("cannot read HA_PLUG_PASSWORD_FILE") from None
    if not password:
        raise Refused("the plug must have a password (HA_PLUG_PASSWORD_FILE)")
    return Plug(conf.get("HA_PLUG_KIND", "shelly"), conf.get("HA_PLUG_URL", ""), password)


def guard_from(conf):
    clock = (lambda: True) if conf.get("HA_CLOCK_CHECK") == "off" else clock_synced
    return Guard(os.path.join(state_dir(conf), "resets.json"), clock,
                 conf.get("HA_REFEREE_SPARE", "/run/ha-referee/resets.json"))


def automatic_reset(conf, sleep=time.sleep):
    """The watchdog's reset: never during a reflash, never of a board someone has switched off."""
    with flash_lock(conf):
        board = from_settings(conf)
        if not board.is_on():
            raise Refused("the plug is switched off: left that way")
        guard_from(conf).take()
        board.cycle(sleep=sleep)


def main(argv=None):
    ap = argparse.ArgumentParser()
    ap.add_argument("action", choices=("status", "cycle", "on", "off"))
    ap.add_argument("--owner", action="store_true")
    ap.add_argument("--apply", action="store_true")
    args = ap.parse_args(argv)
    conf = refconf.settings()
    try:
        guard = guard_from(conf)
        if args.action == "off" and not args.owner:
            raise Refused("leaving the board off is for the owner: add --owner")
        if args.action != "status" and not args.apply:
            print("DRY: would %s the plug at %s. Add --apply." % (args.action, conf.get("HA_PLUG_URL")))
            return 0
        plug = from_settings(conf)
        if args.action == "status":
            recent = [e for e in guard.history() if time.time() - e["t"] < WINDOW]
            print("power %s, %d hard reset(s) in the last 24 hours" % ("on" if plug.is_on() else "OFF", len(recent)))
        elif args.action == "cycle":
            with flash_lock(conf):
                guard.take(owner=args.owner)
                plug.cycle()
            print("power cycled")
        else:
            with flash_lock(conf):
                plug.switch(args.action == "on")
            print("power %s" % args.action)
    except Refused as e:
        print("refused: %s" % e, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
