#!/usr/bin/env python3
"""On the referee: keep what the agent board writes to its serial line (every sudo, before it runs).

  serial-log.py DIRECTORY < /dev/ttyUSB0
Every line goes to serial.log with THIS machine's time. Every sudo line also goes to alerts.log, with no
exceptions: a "routine" allow-list matched on text can be dressed up (sudo VAR=... /usr/bin/true). Plain pattern matching, no model. The kernel's own messages share the
wire and raise nothing.

The board can write anything here, as fast as the wire goes, so the log cannot be allowed to fill this Pi: the
files are capped and rotated, and what arrives faster than a person's commands ever would is dropped and reported
as a FLOOD. A flood can therefore hide a later command, but not quietly. The board cannot take back what has
already arrived.
"""

import os
import re
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import refconf  # noqa: E402

MAX_LINE = 4000
LOG_BYTES, LOG_KEEP = 64 << 20, 8
# Bytes a second, and how much may come at once. Sudo lines have their own allowance: boot messages or junk
# cannot use it up.
SUDO_RATE, OTHER_RATE, BURST = 2048, 1024, 4 << 20
FLOOD_EVERY = 60


def clean(raw):
    """One printable line: nothing the board sends may move the cursor or hide text."""
    text = raw.decode("utf-8", "replace").rstrip("\r\n")
    return "".join(c if c.isprintable() else "?" for c in text)[:MAX_LINE]


class Allowance:
    def __init__(self, rate, burst, clock):
        self.rate, self.burst, self.clock = rate, burst, clock
        self.left, self.then = float(burst), clock()

    def take(self, size):
        now = self.clock()
        self.left, self.then = min(self.burst, self.left + (now - self.then) * self.rate), now
        if size > self.left:
            return False
        self.left -= size
        return True


def keep(directory, stream, now=time.gmtime, say=sys.stdout, conf=None, clock=time.monotonic,
         log_bytes=LOG_BYTES, log_keep=LOG_KEEP, burst=BURST):
    conf = {**(conf or refconf.settings()), "HA_SERIAL_DIR": directory}
    log = refconf.Ring(os.path.join(directory, "serial.log"), log_bytes, log_keep)
    allowances = {True: Allowance(SUDO_RATE, burst, clock), False: Allowance(OTHER_RATE, burst, clock)}
    dropped, lost, told = 0, 0, {"flood": None, "disk": None}
    sudo, tail = False, b""  # is the line being read a sudo line; the end of its last piece
    whole = True

    def report(kind, text):
        if told[kind] is None or clock() - told[kind] >= FLOOD_EVERY:
            told[kind] = clock()
            line = refconf.stamp(text)
            log.write(line)
            refconf.alert(conf, line, say)
            return True
        return False

    while True:
        raw = stream.readline(MAX_LINE)
        if not raw:
            break
        # A long line arrives in pieces: what the first one was, the rest are too.
        started = whole
        sudo = (not started and sudo) or b"COMMAND=" in (tail + raw)
        whole, tail = raw.endswith(b"\n"), b"" if raw.endswith(b"\n") else raw[-8:]
        text = clean(raw)
        if not text:
            continue
        line = "%s %s\n" % (time.strftime("%FT%TZ", now()), text)
        if not allowances[sudo].take(len(line)):
            dropped += 1
            if report("flood", "FLOOD: %d lines dropped from the serial line" % dropped):
                dropped = 0
            continue
        if not log.write(line):
            lost += 1
            if report("disk", "the serial log cannot be written (disk full?): %d lines lost" % lost):
                lost = 0
        if sudo:
            refconf.alert(conf, line, say)
    if dropped:
        told["flood"] = None
        report("flood", "FLOOD: %d lines dropped from the serial line" % dropped)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("usage: serial-log.py DIRECTORY < serial-device")
    keep(sys.argv[1], sys.stdin.buffer)
