# Router rules for the agent board (UniFi)

**Nothing here applies these. You do, in the UniFi web page.** UniFi has no config you can paste as a whole, so
each value below is ready to paste into its form. Menu names move between UniFi versions; the wording here is for
Network 9 and later with zone-based firewall rules.

These are the locks the agent cannot remove. On the board it has sudo and can drop the board's own firewall.

## 0. Your values (fill in once)

| Name | Value | What it is |
| --- | --- | --- |
| `ROCK` | `10.40.0.10` | the board (give it a fixed address) |
| `MS02` | ______ | the model host's LAN address |
| `PI` | ______ | the referee |
| `MAC` | ______ | your computer |
| `WG_PORT` | `51820` | the WireGuard UDP port on MS-02 |

## 1. A network of its own

Settings → Networks → New:

- Name `Agent`, VLAN ID `40`, subnet `10.40.0.0/24`
- IPv6: **None**
- Multicast DNS: **Off**. UPnP: **Off**.
- Settings → Security → Zones → New zone `Agent`, containing only this network.
- The switch port the board is on: native network `Agent`, tagged networks **Block all**. No Wi-Fi network uses it.

## 2. Lists to paste (Settings → Profiles, or Network Objects)

IP list `Agent-never`:

```
0.0.0.0/8
10.0.0.0/8
100.64.0.0/10
169.254.0.0/16
172.16.0.0/12
192.0.0.0/24
192.168.0.0/16
198.18.0.0/15
224.0.0.0/4
240.0.0.0/4
```

Port list `Web`: `80,443`. Port list `Names`: `53,853`.

## 3. Rules, in this order

| # | Name | Action | From | To | Protocol, port |
| --- | --- | --- | --- | --- | --- |
| 1 | agent-tunnel | Allow | `ROCK` | `MS02` | UDP `WG_PORT` |
| 2 | agent-names | Allow | `ROCK` | `9.9.9.9` | TCP 853 |
| 3 | agent-no-other-names | Block, log | zone Agent | any | TCP+UDP `Names` |
| 4 | agent-no-home | Block, log | zone Agent | IP list `Agent-never` | all |
| 5 | agent-no-internal | Block, log | zone Agent | zone Internal (and every other local zone, VPN included) | all |
| 6 | agent-no-router | Block, log | zone Agent | zone Gateway | all |
| 7 | agent-web | Allow | zone Agent | zone External | TCP `Web` |
| 8 | agent-clock | Allow | zone Agent | zone External | UDP 123 |
| 9 | agent-rest | Block, log | zone Agent | any | all |

Rule 6 is what keeps the board off the router's pages **and off your home's public (WAN) address**, which belongs
to the router; UniFi needs no copy of the address, so it cannot go stale. Keep the automatic DHCP allow rule that
UniFi adds for the network.

## 4. The only ways in

| # | Name | Action | From | To | Protocol, port |
| --- | --- | --- | --- | --- | --- |
| 10 | referee-in | Allow, with "allow return traffic" | `PI` | `ROCK` | TCP 22 |
| 11 | owner-in | Allow, with "allow return traffic" | `MAC` | `ROCK` | TCP 22 |
| 12 | nothing-else-in | Block | any | zone Agent | all |

Port forwards: **none** may point at the board.

## 5. Slow uploads, and be told about big ones

1. Cap the speed for the **whole Agent network or the board's switch port**, not for the client: the agent has
   sudo and can change the board's MAC address, or add a second one. Upload **5 Mbps**. On that switch port also
   turn on **MAC address restriction** (port security) with the board's address only.
2. Alarm: UniFi has no "this device uploaded too much" alert, so the Pi does it (`pi5-referee/upload-alarm.py`).
   In UniFi make a **read-only** local admin, create its API key, put the key in `/etc/ha-referee/unifi.key` on
   the Pi, and fill `HA_UNIFI_URL`, `HA_UNIFI_CERT_SHA256`, `HA_BOARD_MAC`, `HA_UNIFI_SWITCH_MAC` and
   `HA_UNIFI_SWITCH_PORT` in `/etc/ha-referee.env`. It counts the switch port, which the board cannot change. It alerts
   above 200 MB in an hour. Add a rule allowing `PI` to the controller's port 443 if the Pi's network needs one.
   **Not yet tried against a real controller:** upload a 300 MB test file from the board once and see the alert.

## 6. What these rules cannot do

- **See inside the tunnel.** MS-02 must restrict the tunnel itself: `root/install-gate.sh` does that (only the
  gate answers; nothing is forwarded).
- **See inside TLS.** A root agent can skip the board's proxy and connect to a shared front end naming one of your
  public hostnames. **Every public hostname of yours must require sign-in** (Cloudflare Access or the service's
  own). Check this before switch-on.
- **Stop data leaving.** The board may use the web, so it can send out anything it knows.

## 7. Check them

With the board on the Agent port and **its own** firewall off, run on the board:

```
sudo home-agent/root/install-bare.sh --apply switch-off              # the agent first: never without the walls
sudo systemctl stop home-agent-wan.timer home-agent-walls
sudo /usr/local/lib/home-agent/host/net-isolation-test.sh            # must end in RESULT PASS
sudo systemctl start home-agent-walls home-agent-wan.timer
```

Set `HA_REFEREE_IP`, `HA_OWNER_IP` and `HA_PLUG_IP` in `/etc/home-agent/site.conf` before the install (or run the
install again after changing it): the test fails without them. A PASS is recorded for switch-on, for 24 hours.
Run the check again after any change to these rules or a UniFi update.
