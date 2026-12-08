# What you have to do by hand

Nothing here switches the agent on until the last step. Do them in order.

## Buy, if you do not have them

1. An **eMMC module** for the ROCK 5B (64 GB). The system goes on it, so the Pi can wipe and restore the board by
   itself. **Do not fit an NVMe drive** (or leave a USB disk or SD card in): the Pi cannot wipe it, so anything the
   agent put there would survive a "clean" restore. The install refuses while one is there.
2. A microSD card for the ROCK (16 GB or more), and **256 GB for the Pi**: a large microSD card or an SSD on the
   Pi's PCIe slot, **not a USB drive**. The Pi keeps a full copy of the ROCK's eMMC and needs as much again to
   check a restore.
3. A **USB-to-serial adapter, 3.3 V**, that does 1,500,000 baud (CP2102N or FT232 type), and 3 jumper wires.
4. A **USB data cable** from the ROCK's recovery (OTG) port to the Pi. Look up which port that is for your board
   revision in Radxa's guide; on the ROCK 5B it is usually a USB 3 Type-A port, so you need an A-to-A cable.
5. One **optocoupler** (PC817), one 330 ohm resistor, thin wire: lets the Pi "press" the recovery button.
6. A **smart plug with a local API**: Shelly Plug US (Gen2 or later), or any Tasmota plug.
7. Nothing for Wi-Fi or Bluetooth: **do not fit a radio card** to the ROCK.

## Router and plug

8. Make the `Agent` network and its rules: `router-vlan-rules.md`. Do not move any cable yet.
9. Set up the smart plug: give it a **password**, **turn its cloud off**, set "power on after power cut" to
   **On**, give it a fixed address. Plug **only the ROCK's charger** into it. Never the Pi.

## The Pi (the referee)

10. Put Raspberry Pi OS Lite (64-bit) on it, connect it to your normal network by cable, give it a fixed address.
11. Copy the `tools/home-agent` folder to it. Run `sudo pi5-referee/install.sh install` (it only shows the plan),
    then edit `/etc/ha-referee.env`, put the plug's password in `/etc/ha-referee/plug.password`
    (`sudo chown root:ha-referee`, `sudo chmod 640`), then run it again with `--apply` and reboot.
12. Check: `sudo /usr/local/lib/ha-referee/pi5-referee/plug.py status` says the power is on.

## The ROCK

13. On your Mac: `rock5b/get-image.sh` downloads the system image and checks it. Write it to the microSD card
    (balenaEtcher or Raspberry Pi Imager, "use custom").
14. Fit the eMMC module, **no NVMe drive**. Put the card in. Connect the network cable to your **normal**
    network for now. Power it. Log in once (`ssh root@...`, password `1234`), set a new root password and make
    your own user with a password when it asks.
15. Copy the folder to it **without the exam** (`loop/`, `tests/`), and your Mac's public ssh key and the Pi's
    (`/var/lib/ha-referee/id_ed25519.pub`):
    `rsync -a --exclude loop/ --exclude tests/ tools/home-agent mac.pub referee.pub YOU@ROCK:`
    The agent has sudo: an exam it can read measures nothing. The install refuses if `loop/` is there.
16. Move the system to the eMMC: `sudo home-agent/rock5b/disk.sh --device /dev/mmcblk0` shows the plan
    (check with `lsblk` that this is the eMMC, not the card), then add `--apply --erase /dev/mmcblk0`.
    Power off, **take the card out**, power on.
17. The tunnel to MS-02: fill in `rock5b/wg-ha.board.example` (on the board) and `rock5b/wg-ha.ms02.example`
    (on MS-02). On the board start it (`systemctl enable --now wg-quick@wg-ha`). **On MS-02 only write the file:**
    step 18 starts it, behind its firewall.
18. The model gate on MS-02 (**this changes the production host; your decision**): make one key with
    `openssl rand -hex 32`. On MS-02 put `rock THEKEY` in `/etc/home-agent-edge/client.key` (root, mode 600), put
    `HA_PAUSE_FLAGS_RELEASE=` (the running release's `runs/PAUSED` file) in `/etc/home-agent-edge/site.conf`, and
    run `root/install-gate.sh --listen 10.77.0.1:18098 --board 10.77.0.2 install` (add `--apply` to do it). The
    tunnel now exists only with its firewall: a guard reloads the rules or takes the tunnel down if they vanish.
    On the board put just the key in `/etc/home-agent/gate.key` (root, mode 600).
    To undo it all: `root/install-gate.sh --apply rollback` (stops the tunnel, revokes the key), then delete
    `/etc/wireguard/wg-ha.conf` on MS-02.
19. On the board, `/etc/home-agent/site.conf`:
    `HA_GATE_IP=10.77.0.1`, `HA_WG_ENDPOINT=MS02_ADDRESS:51820`, `HA_WG_ADDR=10.77.0.2`, and the addresses the
    router test must find closed: `HA_REFEREE_IP=` (the Pi), `HA_OWNER_IP=` (your Mac), `HA_PLUG_IP=`.
    And `sudo cp referee.pub /etc/home-agent/referee.pub`.
20. Set up the board: `sudo home-agent/rock5b/provision.sh --owner YOU --owner-key mac.pub all` shows the plan;
    add `--apply` after `all` looks right. The agent is installed and **OFF**.
    Optional: `--with-npu`, and `--with-embedder EMBEDDER.gguf` (copy MS-02's embedder weights file; its sha256 must match `EMBED_MODEL_SHA256` in `rock5b/pins.conf`; the
    embedder program is compiled on the board, which takes a while).

## Wires between the Pi and the ROCK (both powered off)

21. Serial: ROCK 40-pin header **pin 8** → adapter RXD, **pin 10** → adapter TXD, **pin 6** → adapter GND. Do not
    connect the adapter's power pin. Adapter into the Pi.
22. Recovery button: Pi **GPIO 17** (pin 11) → 330 ohm → optocoupler input +, optocoupler input − → Pi ground
    (pin 9). Optocoupler output across the two contacts of the ROCK's recovery (maskrom) button.
23. USB cable, **only before the agent has ever been switched on**:
    1. Plug the ROCK's OTG port into a Pi USB port. Power the ROCK on while holding its recovery button.
    2. On the Pi run `dmesg | tail` and note the port number of the new device (like `2-1`). Unplug the cable.
    3. Put the number in `HA_BOARD_USB_PORT` in `/etc/ha-referee.env`, run the Pi's `install.sh --apply install`
       again and reboot the Pi. The Pi now ignores that port unless it has put the board in recovery mode itself.
    4. Plug the cable back into **the same** Pi port.
24. (Optional) Keyboard from the Pi: Pi's USB-C port → a ROCK USB port. The Pi then needs power another way (PoE
    HAT, or a USB-C power/data splitter). Skip it if you do not need it; the serial wire already gives a console.

## Before switching on

25. Check that no NVMe drive, USB disk or SD card is in the ROCK. On the Pi: `sudo .../reflash.py fetch-loader`,
    then `reflash.py capture --apply`. (It will not overwrite this copy again without `--replace-golden`.) Copy the three hash lines it
    prints into git on your Mac. This is the clean image you can always go back to. It can take over an hour.
26. Test going back once: `reflash.py restore --apply --yes-erase-the-board`. The board must start again.
    **After any restore that follows a switch-on, change every secret the agent could have read:** a new board key
    in MS-02's `client.key` and the board's `gate.key` (re-run step 18's installer), a new WireGuard key pair on
    the board (and its public key on MS-02), and delete `/var/lib/home-agent/keys/api.key` and
    `/etc/home-agent/embed.key` before re-running the install. The restore brings the old ones back.
27. Cut and restore power 20 times with `plug.py cycle --owner --apply`; it must start every time.
28. Move the ROCK's network cable to the **Agent** port. Run the router check at the end of
    `router-vlan-rules.md`: it must say PASS. It leaves a dated record; **switch-on refuses without one from the
    last 24 hours, or if the board is not on the Agent network.**
    Then record the board's ssh key on the Pi. On the board:
    `ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub`; on the Pi, with that value:
    `sudo pi5-referee/install.sh --apply --fingerprint SHA256:... enrol`.
29. Make sure every public web address of yours asks for sign-in.
30. After the security review: `sudo home-agent/root/install.sh --apply --profile rock5b switch-on`.
    Watch `/var/lib/ha-referee/serial/alerts.log` on the Pi (every sudo the agent runs is there; `HA_ALERT_CMD` in
    `/etc/ha-referee.env` sends them on). To stop it from the Pi: `plug.py off --owner --apply`
    (the watchdog leaves a switched-off board off).
31. Then, if you want the watchdog and the upload alarm:
    `sudo systemctl enable --now ha-referee-watchdog ha-referee-upload`.
