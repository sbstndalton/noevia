---
name: noevia-self-architecture-7
description: Services, crates and how data flows between them (part 7 of 7)
version: 6531e7ec
---

# Services, crates and how data flows between them

## Deployment and release operations > The deploy
_source: docs/deployment.md_

## The deploy

The operator's local runbook supplies the SSH target, application origin, release root,
environment file, saved Compose project, preflight installation path, and previous release.
Use explicitly configured values, not addresses copied from historical public notes. Keep
secrets out of URLs, command output, issue bodies, commit messages, and screenshots.

When Compose Manager is used, confirm the files the manager actually reads. Back up each
operator-owned copy before a scoped change. Always use the installed preflight entry point;
launching directly from a GUI may bypass mount and idle checks.

## Deployment and release operations > Verification and rollback
_source: docs/deployment.md_

## Verification and rollback

Passing unit tests is not proof of a live user workflow. Distinguish local tests, CI, packaged
candidate checks, deployment readiness, authenticated UI verification, and model inference.
Use synthetic accounts and data for functional checks. Live tests need their own authorization.

Retain the previous assembled release, image identities, environment, and Compose files.
Rollback must restore the matching configuration and scoped services. Do not overwrite live
SQLite files or restore application data merely to revert an image. Recovery involving data
requires its own verified backup and migration plan. Preserve old releases until the operator's
retention policy permits removal.

Keep exact backup paths, host/service inventories, recovery manifests, and deployment evidence
outside version control. Public release notes should describe software behavior and validation
limits rather than the private state of an installation.

## Deployment and release operations > Operator invitation (#2582)
_source: docs/deployment.md_

## Operator invitation (#2582)

An install that already has accounts gets a new one without an administrator's session by running `noevia-server --operator-invitation <member|admin>` inside the web container (`docker exec`, as the container's application user so SQLite's side files keep its owner); it reads `UI_DATA_DIR`, is safe while the server runs, and refuses an empty store (use first-run setup) or a store with no active administrator.
It prints one single-use invitation token (valid 24 hours) on stdout and nothing else; the audit log records `invite.create` with no actor and `"via":"operator-invitation"`. Treat the token as a password.
The account is made by accepting the invitation on the sign-in page as usual; the command never creates an account, session or password, and has no network or environment-switch equivalent.

## Deployment and release operations > Inference gate (#2115) (1/3)
_source: docs/deployment.md_

## Inference gate (#2115)

The chat router holds one model at a time. Before this gate, a request for another model unloaded
the one in use, even while it was answering another chat. The gate sits in front of the router and
admits one chat model at a time:

- A turn for another model waits in the gate's queue, and web shows that it is waiting.
- The gate unloads the previous model only once nothing is using it.
- An unload of a model that is answering a request is refused. An administrator can force it with
  the gate's admin token.

It ships in the model manager image (`noevia-inference-gate`) and runs as its own service, so a
model-manager restart never touches it. Its contract is in the pinned Rust
`bins/noevia-inference-gate` crate.

**Layout.**

- *One host.* `compose.llamacpp.yaml` (and `deploy/examples/unraid-llamacpp.override.yml`)
  run `inference-gate` beside `llama`.
  - Web and Diary use `http://inference-gate:8080`.
  - The router is on the `models` network only. The gate reaches it there, and so does the model
    manager (see "Known limitations" below for what the model manager sends it).
  - Install: recreate `llama` by name (`up -d --no-deps llama`) while chat is idle, so it drops its
    host port, then start `inference-gate` by name. Recreating `llama` cuts every stream.
  - In the Unraid one-host layout, set `INFERENCE_BASE_URL` and `MODEL_MANAGER_BASE_URL` to the gate
    (`.env.example`). If `AUX_INFERENCE_BASE_URL` names the router directly, point it at the gate
    too: the router is no longer on Diary's network.
  - Both web inference addresses, `INFERENCE_BASE_URL` and `MODEL_MANAGER_BASE_URL`, must name the
    same gate. Web sends the lease header only to the origin of `MODEL_MANAGER_BASE_URL`.
- *Separate inference machine.* Add `deploy/examples/inference-gate.override.yml` to that
  machine's Compose files.
  - The gate takes over the address and port that web and Diary already use for the router
    (`INFERENCE_GATE_PUBLISH`, required), so nothing changes on the web host.
  - The router's host port is removed (`ports: !reset []`, Compose 2.24 or later).
  - The web host's addresses stay unchanged: `INFERENCE_BASE_URL`, `MODEL_MANAGER_BASE_URL` and,
    when it is set, `AUX_INFERENCE_BASE_URL`. Do not add the one-host gate service on the web host.
  - The inference machine's environment file needs `MODEL_MANAGER_VERSION`,
    `INFERENCE_GATE_PUBLISH` and `INFERENCE_GATE_ADMIN_TOKEN` (names only here), plus any `GATE_*`
    limits.
  - The gate uses `pull_policy: never`: load the release-built model manager image onto the
    inference machine before applying.
  - Apply order on the inference machine: recreate `llama` first, then `inference-gate`, each by
    name with `--no-deps`. This frees the shared address before the gate binds it and leaves
    intentionally stopped services alone.

**Configuration.** Use key names only; the values belong in the operator's environment file.

## Deployment and release operations > Inference gate (#2115) (2/3)
_source: docs/deployment.md_

- `INFERENCE_GATE_ADMIN_TOKEN` is one secret, read by the gate (as `GATE_ADMIN_TOKEN`) and by
  web. Give the same value on both hosts. Blank means nobody can unload a model that is answering.
  That includes the memory watchdog (#697): without the token it falls back to a plain unload,
  which the gate refuses for a busy model. Set `INFERENCE_GATE_ADMIN_TOKEN` on both hosts.
- Every `GATE_*` limit is optional (`.env.example` lists them with their defaults). An invalid
  value stops the gate before it listens, and the error names the variable, never its value.

**Release.**

- Release the core gate client (noevia-core), the model manager image that ships the gate
  (noevia-services) and this Compose change together. The core release deletes the old eviction
  code, so there is no shadow mode.
- The web interface change can ship with them or before them.
- Check model activity first, as for any release.
- On one host, `deploy/examples/overlay-release.sh` starts `inference-gate` by name, with
  `--no-deps`, before the Diary model check and the web cutover. The split layout's release is
  unchanged: the gate runs on the inference machine.
- A project-wide `up -d` after a `MODEL_MANAGER_VERSION` bump also recreates the gate, which cuts
  open streams. Recreate services by name instead.
- Add the gate's port to the host's model-port firewall script as part of the release (see "Host
  firewall" below).

**Read-only verification.**

- `GET /gate/v1/health` answers 200 from the gate's address.
- `GET /gate/v1/status` lists the resident model and any leases.
- The router answers only on the Compose network.
- A chat turn shows the waiting line while another chat's model answers, then answers.
- Do not send loads, unloads or generations to a live router to check this.

**Rollback.** Restore the previous Compose files and the previous web image (core pin) together:

- the router publishes its port again;
- `inference-gate` is stopped and removed;
- web goes back to the release that still has its own eviction.

Two half-states lose protection, so avoid both:

- New web without the gate keeps working, but nothing stops one chat unloading another's model.
  Its client treats a missing gate as no gate and logs it once.
- Old web behind the gate gets refusals instead of eviction for a model in use.

The model manager image can stay, since its default command is unchanged.

**Known limitations.**

- After a model download finishes, the router can reload its presets on its own at the next
  request. The gate does not see this reload, so it cannot protect a model in use from it. Expect
  that request to wait on the reload, and the resident model may be unloaded. Run downloads while
  chat is idle.
- The model manager still reaches the router directly, outside the gate, for more than presets:
  its backend restart (which restarts the router and cuts every stream), its backend test (a chat
  completion) and its benchmark runner (loads and completions). These are admin-only paths. Use
  them only while the engine is idle. Routing them through the gate is tracked in

**Host firewall (#2122). Release step: add the gate's port to the host's model-port firewall script.**

## Deployment and release operations > Inference gate (#2115) (3/3)
_source: docs/deployment.md_

- The gate's published port is the router's old one: 18000 by default on the inference host, and
  configurable through `INFERENCE_GATE_PUBLISH`. Use the port you set wherever 18000 appears below.
  Without a rule it is reachable from every host that could reach the router before.
- Unpublishing the router closes the router's direct port. It does not restrict the gate's port.
- As part of this release, add port 18000 to the host's model-port firewall script, beside the
  other model ports it already restricts. The rule is a `DOCKER-USER` rule that rejects new
  connections to that published address and port from any source but the web host. For example,
  with operator-local values:

  ```sh
  rule=(-p tcp -m conntrack --ctstate NEW --ctorigdst "$INFERENCE_ADDRESS" --ctorigdstport 18000 \
        ! -s "$WEB_HOST_ADDRESS" -j REJECT --reject-with tcp-reset)
  iptables -C DOCKER-USER "${rule[@]}" 2>/dev/null || iptables -I DOCKER-USER 1 "${rule[@]}"
  ```

- Keep the rule in that script, so it survives restarts, not in a one-off shell.
- Verify after applying:
  - from a LAN host that should be refused, `curl -sS -m 5 http://$INFERENCE_ADDRESS:18000/gate/v1/health`
    fails with a refused or reset connection;
  - from the allowed peer (the web host), the same request answers 200.

## Deployment and release operations > Services on other Inference machines (#1843)
_source: docs/deployment.md_

## Services on other Inference machines (#1843)

Services assigned to another inference machine are not counted against this host's budget.
The remote inference model is outside this budget too. Account for each role's residency on
its own machine; do not restart retained local sidecars merely because the selected role runs
elsewhere. This describes resource accounting, not any installation's current assignments.

Host preflight and restart-notification tooling reads an explicit `NOEVIA_REMOTE_SERVICES`
list because it cannot depend on web administrator credentials or settings while web is stopped.
The accepted role names and compatibility aliases are:

| Role | Earlier service name |
| --- | --- |
| `decision` | `kev` |
| `sensitivity` | `laya` |
| `embedding` | `embed` |
| `reranker` | `rerank` |

For each selected role, configure `NOEVIA_REMOTE_<ROLE>_HEALTH_URL` and an optional
`NOEVIA_REMOTE_<ROLE>_MACHINE` label using operator-local values. Role-named variables take
precedence over their earlier service-name aliases. An unset or empty role list leaves the
host helper inert. `NOEVIA_REMOTE_ENV_FILE` may name an operator-owned configuration file;
the helper reads only `NOEVIA_REMOTE_*` assignments as data, never executes the file, and
preserves values already present in the environment.

Health probes are bounded, advisory, restricted to accepted private/overlay destinations,
and do not follow redirects. URLs must contain no credentials. A 2xx response is healthy.
Without an authentication file, HTTP 401 (needs auth) or 403 means the endpoint is reachable
and requests authentication; a rejection after configured authentication is unhealthy.

`NOEVIA_REMOTE_<ROLE>_AUTH_FILE` optionally supplies complete header lines. The helper checks
the opened file's ownership, regular-file type, mode 0600 or stricter, bounded size, and safe
header syntax. Symlinks are refused; ancestors must not be writable by another user unless
protected by the sticky bit. A configured but unusable file reports
`NOEVIA_REMOTE_<ROLE>_AUTH_FILE unusable` and sends no request. It must not be interpreted as
healthy, unauthenticated, or recovered. Credential contents and paths are never logged.

Keep actual assignments, hosts, endpoints, labels, and authentication-file locations in the
local operator runbook or ignored configuration. These generic interfaces do not authorize
probing a machine, changing its assignments, or starting model inference.

