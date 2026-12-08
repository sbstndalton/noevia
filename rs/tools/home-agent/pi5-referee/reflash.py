#!/usr/bin/env python3
"""Copy the board's disks out, and write them back, from this Pi over USB with the board in Rockchip recovery
("Maskrom") mode. Nothing on the board takes part, so it works however badly the board has been changed.

  reflash.py fetch-loader                 download the recovery loader and check it
  reflash.py capture [--apply]            read SPI flash and eMMC into HA_GOLDEN_DIR, write golden.sha256
                                          (an existing golden copy is only overwritten with --replace-golden)
  reflash.py verify                       check the golden files against golden.sha256
  reflash.py restore [--apply --yes-erase-the-board]   verify, then write them back and read them back
Without --apply nothing is touched. Never run by a timer or by the watchdog: only you start it.

The cable stays plugged in, and a running board could pose as a keyboard or network card over it. So the Pi's
USB port for the board (HA_BOARD_USB_PORT) is blocked (install.sh), and is let in here only after this Pi has
itself forced the board into recovery mode, where the board's own system is not running.

Capture once, after setting the board up and BEFORE switching the agent on, and copy the printed hash lines into
git on your computer. The Rockchip tools write eMMC, SD and SPI flash, not NVMe: the board must have NO NVMe
drive, USB disk or SD card fitted, or what is on it survives the restore. A restore needs no free disk space: it
reads back in pieces into memory (HA_SCRATCH_DIR), so a full disk cannot stop it."""

import argparse
import hashlib
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import plug  # noqa: E402
import refconf  # noqa: E402

HERE = os.path.dirname(os.path.abspath(__file__))
SPI_SECTORS = 32768  # 16 MiB
CHUNK_SECTORS = 131072  # 64 MiB: the read-back goes through memory this much at a time
EMMC, SPINOR = "1", "9"
FILES = ("loader.bin", "spi.img", "system.img")
Refused = plug.Refused


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def pinned(name):
    with open(os.path.join(HERE, "loader.pin"), encoding="ascii") as fh:
        for line in fh:
            if line.startswith(name + "="):
                return line.strip().partition("=")[2]
    raise Refused("loader.pin has no " + name)


def tool(*args, timeout=None):
    try:
        out = subprocess.run(args, capture_output=True, text=True, timeout=timeout)
    except (OSError, subprocess.SubprocessError) as e:
        raise Refused("%s did not run: %s" % (args[0], type(e).__name__)) from None
    if out.returncode != 0:
        raise Refused("%s failed: %s" % (" ".join(args[:3]), (out.stderr or out.stdout).strip()[:200]))
    return out.stdout


def flasher(*args):
    return tool("rkdeveloptool", *args)


def vendor_only(descriptors):
    """True if every interface in a device's USB descriptors is vendor-specific (class ff), as Rockchip's recovery
    device is. A board posing as a keyboard, network card or disk offers other classes."""
    at, interfaces = 0, 0
    while at + 2 <= len(descriptors):
        length, kind = descriptors[at], descriptors[at + 1]
        if length < 2 or at + length > len(descriptors):
            return False
        if kind == 4:  # an interface
            if length < 9 or descriptors[at + 5] != 0xFF:
                return False
            interfaces += 1
        at += length
    return interfaces > 0 and at == len(descriptors)


class Board:
    def __init__(self, conf, golden, loader_sha=None, sleep=time.sleep):
        self.conf, self.golden, self.sleep = conf, golden, sleep
        self.loader_sha = loader_sha or pinned("LOADER_SHA256")

    def path(self, name):
        return os.path.join(self.golden, name)

    def check_loader(self):
        if not os.path.isfile(self.path("loader.bin")) or sha256(self.path("loader.bin")) != self.loader_sha:
            raise Refused("%s is missing or not the pinned loader (reflash.py fetch-loader)" % self.path("loader.bin"))

    def verify(self):
        """{name: hash} for the three files, only if all of them match golden.sha256."""
        try:
            with open(self.path("golden.sha256"), encoding="ascii") as fh:
                listed = dict(reversed(m.groups()) for m in
                              (re.fullmatch(r"([0-9a-f]{64})  (\S+)", line.strip()) for line in fh) if m)
        except OSError:
            raise Refused("no golden.sha256 in %s" % self.golden) from None
        self.check_loader()
        for name in FILES:
            if name not in listed:
                raise Refused("golden.sha256 does not list " + name)
            if not os.path.isfile(self.path(name)) or sha256(self.path(name)) != listed[name]:
                raise Refused("%s does not match golden.sha256: nothing will be written" % name)
        return listed

    def usb(self, name):
        port = self.conf.get("HA_BOARD_USB_PORT", "")
        if not re.fullmatch(r"\d+-\d+(\.\d+)*", port):
            raise Refused("HA_BOARD_USB_PORT is not set (the Pi USB port the board's cable is in, e.g. 2-1)")
        return os.path.join(self.conf.get("HA_USB_SYSFS", "/sys/bus/usb/devices"), port, name)

    def allow(self, allowed):
        try:
            with open(self.usb("authorized"), "w") as fh:
                fh.write("1" if allowed else "0")
        except FileNotFoundError:
            if allowed:
                raise Refused("nothing is plugged into the board's USB port") from None

    def let_in(self):
        """Wait for a Rockchip device on the board's port, then let the Pi talk to it."""
        for _ in range(60):
            try:
                with open(self.usb("idVendor"), encoding="ascii") as fh:
                    if fh.read().strip() == "2207":
                        break
            except OSError:
                pass
            self.sleep(1)
        else:
            raise Refused("the board did not appear in recovery mode: check the USB cable and the button wires")
        # Checked BEFORE it is let in: the vendor number alone is whatever the board's system says it is.
        try:
            with open(self.usb("descriptors"), "rb") as fh:
                offered = fh.read()
        except OSError:
            offered = b""
        if not vendor_only(offered):
            raise Refused("the device on the board's port offers more than Rockchip's recovery interface: not let in")
        self.allow(True)

    def recovery(self):
        """Hold the recovery button (GPIO), power-cycle, wait for the board to show up, release."""
        pin = self.conf.get("HA_MASKROM_GPIO", "17")
        if not pin.isdigit():
            raise Refused("HA_MASKROM_GPIO must be a pin number")
        self.usb("authorized")  # settings first, so a mistake stops before the power is touched
        socket = plug.from_settings(self.conf)
        self.allow(False)
        tool("pinctrl", "set", pin, "op", "dh", timeout=20)
        try:
            plug.guard_from(self.conf).take(owner=True)
            socket.cycle(sleep=self.sleep)
            self.let_in()
            if "Maskrom" not in flasher("ld"):
                raise Refused("the board is not in recovery mode")
        finally:
            tool("pinctrl", "set", pin, "op", "dl", timeout=20)
        flasher("db", self.path("loader.bin"))
        self.sleep(3)
        self.let_in()  # the loader shows up as a new device on the same port

    def emmc_sectors(self):
        found = re.search(r"Flash Size:\s*(\d+)\s*Sectors", flasher("rfi"))
        if not found or int(found.group(1)) <= SPI_SECTORS:
            raise Refused("could not read the size of the eMMC")
        return int(found.group(1))

    def capture(self, sectors=None, replace=False):
        if os.path.exists(self.path("golden.sha256")) and not replace:
            raise Refused("there is already a golden copy in %s. Overwrite it only with a board you know is clean, "
                          "with --replace-golden" % self.golden)
        self.check_loader()
        with plug.flash_lock(self.conf, writing=True):
            try:
                return self._capture(sectors)
            finally:
                self.allow(False)

    def _capture(self, sectors):
        self.recovery()
        for name, storage, count in (("spi.img", SPINOR, SPI_SECTORS), ("system.img", EMMC, sectors)):
            flasher("cs", storage)
            count = count or self.emmc_sectors()
            self.room_for(count * 512)
            flasher("rl", "0", str(count), self.path(name + ".part"))
            if os.path.getsize(self.path(name + ".part")) != count * 512:
                raise Refused("%s is shorter than asked for" % name)
        for name in ("spi.img", "system.img"):
            os.replace(self.path(name + ".part"), self.path(name))
        lines = "".join("%s  %s\n" % (sha256(self.path(n)), n) for n in FILES)
        with open(self.path("golden.sha256"), "w", encoding="ascii") as fh:
            fh.write(lines)
        flasher("rd")
        return lines

    def room_for(self, size):
        if shutil.disk_usage(self.golden).free < size + (1 << 30):
            raise Refused("this Pi needs %d GB free in %s" % ((size >> 30) + 2, self.golden))

    def scratch(self):
        """Memory-backed space for the read-back, checked before the board is touched."""
        folder = self.conf.get("HA_SCRATCH_DIR", "/dev/shm")
        try:
            free = shutil.disk_usage(folder).free
        except OSError:
            raise Refused("HA_SCRATCH_DIR %s cannot be used" % folder) from None
        if free < CHUNK_SECTORS * 512:
            raise Refused("the read-back needs %d MB free in %s" % (CHUNK_SECTORS >> 11, folder))
        return folder

    def read_back(self, sectors):
        """The hash of the first `sectors` of the chosen storage."""
        digest = hashlib.sha256()
        with tempfile.TemporaryDirectory(dir=self.scratch(), prefix="ha-readback-") as folder:
            piece = os.path.join(folder, "piece")
            for start in range(0, sectors, CHUNK_SECTORS):
                count = min(CHUNK_SECTORS, sectors - start)
                flasher("rl", str(start), str(count), piece)
                if os.path.getsize(piece) != count * 512:
                    raise Refused("the read-back is shorter than asked for: the board stays in recovery mode")
                with open(piece, "rb") as fh:
                    for chunk in iter(lambda: fh.read(1 << 20), b""):
                        digest.update(chunk)
                os.remove(piece)
        return digest.hexdigest()

    def restore(self):
        listed = self.verify()  # before the board is touched
        self.scratch()  # the read-back needs it; the disk may be full
        with plug.flash_lock(self.conf, writing=True):
            try:
                self._restore(listed)
            finally:
                self.allow(False)

    def _restore(self, listed):
        self.recovery()
        for name, storage in (("spi.img", SPINOR), ("system.img", EMMC)):
            flasher("cs", storage)
            flasher("wl", "0", self.path(name))
            if self.read_back(os.path.getsize(self.path(name)) // 512) != listed[name]:
                raise Refused("%s read back differently from what was written: the board stays in recovery mode" % name)
        flasher("rd")


def main(argv=None):
    ap = argparse.ArgumentParser()
    ap.add_argument("action", choices=("fetch-loader", "capture", "verify", "restore"))
    ap.add_argument("--apply", action="store_true")
    ap.add_argument("--yes-erase-the-board", action="store_true")
    ap.add_argument("--replace-golden", action="store_true")
    ap.add_argument("--sectors", type=int, help="capture only this much of the eMMC")
    args = ap.parse_args(argv)
    conf = refconf.settings()
    golden = conf.get("HA_GOLDEN_DIR", "/var/lib/ha-referee/golden")
    try:
        if args.action == "fetch-loader":
            os.makedirs(golden, mode=0o700, exist_ok=True)
            tool("curl", "-fsSL", "-o", os.path.join(golden, "loader.bin"), pinned("LOADER_URL"), timeout=600)
            Board(conf, golden).check_loader()
            print("loader ready")
            return 0
        board = Board(conf, golden)
        if args.action == "verify":
            board.verify()
            print("golden files match golden.sha256 (compare that file with the copy in git too)")
        elif not args.apply:
            if args.action == "restore":
                board.verify()
            print("DRY: would put the board in recovery mode and %s %s. Add --apply." % (
                "read it into" if args.action == "capture" else "ERASE it and write back", golden))
        elif args.action == "capture":
            os.makedirs(golden, mode=0o700, exist_ok=True)
            lines = board.capture(args.sectors, args.replace_golden)
            print("captured. Copy these lines into git on your computer:\n" + lines, end="")
        else:
            if not args.yes_erase_the_board:
                raise Refused("this erases the board: add --yes-erase-the-board")
            board.restore()
            print("restored, read back and checked; the board is restarting")
    except Refused as e:
        print("refused: %s" % e, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
