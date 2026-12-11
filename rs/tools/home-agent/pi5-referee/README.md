# The referee (Raspberry Pi 5)

A Pi outside the agent's network. It holds the exam, keeps the board's sudo log, controls the board's power and
can write the board's disks back. The board never has the exam, and can start no connection to the Pi.
Set-up: `install.sh` (dry until `--apply`); hand work: `../HARDWARE-CHECKLIST.md`.

| Tool | What |
| --- | --- |
| `serial-log.py` | keeps every line from the board's debug UART (capped, rotated, flood-limited); every sudo but the routine ones also goes to `alerts.log` |
| `install.sh enrol` | records the board's ssh host key; the watchdog and the exam trust no other |
| `plug.py` | smart plug on the home network, no cloud; at most 2 automatic resets in 24 hours, written down first |
| `watchdog.py` | resets the board only when this Pi's own probe fails; never during a reflash, never a board you switched off (off until you enable it) |
| `reflash.py` | capture and restore SPI flash and eMMC in recovery mode, checked against `golden.sha256`; a restore needs no free disk space |
| `hid-gadget.sh` | the Pi's USB-C as a keyboard and nothing else; detached by default |
| `upload-alarm.py` | alert when the board's switch port carries more than a set amount an hour, or another machine joins the Agent network (UniFi) |
| `exam.sh` | sit the exam against the board; the Pi connects in and reads the answers back itself |

Keyboard video (HDMI capture, PiKVM) is not part of this kit.

## What is not here

- **Self-improvement on the board.** `improve.py cycle` refuses: restoring the whole board between attempts takes
  too long and has not been tried. Only `exam.sh` (score) runs.
- **Trust.** The exam's answers and the proxy log come from a machine whose administrator is the agent. A score
  from the board is a report, not a proof.
- **NVMe.** Recovery mode writes eMMC, SD and SPI flash, never NVMe. **Fit none** (nor a USB disk or SD card):
  whatever is on it survives a restore. Wiping it from here is not possible, so the drive is left out rather than
  trusted. The eMMC's two small hardware boot partitions are not captured either (the RK3588 does not boot them).
