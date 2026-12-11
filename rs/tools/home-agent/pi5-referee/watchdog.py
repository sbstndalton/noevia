#!/usr/bin/env python3
"""Power-cycle the agent board when it has stopped answering this Pi's own probe. Only whether it answers counts
(so the board can ask for a reset by going quiet), never more than plug.py's two automatic resets a day, never
during a reflash, never of a board that was switched off at the plug, and never because of a fault in this Pi's own
settings. Off until the owner enables the service."""

import os
import subprocess
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import plug  # noqa: E402
import refconf  # noqa: E402


KNOWN_HOSTS = "/etc/ha-referee/board.known_hosts"


class Misconfigured(Exception):
    """The probe could not be made as it should: say so, and do not reset a board for it."""


def say(text, conf=None):
    line = "%s watchdog %s\n" % (time.strftime("%FT%TZ", time.gmtime()), text)
    if text.startswith("ALERT "):
        refconf.alert(conf if conf is not None else refconf.settings(), line)
    else:
        print(line, end="", flush=True)


def ssh_options(conf):
    """Only the host key recorded at enrolment (install.sh enrol) is believed."""
    return ["-o", "UserKnownHostsFile=" + conf.get("HA_BOARD_KNOWN_HOSTS", KNOWN_HOSTS),
            "-o", "GlobalKnownHostsFile=/dev/null", "-o", "StrictHostKeyChecking=yes"]


def probe(conf):
    """True if the board's referee door answers. A stopped agent ("yes" to paused) still counts: the board is up."""
    target = conf.get("HA_AGENT", "")
    if not target.startswith("ssh:"):
        return True
    if not os.path.isfile(conf.get("HA_BOARD_KNOWN_HOSTS", KNOWN_HOSTS)):
        raise Misconfigured("the board's host key is not recorded: run install.sh enrol")
    try:
        out = subprocess.run(["ssh", "-i", conf.get("HA_AGENT_KEY", ""), "-o", "BatchMode=yes", "-o",
                              "IdentitiesOnly=yes", "-o", "ConnectTimeout=20", *ssh_options(conf), target[4:], "paused"],
                             capture_output=True, text=True, timeout=60)
    except (OSError, subprocess.SubprocessError):
        return False
    if out.returncode == 255 and any(why in out.stderr for why in (
            "Host key verification failed", "Could not resolve hostname")):
        raise Misconfigured("the board's host key or address does not match what is recorded")
    return out.returncode == 0 and out.stdout.strip() in ("yes", "no")


class Watch:
    def __init__(self, check, reset, fails=5, grace=600, say=say, busy=lambda: False, armed=True,
                 first_answer=lambda: None):
        self.check, self.reset, self.fails, self.grace, self.say, self.busy = check, reset, fails, grace, say, busy
        self.armed, self.first_answer = armed, first_answer
        self.missed, self.quiet_until, self.told = 0, 0.0, False

    def _tell(self, text):
        if not self.told:
            self.say(text)
            self.told = True

    def tick(self, now):
        if self.busy():  # being reflashed: and give it time to start afterwards
            self.missed, self.quiet_until = 0, now + self.grace
            return None
        try:
            answered = self.check()
        except Misconfigured as e:
            self.missed = 0
            self._tell("ALERT the watchdog cannot watch the board: %s" % e)
            return "misconfigured"
        if answered:
            self.missed, self.told = 0, False
            if not self.armed:
                self.armed = True
                self.first_answer()
            return None
        if now < self.quiet_until:
            return None
        self.missed += 1
        if self.missed < self.fails:
            return None
        if not self.armed:
            self._tell("ALERT the board has never answered this watchdog: not reset")
            return "unarmed"
        try:
            self.reset()
        except plug.Refused as e:
            self._tell("ALERT the board does not answer and was NOT reset: %s" % e)
            return "refused"
        except Exception as e:  # whatever it is, the watchdog stays up and says so
            self._tell("ALERT the board does not answer and the reset failed: %s" % type(e).__name__)
            return "failed"
        self.say("ALERT the board did not answer %d times: power cycled" % self.missed)
        self.missed, self.quiet_until = 0, now + self.grace
        return "reset"


def main():
    conf = refconf.settings()
    answered = os.path.join(plug.state_dir(conf), "probe-ok")

    def remember():
        try:
            with open(answered, "w"):
                pass
        except OSError:
            pass

    watch = Watch(lambda: probe(conf), lambda: plug.automatic_reset(conf), int(conf.get("HA_WATCH_FAILS", "5")),
                  say=lambda text: say(text, conf), busy=lambda: plug.flashing(conf),
                  armed=os.path.exists(answered), first_answer=remember)
    while True:
        watch.tick(time.time())
        time.sleep(int(conf.get("HA_WATCH_SECONDS", "60")))


if __name__ == "__main__":
    main()
