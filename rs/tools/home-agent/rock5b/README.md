# ROCK 5B kit (bare metal)

Order: `get-image.sh` (on your computer) → `disk.sh` → `provision.sh` → `../root/install.sh ... switch-on`.
Every script is a dry run until you add `--apply`. Hand work and wiring: `../HARDWARE-CHECKLIST.md`.

| File | What |
| --- | --- |
| `pins.conf` | image, kernel, SPI bootloader, llama.cpp commit, embedder weights, NPU libraries: all by hash or commit |
| `get-image.sh` | download the Armbian vendor-kernel image; check hash and signature |
| `disk.sh` | Btrfs layout (`@root @home @var-log`), read-only `@root-golden`; `--seal` snapshots the set-up system |
| `provision.sh` | steps `check base install npu embedder all` |
| `ha-hermes.service`, `hermes-start.sh` | Hermes as an ordinary user; the gate key arrives as a systemd credential |
| `ha-embed.service`, `embed-parity.py` | Diary embedder (left off); compare its vectors with MS-02's first |
| `walls-test.sh` | the board's firewall tried as each user, and the proxy's name, TLS and WAN checks |
| `wg-ha.*.example` | the tunnel to the model gate |

**The agent has sudo, so none of the walls on the board bind it for certain** (owner's decision). That includes
the embedder: a root agent can read its memory, and so the Diary text it is embedding. Keeping text off the disk
removes the easy path only.

The embedder answers only the router host, through the tunnel, with its own key (`/etc/home-agent/embed.key`).
Nothing points Diary at it yet: that needs `embed-parity.py` to say SAME and a forwarder on MS-02.

The NPU step installs the runtime libraries only. No model has been converted for the NPU.
