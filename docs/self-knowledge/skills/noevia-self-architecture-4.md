---
name: noevia-self-architecture-4
description: Services, crates and how data flows between them (part 4 of 7)
version: 5b9e635f
---

# Services, crates and how data flows between them

## Service boundaries and migration contracts — spec > 4. Extraction seams and verdicts (3/3)
_source: docs/spec-service-boundaries.md_

| S12 | OCR, Docling | Bytes in, text out; internal network | Untrusted-input and memory isolation | **Already separate; keep.** Stateless |
| S13 | Kiwix, Laya | HTTP on internal networks | Third-party image / separate model | **Already separate; keep.** |
| S14 | Code sandbox | ACP over TCP; shared `/workspaces`; egress via web | Untrusted code isolation | **Already separate; keep.** |
| S15 | Code egress proxy (`code-egress.cjs`) | Listens inside web, reachable from the `code` network as `egress` | A smaller process on the `code` network would stop a sandbox escape from talking to the web process's listener directly; the grants still come from core | **In-process for now; candidate.** Only worth doing together with S16 |
| S16 | Browser executor (`browser-service.cjs`, launcher in `index.cjs`) | Chromium launched in the web process when the operator has installed `playwright` | **Security boundary demonstrated**: untrusted pages render in the process that holds `secrets.key`, `cowork.db` and every session | **Extract before enabling** ([§6.4](#64-m4--browser-executor-sandbox)) |
| S17 | DAV listener (`dav.cjs`) | Second port in web; calls Diary via `index.cjs` `call()` | Nothing; it authenticates against `cowork.db` | **In-process.** |
| S18 | Background workers (offsite, Diary backup, folder sync) | In-process timers using `requestScope.run` | Nothing | **In-process.** |

## Service boundaries and migration contracts — spec > 5. Versioned internal API and compatibility contracts > 5.1 Versioning scheme
_source: docs/spec-service-boundaries.md_

### 5.1 Versioning scheme

- **Internal sidecar APIs** carry the major version in the path. Model-loader already does
  (`/api/v1`, `services/model-manager/app/api.py`). Diary, OCR, Docling and Laya are unversioned
  today; their current surface is declared **v1** as-is, and a breaking change adds `/v2` beside it
  for at least one release. Additive fields are not a version bump; removing or renaming a field,
  header, status meaning or endpoint is. The model-loader contract is written down, and kept in
  step with the code by tests, in [spec-model-loader-api-v1.md](spec-model-loader-api-v1.md).
- **Browser API (`/api/*`)** is declared v1 as-is. Every response carries
  `X-Noevia-API: 1`; the SPA checks readiness before session work and stops on a
  different major with a reload action. The endpoint inventory, compatibility
  policy, and release marker are in [api-browser-core-v1.md](api-browser-core-v1.md).
- **Image tags** stay the source commit SHA or content tag per service, pinned by
  `COWORK_VERSION`, `DIARY_VERSION`, `OCR_VERSION`, `MODEL_MANAGER_VERSION`, `DOCLING_VERSION`,
  `CODE_SANDBOX_VERSION` ([deployment.md](deployment.md) "Per-service image tags"). The compatible
  set is what the `### Services` list of each release entry records
  ([changelog.md](changelog.md)); that list is the compatibility matrix.
- **Compatibility identifiers are frozen.** `X-Cowork-User-ID`, `X-Cowork-Storage`,
  `X-Cowork-Storage-Blocked`, `X-Cowork-Legacy-Owner`, `X-Cowork-Dav-Proxy-Token`,
  `X-Model-Loader-Token`, the `cowork_session`/`cowork_csrf` cookies, `cowork.db`, the `cowork-*`
  image and container names, the `cowork` Compose project, `COWORK_*` env vars and `localStorage`
  keys are compatibility contracts ([AGENTS.md](../AGENTS.md), [agent-brief.md](agent-brief.md)).
  **No migration in this document renames any of them.** A new identifier may be added beside an
  old one; the old one keeps working.

## Service boundaries and migration contracts — spec > 5. Versioned internal API and compatibility contracts > 5.2 Health and readiness
_source: docs/spec-service-boundaries.md_

### 5.2 Health and readiness

| Component | Liveness today | Readiness today | Contract |
| --- | --- | --- | --- |
| web | Dockerfile `HEALTHCHECK` on `/api/setup/status` (`apps/web/Dockerfile`) | **Fixed (#297).** Unauthenticated `GET /api/ready`, mounted before the session gate (`routes/health.cjs`), returns only `{ ready, version }` — no tenant data, no upstream detail; `ready` is true once the process has finished startup wiring. `/api/health` remains per-user and behind the session gate | Keep `/api/setup/status` as liveness; `/api/ready` covers the proposed readiness contract |
| diary | `/api/health`, bearer-gated, no tenant needed (`app.py`, `compose.yaml` healthcheck) | tenant detail only with a valid tenant header | Keep; add `api: 1` to the body |
| model-loader | `/api/v1/health`, token-exempt (`main.py`) | — | Keep token exemption for health only |
| ocr, docling, laya | `/health` (laya `server.py`, ocr native `noevia-ocr`, docling native `noevia-docling`; Dockerfile `HEALTHCHECK`) | — | Keep |
| llama, embed | router `/health`, `/v1/models` | `/v1/models` through `routes/health.cjs` | Keep |
| code-sandbox | none (connection-per-task) | first ACP line | Keep; failure is reported per task |

`depends_on: condition: service_healthy` is used for web → diary (`compose.yaml`) and web → docling
(`compose.docling.yaml`). Core must also tolerate every optional sidecar being down at start
(`discoverMcpTools().catch`, `index.cjs`); that is part of the contract.

## Service boundaries and migration contracts — spec > 5. Versioned internal API and compatibility contracts > 5.3 Authentication between components
_source: docs/spec-service-boundaries.md_

### 5.3 Authentication between components

| Hop | Today | Contract |
| --- | --- | --- |
| Browser → web | session cookie + CSRF + Origin (`auth.cjs`) | Unchanged. Browser code never receives a service credential (#268 "Done when") |
| web → diary | shared bearer (optional) + bare tenant header | Bearer becomes required outside a declared LAN-only mode; add a signed tenant assertion ([§6.2](#62-m2--diary-tenant-assertion)) |
| web → model-loader | `X-Model-Loader-Token`, required by Compose | Unchanged; the web proxy remains admin-only |
| web → engine | optional bearer | Unchanged |
| web → OCR/Docling/Kiwix/Laya/sandbox | none; internal networks with only web and that service | Unchanged; reachability is the control, and each internal network contains only web and the sidecars that serve it (for `ocr`: web, ocr and, with the overlay, docling — `compose.yaml`, `compose.docling.yaml`; Appendix A checks it) |
| web → MCP servers | per-mode credential ([§3.4](#34-mcp)) | Unchanged; a server only ever receives its own credential |
| internal MCP | 30 s HMAC token | Unchanged |

## Service boundaries and migration contracts — spec > 5. Versioned internal API and compatibility contracts > 5.4 Tenant and policy ownership
_source: docs/spec-service-boundaries.md_

### 5.4 Tenant and policy ownership

Core (the web process) is authoritative for, and no sidecar or future manager may take over:

1. **Tenant isolation** — which user a request acts as (`requestScope`, `workspace.cjs`), which
   projects and files it may touch (`projects.cjs` `getProject`, `ownsFile`).
2. **Tool policy** — account/project exposure (`toolboxes-permitted.cjs`, `ENABLED_TOOLBOXES`),
   allow/ask/block (`tool-policy.cjs`), write classification (`isWriteTool`), argument handling,
   result limits (`tool-result-reduce.cjs`, `TOOL_RESULT_CAP`).
3. **The write-approval gate and its three actions** — Allow once, Decline, Allow for this chat
   (`approvals.cjs`, `routes/approvals.cjs`, `chat.cjs`). No global "never ask". An external
   component may *request* approval (Code mode's ACP permission requests already do,
   `code-service.cjs`); only core asks the human and records the answer.
4. **Admin authorisation** for model management, features, providers and users.

A sidecar receives an already-decided tenant and an already-approved action. A sidecar that
enforces its own checks in addition (the internal MCP write set, the Diary's fail-closed tenant
parsing) is welcome; it never replaces core's.

## Service boundaries and migration contracts — spec > 5. Versioned internal API and compatibility contracts > 5.5 State, configuration and secret ownership
_source: docs/spec-service-boundaries.md_

### 5.5 State, configuration and secret ownership

| State | Single owner | Others |
| --- | --- | --- |
| Accounts, sessions, policy, encrypted credentials (`cowork.db`, `secrets.key`) | web | none may open them |
| Per-tenant projects, chats, jobs, RAG | web | none |
| Diary corpus and journals | diary | web reaches it only through the Diary API |
| `models.ini` | **undecided today — two writers** | [§6.3](#63-m3--one-owner-for-modelsini) |
| GGUF files, downloads | model-loader | web reads headers read-only |
| Model evidence, calibration, autotune state | web | — |
| Compose files, `.env`, image tags | operator via the release flow | agents propose, never edit the live copy unasked |

## Service boundaries and migration contracts — spec > 5. Versioned internal API and compatibility contracts > 5.6 Failure behaviour and timeouts
_source: docs/spec-service-boundaries.md_

### 5.6 Failure behaviour and timeouts

| Dependency down | Current behaviour (file) | Contract |
| --- | --- | --- |
| Engine | chat errors with a readable message; `/api/health` `inferenceUp:false` (`chat.cjs`, `routes/health.cjs`) | Never fabricate output; the transcript keeps the user turn |
| Diary | tab shows empty months (`diary.cjs` tolerant `listMonths`), capture fails, `diaryUp:false` | Never retry a capture automatically — the sidecar logs every call ("called exactly ONCE", `index.cjs` header) |
| Model-loader | proxy answers 502 "not responding" (`routes/models.cjs`) | Chat unaffected |
| OCR/Docling | source marked failed/partial, manual retry (`document-sources.cjs`, `source-jobs.cjs`) | Unchanged |
| Laya | router falls back to the classifier (`system-one-router.cjs` `fallback`) | Fallback recorded in the decision log |
| An MCP server | that server's tools disappear; others stay (`mcp-wiring.cjs`) | Unchanged (#270 "Done when") |
| Web restart | pending approvals and chat-wide grants are lost and re-asked (`approvals.cjs`), rate-limit windows reset, calibration/autotune recover (`index.cjs`) | Re-asking is the intended behaviour and must survive any split |

Timeout budget (all `AbortSignal.timeout` or `fetchJson` arguments in the cited files): Diary 15 s
corpus reads and DAV calls, 60 s file routes and connector, 30 s append, 300 s backup, 600 s local
exchange; OCR 610 s; Docling 3,900 s; Kiwix 10 s; MCP 30 s per RPC;
provider 180–300 s; approvals 5 min; `server.requestTimeout` 20 min so a waiting approval is not
cut. A new hop must declare its timeout and what the caller shows when it fires.

## Service boundaries and migration contracts — spec > 5. Versioned internal API and compatibility contracts > 5.7 Deployment compatibility
_source: docs/spec-service-boundaries.md_

### 5.7 Deployment compatibility

- `noevia` stays the integration and release repository: it pins every component tag and holds
  the Compose files ([roadmap.md](roadmap.md) workstream 3).
- A change must work with the live release flow: tarball to `releases/<sha>`, build one image,
  point `current`, bump one `*_VERSION`, `tools/preflight/up.sh … --no-build --wait`; rollback is
  the previous `current` and the `.env` backup ([deployment.md](deployment.md) "The deploy").
- A new env var must be added to all three Compose copies and to
  `deploy/preflight/web-env-keys.txt` when it is a web key.
- One image changes per release unless a contract version changes, in which case the release
  entry names the pair and the order (provider side first, then consumer).

## Service boundaries and migration contracts — spec > 6. Migration plans
_source: docs/spec-service-boundaries.md_

## 6. Migration plans

Each plan records its issue's decision and implementation status. M1's contract
scope was accepted for #268; the optional UI container remains deferred.

## Service boundaries and migration contracts — spec > 6. Migration plans > 6.1 M1 — Browser API contract and optional UI container (#268)
_source: docs/spec-service-boundaries.md_

### 6.1 M1 — Browser API contract and optional UI container (#268)

- **Contract work:** `X-Noevia-API: 1` and `/api/ready` are implemented; browser routes and
  compatibility behavior are documented in [api-browser-core-v1.md](api-browser-core-v1.md).
  An optional future step is to build the SPA into its own static image served at the same
  origin by a front proxy, with core serving `/api/*`.
- **Live path: the UI container is out of scope** until a front proxy and the Cloudflare tunnel
  target are designed. An installation that routes a tunnel directly to web needs its actual
  effective routing verified locally. A UI container would need a front proxy, a
  fourth Compose service in all three Compose copies, a new tunnel target, and a release/rollback
  flow that bumps two images instead of one. Until that design exists, M1 is the contract work only.
- **State/secrets:** none move. The UI container holds no secret and no state; cookies stay
  host-only on the same origin.
- **Contract verification:** the SPA stops on an explicit mismatched major and offers reload;
  the served `/api/ready.version` matches `/version.json`, and API responses carry the major
  through public, denied, and streamed paths. A future UI-container release also requires the
  full authenticated browser checks in [agent-brief.md](agent-brief.md) "Verification
  expectations" (theme in every view, a real write with all three approval actions, "Allow for
  this chat" scoped to one chat), plus a UI-only upgrade and rollback while a chat waits on
  approval. Those UI-container checks are deferred with the front proxy design.
- **Rollback:** previous `COWORK_VERSION` (or UI tag) and `.env` backup; with no UI container,
  core keeps serving `dist` as today.

## Service boundaries and migration contracts — spec > 6. Migration plans > 6.2 M2 — Diary tenant assertion (#271 prerequisite)
_source: docs/spec-service-boundaries.md_

### 6.2 M2 — Diary tenant assertion (#271 prerequisite)

- **Change:** web adds `X-Cowork-Tenant-Assertion`, an HMAC over (user id, storage-descriptor
  hash, method, path, 60 s expiry) keyed by a new `DIARY_TENANT_KEY`; the sidecar verifies it when
  the key is set and rejects a mismatched `X-Cowork-User-ID`. Existing headers keep their names
  and meaning. Longer term, the storage secret could be fetched per operation instead of riding
  on every request — out of scope here.
- **State/secrets:** new `.env` secret shared by web and diary only; no corpus change.
- **Verification:** synthetic tenants only (never the real Diary): a request with a valid bearer
  but another tenant's id is refused; health still passes without a tenant; D1 isolation checks
  from [deployment.md](deployment.md) pass.
- **Rollback:** unset `DIARY_TENANT_KEY`; the sidecar falls back to the current trust model.
  Order: deploy the sidecar (accepts both) before web (sends the assertion).

## Service boundaries and migration contracts — spec > 6. Migration plans > 6.3 M3 — One owner for `models.ini` (#269 prerequisite)
_source: docs/spec-service-boundaries.md_

### 6.3 M3 — One owner for `models.ini` (#269 prerequisite)

- **Change:** choose model-loader *or* web as the only writer. The code favours web for preset
  semantics (calibration, autotune and restore-on-failure are in `llamacpp-*.cjs`) and
  model-loader for file operations (downloads, safe defaults). A narrow option: web keeps writing,
  model-loader's section writes go through a web-owned endpoint — or the reverse, with web calling
  `/api/v1/sections`. Either way, one lock and one atomic rename.
- **State/secrets:** no new secret; take a copy of `models.ini` before the switch. Today's writers
  are web (`LLAMACPP_CONFIG_DIR` at `/llamacpp-config`, rw) and model-loader (same dir at `/config`,
  rw); llama mounts it read-only (`compose.llamacpp.yaml`). The loser of the decision gets its
  mount changed to `:ro`.
- **Verification:** concurrent calibration plus a section edit cannot interleave; an interrupted
  write leaves the previous file; `docker compose config` still renders; model-manager pytest
  and the web suite pass.
- **Rollback:** previous image tags and the saved `models.ini` (`models.ini.noevia-backup-<baseRevision>` in the config dir; see the decision below).
- **Gate:** System-One architecture review first ([§9](#9-what-this-does-not-authorise)).
- **Decision (#295, 2026-09-25, proceeding ahead of the review by owner decision):** model-loader
  is the single writer. It already has the authenticated `/api/v1` sections API, backup rotation
  and the llama reload role; web keeps preset semantics (validation, calibration, autotune,
  restore-on-failure) and reads the file, but sends each prepared whole file to the new
  `PUT /api/v1/models-ini` compare-and-swap instead of renaming it in place. Routing, provider and
  lifecycle behaviour are unchanged. Rollout: ship the model-loader image with the endpoint, then
  set `MODELS_INI_WRITER=model-loader` for web (default `web` keeps the old path; an older or
  unreachable sidecar gives an explicit 503 and no write); once live-verified, a follow-up makes
  web's `/llamacpp-config` mount `:ro` and retires the `web` value. Rollback: flip the flag back.
  Durability matches web's old path: every model-loader write of `models.ini` (whole-file replace
  and the sections API) holds one process lock around the revision check and the write, fails
  if its backup copy fails, fsyncs the temp file and then the directory after the rename. The
  replace endpoint also keeps an immutable `models.ini.noevia-backup-<baseRevision>` (0600, never
  overwritten; model-loader does not prune them, the web writer keeps the newest 20) next to the rotating `models.ini.bak-<timestamp>` copies (last 10 kept); that immutable
  file is "the saved `models.ini`" for rollback.

## Service boundaries and migration contracts — spec > 6. Migration plans > 6.4 M4 — Browser executor sandbox
_source: docs/spec-service-boundaries.md_

### 6.4 M4 — Browser executor sandbox

- **Change:** before `features.browserExecutor` is turned on anywhere, run Chromium in a
  `code-sandbox`-style container on an internal network whose only exit is the egress proxy, with
  web driving it over a socket. Optionally move the egress proxy (S15) into its own small
  container on that network at the same time.
- **State/secrets:** none move; the sandbox gets no secret, only a per-task egress token.
- **Verification:** from inside the browser container, web, diary, model-loader and the engine
  do not resolve; the executor's existing tests pass against the remote transport.
- **Rollback:** feature flag off (routes answer 404, `routes/browser.cjs`).

## Service boundaries and migration contracts — spec > 6. Migration plans > 6.5 Not proposed
_source: docs/spec-service-boundaries.md_

### 6.5 Not proposed

No migration moves auth, secrets, tool policy, approvals, the chat loop, jobs, storage, or MCP
credential selection out of the web process (S2–S5, S9–S10, S17–S18).

## Service boundaries and migration contracts — spec > 7. Findings the map surfaced
_source: docs/spec-service-boundaries.md_

## 7. Findings the map surfaced

Recorded for follow-up; none is fixed by this document.

1. **Diary tenant trust is a shared token.** With `DIARY_AUTH_TOKEN` empty the sidecar is open
   (`check_auth`, `app.py`); `cowork.setup.json` documents empty as a supported LAN-only mode.
   Anything on the `default` network (llama, embed) can then act as any tenant.
2. **Decrypted storage credentials travel on every tenant-scoped Diary call for a remote storage
   connection** in `X-Cowork-Storage` (`diary.cjs`, `auth.cjs` `getStorage(…, true)`); blocked and
   local descriptors carry no secret. Contained by the network today; it matters for
   any Diary move to another host or repository.
3. **Fixed (#294).** `UI_AUTH_TOKEN` used to default to `DIARY_AUTH_TOKEN` (`index.cjs`), so with
   `LEGACY_AUTH_COMPAT=true` the Diary service token would also work as a web admin credential via
   the legacy bearer (`auth.cjs` `authenticate`) on the tunnelled port 8021. The two tokens are now
   independent (`auth-tokens.cjs` `resolveAuthTokens`): `UI_AUTH_TOKEN` is never derived from
   `DIARY_AUTH_TOKEN`. Startup warnings are independent too — an empty `DIARY_AUTH_TOKEN` always
   warns (open Diary connection), and `LEGACY_AUTH_COMPAT=true` with an empty `UI_AUTH_TOKEN` warns
   separately (the legacy bearer path is enabled with nothing to check it against).
4. **`models.ini` has two writers** (§6.3): web through `/llamacpp-config` (rw) and model-loader
   through `/config` (rw); llama only reads it (`/config:ro`, `compose.llamacpp.yaml`).
   **Fixed (#295, #269):** model-loader is the single writer and web's mount is `:ro`.
5. **The browser executor runs in the web process** (§6.4). Not deployed.
6. **Fixed (#296).** The egress proxy used to bind `0.0.0.0` by default (`code-egress.cjs`), so it
   listened on every network web joins, not only `code`. It now resolves web's own address on the
   `code` network at start (by looking up its `CODE_EGRESS_HOST` alias, `egress` — the same name
   the sandbox is given) and binds only there; an explicit `CODE_EGRESS_BIND` still wins, and a
   deployment without the code-sandbox override falls back to loopback instead of every interface.
7. **Fixed (#297).** `GET /api/ready` is now mounted unauthenticated, before the session gate,
   returning only `{ ready, version }` — no tenant data, no upstream detail.
8. **The `embed` service is defined only in the live override** (§2), so the repo cannot
   reproduce the live stack.

## Service boundaries and migration contracts — spec > 8. Recommendations for #268–#271
_source: docs/spec-service-boundaries.md_

## 8. Recommendations for #268–#271

These are recommendations for those issues, not decisions.

**#268 — web/core split: narrow.** The map shows the "core" is the web process and that tenant
scope, approvals and policy all depend on sharing it (S2–S4). Separating the SPA gives a
deployment boundary but no security boundary (S1). Recommend narrowing #268 to M1: a versioned,
documented `/api` contract, `/api/ready`, and an optional static UI image at the same origin —
not a separate orchestration service. That satisfies "browser code does not gain direct service
credentials" by construction and keeps rollback to one tag.

**#269 — inference and model lifecycle: narrow, then defer extraction.** The engine and
model-loader are already separate on real device and socket boundaries (S6, S7). What is missing
is a single owner for `models.ini` and a versioned statement of the web↔model-loader contract,
not another container (S8). Recommend M3 plus documenting `/api/v1` as the contract, and deferring
any further extraction until the System-One review and #266's model identity work are done, as
the issue's dependencies require.

**#270 — MCP manager: defer.** Every MCP server is remote HTTP or the in-process loopback
listener; nothing is started locally, so a lifecycle manager has nothing to supervise (S9, S10).
Per-server credential scoping already exists in `mcp-wiring.cjs`, and core already checks
exposure, arguments, approvals and result limits. A container supervisor would need the Docker
socket, which [research-master-container.md](research-master-container.md) rejects as a
convenience. Recommend deferring until a locally run MCP server is actually proposed; then
qualify one server per container on its own internal network, started by Compose, not by a
socket-holding manager.

**#271 — Diary ownership: adopt the comparison, keep `services/diary` authoritative meanwhile.**
The Diary is a genuine separate component (S11) with its own tag and irreplaceable state, so a
separate repository is plausible. But the contract a repository move would freeze is the weakest
one in the map (findings 1–2). Recommend doing the #271 comparison as planned, landing M2 before
any repository or release-ownership change, and keeping the `X-Cowork-*` headers and the state
layout from [spec-managed-diary.md](spec-managed-diary.md) as the compatibility contract either
repository must honour. No corpus migration.

## Service boundaries and migration contracts — spec > 9. What this does not authorise
_source: docs/spec-service-boundaries.md_

## 9. What this does not authorise

- **No routing, provider or model-lifecycle change.** The System-One architecture review
  ([research/system-one/](research/system-one/README.md), [roadmap.md](roadmap.md) "Architecture
  under review") precedes any change to those boundaries, as #267's dependency states. M3 is
  gated on it.
- No code, Compose, `.env` or live-deployment change. Migrations in §6 are proposals for their
  issues.
- No rename of any Cowork-prefixed identifier.
- No weakening of tenant isolation, tool policy or the three write-approval actions.
- No Diary corpus or state migration, and no test against the real Diary.
- No new Docker-socket consumer.

## Service boundaries and migration contracts — spec > Appendix A — live verification on the deployment host
_source: docs/spec-service-boundaries.md_

## Appendix A — live verification on the deployment host

These checks require a separately authorized, read-only inspection of the intended installation.
Keep the host target, selected container identities, effective configuration, mount paths, and
raw outputs in the local operator runbook. Never print environment values or credentials.
The repository's generic topology is not proof of the current installation's topology.

| Check | Evidence to compare with the contracts above |
| --- | --- |
| A1 — release identity | Selected application image identities and pinned source revisions |
| A2 — network membership | Required service-role connectivity and internal-network isolation |
| A2b — external engine network | Only if configured: its intended membership and exposure |
| A3 — published ports | Only ports explicitly enabled for the installation; no internal MCP listener |
| A4 — privileged mounts | Docker-socket access limited to the qualified lifecycle owner |
| A5 — environment names | Expected variable names on each selected service; names only |
| A6 — authentication | Required credentials present and boundaries enforced; values never logged |
| A7 — health | Bounded, authorized health checks from the relevant service context |
| A8 — Diary isolation | Diary cannot resolve/reach model lifecycle management |
| A9 — effective service definitions | Inspect all operator-selected Compose inputs, not only repository examples |
| A10 — writable model configuration | Verify which role can write model configuration and that other mounts are read-only |

Use the selected service's current contracts and helper interfaces to construct checks. A health
endpoint alone does not qualify tenant isolation or a user workflow; no inference is implied.
When evidence is unavailable or differs from the proposed map, record the uncertainty and
resolve it before migration. Public findings should state contract-level mismatches and
validation limits without publishing the installation inventory.

## noevia — agent brief
_source: docs/agent-brief.md_

# noevia — agent brief

Read this before touching anything. Architecture notes below describe implementation details
and are not a release snapshot; verify them against code before relying on a specific detail.
Use [roadmap.md](roadmap.md) for current status and [changelog.md](changelog.md) plus
[deployment.md](deployment.md) for release records.

## noevia — agent brief > What noevia is
_source: docs/agent-brief.md_

## What noevia is

A self-hosted web chat UI over a local OpenAI-compatible inference endpoint,
with projects, sources, a diary, MCP tool calling, and a human approval gate on

Structurally it is a **harness**: a self-hosted container plus a GUI, wrapping a
model with tools, permissions, and a session loop. That framing explains two
design choices that otherwise look like local quirks — the toolbox permission
gating, and a diary whose *structure* is written by code while only its prose
comes from the model.

**Internal identifiers were deliberately kept as `cowork`** — env vars, image
and container names, session cookies, the package name, the state directory, and
`localStorage` keys. Do not "fix" those. Renaming any of them requires a
coordinated migration across the live deployment; see `deployment.md`.

