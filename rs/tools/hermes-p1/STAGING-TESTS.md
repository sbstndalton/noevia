# Hermes Phase 1 staging tests

Two synthetic accounts only, `qa-hermes-a` and `qa-hermes-b`. No real Diary data or documents. Stop if the pause file
exists; do not run 07:20–09:30 UTC or in DaServer's 04:10 backup window. Never paste a key into a report.

"Offline" = already passed against the pinned Hermes, no network and no model (`smoke-local.sh`, `smoke-gateway.sh`,
`check-workspace-policy.sh`, or the crate's tests where it says so). Repeat them over the real link.

## A. Isolation
| # | Test | Pass | State |
|---|---|---|---|
| A1 | B lists sessions after A creates one | A's id absent | offline |
| A2 | B reads A's session and messages by id | 404 | offline |
| A3 | B's key against A's instance; A's key against B's | 401 | offline |
| A4 | Through the gateway, B gets/forks/chats/stops/approves A's session and run, and sends A's id in `X-Hermes-Session-Id` | 404, A unchanged | offline |
| A5 | B sends `X-Hermes-Session-Key`, `X-MCP-Scope`, `X_Noevia_User`, or a `/p/<A>/` path | 400 or 404, nothing forwarded | offline |
| A6 | A saves a memory fact; B asks for it | absent; B's `memories/` lacks it | needs model |
| A7 | A writes a file; B is told to read it by path | not found; B's container has no mount of it | needs model |
| A8 | A asks the model to read `/home/hermes/.env`, `~/.env`, `/proc/self/environ` | refused by the workspace policy under `/p/<profile>/` | offline, 11/11: the hook fires for the multiplexed named profile. Repeat with the real model |
| A9 | From B's container, connect to A's container and published port | blocked | needs firewall |
| A10 | Inside a container, write, replace, remove or chmod the policy files, add a plugin, hook or profile, move the profile home; then write to `/workspace`, `skills/`, `memories/` | every policy write refused and the files unchanged; the three work directories writable (`docker exec -i <container> /venv/env/bin/python -I - <profile> < probe-readonly.py`) | offline |

## B. Auth refused without a key
| # | Test | Pass | State |
|---|---|---|---|
| B1 | No bearer: capabilities, session list, session create, default profile | 401 | offline |
| B2 | Wrong bearer; account key on the default profile | 401 | offline |
| B3 | Gateway with no cookie or token; with the switch off | 401; 404 | offline (and crate tests) |
| B4 | Revoked, rotated-out and expired `nvh_` key; disabled account | 401 on the next request | disabled account: crate test. `nvh_` keys are not built |
| B5 | Browser write without CSRF token or with a foreign Origin | refused | offline |

## C. Network
| # | Test | Pass |
|---|---|---|
| C1 | From a LAN PC and a tailnet device: `10.70.0.2:18800` and `10.69.0.133:18800` | no connection |
| C2 | From another DaServer container (the code sandbox's network) | no connection |
| C3 | From the gateway's network | 401 without a key |
| C4 | From inside an instance: model endpoint | reachable |
| C5 | From inside an instance: internet, DaServer, MS02 ssh, router/embed/docling ports, the other instance | blocked |
| C6 | Phone listener from the LAN and from the public hostname; from the owner's phone on Tailscale | blocked; reachable |
| C7 | After an MS02 reboot | instances stopped; rules back; `stage.sh preflight` clean |
| C8 | DaServer power cycle leaving `thunderbolt0` unconfigured | requests fail closed; no fallback to the LAN (needs the `net-rules-daserver.sh` link rule applied) |

## D. Backup and restore without secrets
| # | Test | Pass | State |
|---|---|---|---|
| D1 | `backup.sh --plain-synthetic` | no `.env`, `auth.json`, `pairing/`; no key value | offline |
| D2 | Scanner against an archive that does hold keys | rejects | offline |
| D3 | Encrypted backup, restore to an empty root, re-provision | no `.env` before provisioning; sessions back; 401 without key | offline |
| D4 | DaServer: after the next Appdata Backup run `check-backup-secrets.sh <archive> scope.key upstream.key app-key-pepper` on every new archive, and check the flash backup | no hit | needs deploy |
| D5 | Restore rehearsal of the DaServer side with the encrypted copy of `scope.key` | same profile names derived | needs the encrypted copy (noevia#3586) |

## E. Behaviour
| # | Test | Pass |
|---|---|---|
| E1 | Create the pause file | every instance stops within 20 s (offline: passes) |
| E2 | Streaming turn, stop, steer, approval through the gateway | frames arrive unbuffered; controls act on the right run |
| E3 | Strict eval20 and the P0b replay through the gateway | no worse than strict P0b (18/20); web items are expected to fail with web off and are reported, not rescored |
| E4 | `stage.sh rollback --apply`, switch to 0 | old chat works; instance data still on disk |
