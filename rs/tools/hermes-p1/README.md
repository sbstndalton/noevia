# Hermes Phase 1: staging wiring

Prepared only. Nothing here has been deployed, and nothing runs by itself: every changing script is DRY unless
given `--apply`.

## Shape

```
                           DaServer: Rust auth gateway      MS02 (Hermes host)
browser ── Cloudflare ──>  secrets: scope, upstream         ┌────────────────────────────────┐
      (/hermes/*, not      cowork.db read-only,             │ nv-hermes-<profile A>  :18800  │
       routed yet)         ownership.db                     │ nv-hermes-<profile B>  :18801  │──> model endpoint only
                           └── thunderbolt 10.70.0.1 ───────┴────────────────────────────────┘
                               one bearer key per account
```

- One container, HERMES_HOME, workspace and Docker network per account.
- Each instance runs Hermes multiplexing with exactly one named profile, so the gateway's `/p/<profile>/` rewrite
  works unchanged. The default profile has no tools and a random key that never leaves MS02.
- The link is the point-to-point cable: ports bind to `10.70.0.2` only, and the firewall admits only `10.70.0.1`
  arriving on that interface. Authentication is the per-account bearer key. The traffic is plain HTTP.
- MS02 never holds the scope or upstream root secrets, only each account's derived values (`hermes-derive`).
- Hermes is upstream `NousResearch/hermes-agent` v0.23.6, `a6d60eda`, unmodified. It runs from the P0b artefacts:
  volumes `hermes-p0-venv` and `hermes-p0-rg`, the interpreter under `~/noevia-worktrees/hermes-p0-data`, and image
  `python@sha256:191083cd…`. Do not prune them. No image is pulled or built.
- Phase 1 toolsets are `file` and `memory`. Web, terminal, code and browser are off.

## Files

| File | Runs on | Does |
|---|---|---|
| `provision.sh` | MS02 | one account: config, keys, slot, port, subnet, `upstreams.tsv` |
| `stage.sh` | MS02 | preflight, up, status, down, rollback, pause watchdog |
| `net-rules.sh` | MS02, root | firewall: print, apply, check, remove |
| `verify-pin.sh` | MS02 | executed Hermes code equals the pinned commit |
| `backup.sh`, `restore.sh`, `check-backup-secrets.sh` | MS02 (checker also DaServer) | backups without keys |
| `smoke-local.sh` | MS02 | offline two-account test, no network, no model; includes the read-only probes (`probe-readonly.py`) |
| `smoke-gateway.sh`, `smoke-gateway.py` | MS02 | the real gateway binary against two pinned instances, offline |
| `check-workspace-policy.sh` | MS02 | offline: the file-scope policy fires for the named per-account profile |
| `stub-model.py` | in container | scripted stand-in for a model, used by the two offline checks |
| `templates/` | – | compose, Hermes configs, SOUL, `stage.conf`, systemd unit |
| `plugins/noevia-workspace` | in container | P0b file-scope and web-budget policy (copied unchanged) |
| `daserver/` | DaServer | secrets, firewall, `.env` additions, backup exclusions, tailnet ACL |
| `../../crates/hermes-gateway` | DaServer | `hermes-gateway` (the listener) and `hermes-derive` (account id to provisioning bundle) |

## Read-only policy, writable work

An instance cannot rewrite its own rules. `provision.sh` renders them into `instances/<profile>/policy/`, and the
compose file mounts them read-only over both Hermes homes.

- Read-only in the container: `config.yaml`, `gateway.json`, `.env`, `SOUL.md`, `plugins/`, `hooks/` (default home and
  the named profile), and `profiles/` itself (no extra profile; the named one cannot be moved away).
- Writable by design: `/workspace` (an `AGENTS.md` written there is read as context), the profile's `skills/` and
  `memories/`, and the rest of both homes, where Hermes keeps state (`state.db`, sessions, `cron/`, `pairing/`,
  `auth.json`, logs). Only the names above are protected.
- Nothing had to be moved: the offline checks (turns, tool calls, backup, restore) logged no refused write.
- One thing stops working: an "always allow" approval cannot be saved, because Hermes writes it into `config.yaml`.
- Change policy by editing the files under `policy/` on MS02 (or re-running `provision.sh`) and restarting.

## The link is plain HTTP

Not encrypted. For synthetic-only staging that is acceptable: it is a cable with no switch, and reading it needs
physical access or root on one end, which already exposes the keys. Two things are not covered by that:

- If `thunderbolt0` is unconfigured on DaServer, `10.70.0.2` follows the default route onto the LAN, key and content
  included. `net-rules-daserver.sh` drops that (any interface but the link). A gateway on the host network can also set
  `NOEVIA_HERMES_UPSTREAM_SOURCE=10.70.0.1`, which then fails to bind. Apply the rule before the switch goes on.
- A process with raw-socket rights on the host network of either end can read the link (on MS02 the
  `tailscale-router` container has them; DaServer was not checked). Before real user data: WireGuard or mTLS.

## Bring-up order (after the security review, and after the "blocks staging" list in `GAPS-rs1000.md`)

1. DaServer: add `daserver/appdata-backup-excludes.txt` to Appdata Backup, then `daserver/secrets.sh --apply DIR`.
2. For each synthetic account on DaServer: `hermes-derive --scope-secret-file … --upstream-secret-file …
   --account <users.id> --out <bundle>`. Copy the bundle to MS02 over ssh, then delete both copies.
3. MS02: copy `templates/stage.conf.example` outside the repo, fill it in, `export NOEVIA_HERMES_CONF=…`.
4. MS02: `provision.sh --bundle B` (DRY), then with `--apply`, once per account.
5. MS02, root: `net-rules.sh print`, review, `apply`, `check`. Install `templates/noevia-hermes-net.service`.
6. MS02, with root or passwordless sudo for the check: `stage.sh up` (DRY), then `stage.sh up --apply`.
7. DaServer: `daserver/net-rules-daserver.sh print`, review, `apply`. Copy `upstreams.tsv` to the gateway directory.
8. Run the gateway with the settings in `daserver/gateway.env.example`, switch on for staging only. Run
   `STAGING-TESTS.md`.

## Rollback

`stage.sh rollback --apply [--remove-net-rules]` on MS02; on DaServer set `NOEVIA_HERMES_GATEWAY=0` (or create the
pause file), restart the gateway, then `net-rules-daserver.sh remove`. Instance data is never deleted. The current Noevia chat path is
not involved at any step.

## For the security review

- The ownership ledger is filled from the account's own instance answers (creates and listings). It guards against
  id and routing mistakes, not against an instance that has been taken over.
- A stream already open is not cut when the account is disabled; it ends within 30 minutes.
- Sign-in is read-only: use of `/hermes` does not extend a session's idle time.
- Processes on the MS02 host itself (and host-network containers there) can reach the instance ports. They still
  need the account key.
- The firewall allows the model endpoint, which has no authentication of its own today (noevia#2122).
- `scope.key` sits under the web container's state directory as the spec says; the exclusion has to be in place
  before the file exists.
