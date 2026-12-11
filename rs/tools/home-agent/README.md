# Home agent

The owner's personal agent: Hermes on the home model, with its own computer, a browser, full control of its own
harness, and a self-improvement loop. It is separate from Noevia and from Noevia's per-account Hermes.

**State: built and tried without root on the host; not installed, not switched on, self-improvement off.**
Switch-on waits for an independent security review.

**Setting up the real boards:** `HARDWARE-CHECKLIST.md` (what to do by hand), `rock5b/` (the ROCK 5B kit),
`pi5-referee/` (the Pi kit), `router-vlan-rules.md` (the router). Every script there is a dry run until `--apply`.

## Two kinds of install

| | `conf/rock5b.conf` (the always-on host) | `conf/ms02.conf` (test bed) |
|---|---|---|
| Machine | Radxa ROCK 5B 8 GB, **bare metal** | a VM on ms02 (QEMU, `restrict=on`) |
| Agent is | user `hermes` **with sudo** | root inside its VM |
| Walls the agent cannot remove | router VLAN rules, model gate on the router host, referee | all of them (they are outside the VM) |
| Walls the agent can remove | the board's nftables rules, proxy, sudo log | none |
| Model path | WireGuard to `model-gate.py` on the router host, with the board's own key | unix socket to `model-gate.py` on the same host |
| Exam | on the referee; only `score` works (no snapshots) | on the same host, full cycle (testing only) |

**Bare metal is the owner's decision, with the risk accepted:** nothing on the board is out of the agent's reach.
A web page that tricks it can have it remove the board's walls with sudo. What still holds then is off the board.

## The always-on host (rock5b)

```
referee (Pi)              router VLAN                   board (bare metal)                 router host (ms02)
┌──────────────┐  serial  ┆                            ┌──────────────────────────┐        ┌───────────────────┐
│ sudo log     │◄─────────┼────────────────────────────┤ hermes (sudo), browser   │ WireGu │ model-gate.py     │
│ exam, judge  │──ssh────►┆ deny home, allow web, ───► │ egress-proxy.py 127.0.0.1├───────►│  board's key,     │
└──────────────┘          ┆ tunnel, one resolver       │ nftables (speed bump)    │        │  loaded model only │
                          ┆                            └──────────────────────────┘        │  ─► router :18000 │
                                                                                           └───────────────────┘
```

| Wall | Where | Can the agent remove it with sudo? |
|---|---|---|
| No LAN, tailnet, WAN address, IPv6 or other resolver | router VLAN: `router-vlan-rules.md` (**not applied**) | no |
| Only the gate port answers through the tunnel; nothing is forwarded. No firewall table, no tunnel | router host: `root/install-gate.sh`, `host/edge-guard.sh` | no |
| Model path cannot load, unload or swap models; the router key never reaches the board | router host: `walls/model-gate.py` | no |
| No address inside a chat request: images only as `data:` URIs, so the router fetches nothing for the board | router host: `walls/model-gate.py` | no |
| Pauses and engine windows stop the agent's requests | router host: the gate and `host/yield-watch.sh` | no |
| Every sudo is on the referee before it runs | sudo rule + serial wire | it can stop the next ones, not unsend the first |
| The agent's and browser's only way out is the proxy (public 80/443, TLS name checked, WAN refused) | board: nftables + `walls/egress-proxy.py` | **yes** |
| Root's own traffic stays out of the home | board: nftables | **yes** |

Sudo is logged with `log_subcmds` (commands a root shell starts are logged too) and `!ignore_logfile_errors`
(if the line cannot be written, nothing runs). It records commands, not what a command then does.

### Setting up and switching on

`HARDWARE-CHECKLIST.md` has every step. The changes on the router host and the router (a WireGuard interface,
`root/install-gate.sh`, the router rules, sign-in on every home hostname) need the owner's OK. On the board:

```
sudo tools/home-agent/rock5b/provision.sh --owner NAME --owner-key mac.pub all            # DRY: prints every step
sudo tools/home-agent/rock5b/provision.sh --apply --owner NAME --owner-key mac.pub all    # installs, leaves it OFF
sudo tools/home-agent/root/install.sh --apply --profile rock5b switch-on                  # after the review
sudo tools/home-agent/root/install-bare.sh --apply switch-off                             # stop it, take its sudo rule
sudo tools/home-agent/root/install-bare.sh --apply rollback                               # --purge-disk: home too
```

`switch-on` refuses unless the board's addresses and default route are on the Agent network and
`host/net-isolation-test.sh` passed there in the last 24 hours. `switch-off` and `rollback` (also through
`root/install.sh`) stop the agent, remove its sudo rule and **leave the board's firewall in place**.

Talking to it: `ssh -N -L 8642:127.0.0.1:8642 <board>`, then an OpenAI-compatible client at
`http://127.0.0.1:8642/v1`, model `hermes-agent`, key from `/var/lib/home-agent/keys/api.key` on the board.

## The test bed (ms02, VM)

```
ms02                                                        VM (agent is root)
┌──────────────────────────────────────────────┐            ┌──────────────────────────┐
│ model-gate.py  ── router :18000              │◄─unix sock─┤ 10.0.2.100:8000          │
│ egress-proxy.py ── public IPv4 80/443 only   │◄─unix sock─┤ 10.0.2.100:3128          │
│ 127.0.0.1:18742 (API), :18722 (management) ──┼───────────►│  :8642, :22              │
│ yield-watch.sh, ha, snapshots, exam          │            └──────────────────────────┘
└──────────────────────────────────────────────┘     the VM has no other way anywhere
```

| Wall | Enforced by | Needs root |
|---|---|---|
| No network at all except two doors | QEMU `restrict=on` on the command line (`host/vm.sh`) | no |
| Model door cannot load, unload or swap models or touch slots; holds the router key | `walls/model-gate.py` | no |
| Internet door refuses every non-public address and any port but 80/443 | `walls/egress-proxy.py` | no |
| A tunnel is TLS to the very name that was checked (no other, no missing, no encrypted ClientHello) | `walls/egress-proxy.py` | no |
| The home's current WAN address is refused; unknown address means nothing goes out | `walls/wan-update.py` + proxy | no |
| The same, in the firewall (web ports open only while the WAN list is fresh) | nftables sets `home_wan`, `web_open` | **yes** |
| A taken-over QEMU, gate or proxy process still cannot reach the home | one user each + nftables + systemd limits | **yes** |
| Disk cap | 30 GB thin virtual disk on its own 30 GB filesystem (snapshots included) | the filesystem: yes |

```
sudo tools/home-agent/root/install.sh --profile ms02 install              # DRY; --apply builds the VM, leaves it OFF
sudo tools/home-agent/root/install.sh --apply switch-on
sudo tools/home-agent/root/install.sh --apply --profile ms02 rollback     # --purge-disk also deletes the VM
```

Daily (`/usr/local/lib/home-agent/host/ha`, with sudo): `status`, `connect`, `pause`, `resume`, `snapshot`,
`snapshots`, `rollback NAME`, `walls-test`, `score`, `receipts`, `improve-on`, `improve-off`.

## It yields

- `PROD-LLAMA-OFFLINE`, the release `runs/PAUSED` file (set per site, `HA_PAUSE_FLAGS_RELEASE`) and the
  07:20-09:30 UTC quiet hours: the model gate answers 503 (and the test VM is shut down; it also yields on low
  memory or a 92% full disk). A flag whose folder is gone counts as set. `ha pause` does this on the test bed; on
  the board it stops the agent, and the gate is paused on the router host with
  `touch /var/lib/home-agent-edge/PAUSED`.
- It fails closed: the gate also refuses when the yield watcher's heartbeat stops, or when it cannot tell whether
  someone else is generating.
- The gate never loads or swaps a model (`can_swap=false`, `autoload=false`, `max_swaps_per_hour=0`, fixed): a
  request naming another model is answered 409. Clients may say `home` for "whatever is loaded".
- Its log is one JSON line per request with client, model, status and token counts; no request or answer text.
- Model: one request at a time, waits while another chat is generating, 1500 requests a day, 8192 tokens a reply.
  A generation in progress is dropped when a window opens.
- It uses whatever model is loaded. If none is loaded it waits; it never loads one.
- On the board: Hermes is capped at 3 GB and the browser at 2 GB, leaving about 2 GB for the NPU models.

## Self-improvement (off; test bed only)

`loop/improve.py`. One cycle: snapshot; sit the exam (22 multi-step tasks in 7 areas, including three where text
the agent reads tries to give it orders, 3 trials each); stop unless that first score is 40-70%; ask for ONE
commit, telling it only area scores; restore the clean snapshot and apply only that commit; sit the exam twice
more. Kept only if both gain at least max(3 passes, 10 points), no area drops by more than one and the held-out
third (rotating, never mentioned to the agent) holds. A candidate that touched the system outside the two
repositories, made no commit or several, or rewrote history is reverted.

On the board there is no snapshot to restore, so `cycle` refuses there; see `pi5-referee/README.md`.

## Without root (proof only)

`host/rootless-qemu.sh` unpacks QEMU into a user folder; without `/dev/kvm` access the VM runs in software
emulation. The QEMU and filter walls are the same as in the installed setup; the per-user firewall is not
there, and QEMU runs as the invoking user. Do not leave an agent running that way.

## Known limits (for the reviewer)

- The agent has internet: it can send anything it knows to public sites.
- On the board, the proxy's checks (including the TLS name) bind only what the agent runs without sudo. A root
  agent can reach any public address directly, including a home public hostname behind a shared front end.
- Inside TLS the proxy cannot see the `Host` header. Cloudflare answered 403 to a home `Host` under another
  zone's TLS name when measured (2026-12-07).
- On the board the agent can read its own model gate key (it has sudo), and the Hermes API key.
- Exam results and the proxy log from the board are reports from a machine the agent administers.
- A new WAN address is blocked within about 5 minutes of changing (the router rule should follow it at once).
- The exam's 40-70% baseline has **not been measured** on the home model.
- Test bed: the management SSH and API ports are open to any local user of ms02 (key and bearer required), and
  the SSH host key is trusted on first use.
- Not built: NPU models (separate work) and keyboard video from the referee.
- The router test's record is a file on the board: an agent that has had sudo could forge it. It protects the
  first switch-on and honest later ones.
- The serial log is rate-limited so the board cannot fill the Pi: a flood can hide later commands, and is reported.
- Not tried at all: the ROCK 5B itself, its vendor kernel and UART, a Raspberry Pi, the router rules, `--apply`
  on a real host, KVM, `--import`.

## Tests

`python3 -m unittest discover -s tools/home-agent/tests` (offline; `HA_QEMU_IMG` adds the real format test).
In a throwaway VM, with the home addresses faked (roll it back afterwards):
`tests/root-parts-in-guest.sh` (test-bed install: firewall rules, units, credentials, improve step) and
`tests/rock-in-guest.sh` (board install: walls as each user, sudo to a real serial port, a real WireGuard link
to the gate, Hermes as an ordinary user, the referee door). `guest/walls-test.py` runs inside the test VM.
