"""The referee's settings (/etc/ha-referee.env, KEY=VALUE lines, overridden by the environment), its size-capped
logs and its alerts. Nothing here raises on a full disk: the sudo log, the watchdog and a restore carry on."""

import os
import subprocess
import sys
import threading
import time

ALERT_BYTES, ALERT_KEEP = 16 << 20, 4
COMMAND_EVERY = 60
_command = {"next": 0.0, "held": 0}


def settings(path=None):
    path = path or os.environ.get("HA_REFEREE_CONF", "/etc/ha-referee.env")
    out = {}
    try:
        with open(path, encoding="utf-8") as fh:
            for line in fh:
                name, sep, value = line.strip().partition("=")
                if sep and not name.startswith("#"):
                    out[name] = value.strip().strip('"')
    except FileNotFoundError:
        pass
    out.update({k: v for k, v in os.environ.items() if k.startswith("HA_")})
    if not out.get("HA_AGENT") and out.get("HA_BOARD_IP"):
        out["HA_AGENT"] = "ssh:ha-referee@" + out["HA_BOARD_IP"]
    return out


class Ring:
    """An append-only log that never grows past max_bytes in each of 1 + keep files."""

    def __init__(self, path, max_bytes, keep):
        self.path, self.max_bytes, self.keep = path, max_bytes, keep

    def _rotate(self):
        for n in range(self.keep - 1, 0, -1):
            if os.path.exists("%s.%d" % (self.path, n)):
                os.replace("%s.%d" % (self.path, n), "%s.%d" % (self.path, n + 1))
        if self.keep:
            os.replace(self.path, self.path + ".1")
        else:
            os.remove(self.path)

    def _drop_oldest(self):
        for n in range(self.keep, 0, -1):
            try:
                os.remove("%s.%d" % (self.path, n))
                return True
            except OSError:
                pass
        return False

    def write(self, text):
        """True when the line is in the file. A full disk gives up the oldest part first, then returns False."""
        data = text.encode("utf-8", "replace")
        for _ in range(self.keep + 1):
            try:
                try:
                    if os.path.getsize(self.path) + len(data) > self.max_bytes:
                        self._rotate()
                except FileNotFoundError:
                    pass
                with open(self.path, "ab", buffering=0) as fh:
                    if fh.write(data) == len(data):
                        return True
            except OSError:
                pass
            if not self._drop_oldest():
                break
        return False


def stamp(text):
    return "%s ALERT %s\n" % (time.strftime("%FT%TZ", time.gmtime()), text)


def _run(command, line):
    try:
        subprocess.run([command, line], timeout=60, check=False)
    except (OSError, ValueError, subprocess.SubprocessError):
        pass


def alert(conf, line, say=None, clock=time.monotonic):
    """One stamped line to the journal, alerts.log and HA_ALERT_CMD (at most one call a minute, never waited
    for). Returns the thread calling the command, if one was started."""
    say = say or sys.stdout
    try:
        say.write(line if line.startswith("ALERT ") or " ALERT " in line else "ALERT " + line)
        say.flush()
    except (OSError, ValueError):
        pass
    folder = conf.get("HA_SERIAL_DIR", "/var/lib/ha-referee/serial")
    Ring(os.path.join(folder, "alerts.log"), ALERT_BYTES, ALERT_KEEP).write(line)
    if not conf.get("HA_ALERT_CMD"):
        return None
    if clock() < _command["next"]:
        _command["held"] += 1
        return None
    text = line.strip() + (" (and %d more in alerts.log)" % _command["held"] if _command["held"] else "")
    _command["next"], _command["held"] = clock() + COMMAND_EVERY, 0
    thread = threading.Thread(target=_run, args=(conf["HA_ALERT_CMD"], text), daemon=True)
    thread.start()
    return thread
