---
name: noevia-self-architecture-2
description: Services, crates and how data flows between them (part 2 of 7)
version: 190b048a
---

# Services, crates and how data flows between them

## Rust crates and binaries (6) (2/3)
_source: rs/crates, rs/bins_

| kind | name | what it is |
|---|---|---|
| crate | server-export | Native conversation export (#1315): the bounded classic stored-ZIP foundation (this file), the Markdown policy ([`markdown`]), buildExport ([`assemble`]) and the route's tenant reads ([`route`]). The HTTP handler, the audit row and the switch live in bins/noev |
| crate | server-features | The full static product catalog, generated from contracts/features/catalog.json. Node remains the synchronous feature writer and public route owner. |
| crate | server-reasoning-settings | Native administrator reasoning default write. Provider capability reads remain Node-owned. |
| crate | server-routing-mode | Native account routing configuration; does not execute chats or access providers. |
| crate | server-sampling-settings | M6 catalogue/default setting only. No task classification, chat selection or provider policy. |
| crate | server-storage-reads | Private, unintegrated read engine for noevia#1368. Private owned child plain HTTP is synthetic-qualified and unintegrated. Private storage row projection binds an already supplied Identity and loaded SecretKeys. Identity fields are public and require a real ga |
| crate | server-usage | Native usage reporting (M6) and, since track R12, the recording (`write`, used by the front only with NOEVIA_RUST_USAGE_WRITES=1; otherwise Node remains the recording owner). Inputs are synthetic in tests; production paths come only from validated identities. |
| crate | signin-transport | The chat transport of the account sign-in provider, ported from noevia-core's sign-in provider module (the half that stays in the chat call path; the device sign-in, the token store and the refresh are already the front's broker in noevia-server). tests/record |
| crate | sqlite-vec-loader | Audited static sqlite-vec 0.1.9 registration. This is process-wide: after registration, every subsequently opened SQLite connection (including cowork.db) initializes vec0. The sticky registration error refuses vector opens; SQLite also refuses any connection i |
| crate | ssrf-policy | The decision core of noevia-core's outbound-URL guard, ported from `server/ssrf.cjs` (`isPublicUrl`, `isPrivateIp`) and `server/public-fetch.cjs` (the URL check before a request and the connect-time "is every answer public" check, noevia#795). The DNS lookup a |
| crate | storage-path | Storage path rules (noevia#978, strangler slice): a byte-for-byte port of noevia-core's `server/storage-path.cjs` JS reference (`safeRelativePathJs`, `cleanRootJs`, `joinRootJs`, `isPlainFilenameJs`). These guard every storage path that comes from a request (a |
| crate | storage-tools | In-app storage file tools (noevia#2759, first slice): the `storage-files` box definition, strict argument parsing, the Diary-folder refusal for calls bound for an external provider, and execution through `server-storage-reads` (`protocol::execute` for the read |
| crate | synthetic-pdfs | Synthetic PDFs for the OCR worker's real-engine tests (noevia#856), ported from the services repository's `ocr/synthetic_pdfs.py` (the oracle; `tests/oracle.rs` compares the two). Generated at test time, nothing binary committed, and nothing here is real data: |

## Rust crates and binaries (6) (3/3)
_source: rs/crates, rs/bins_

| crate | task-lifecycle | noevia-core's `server/task-lifecycle.cjs` in Rust, exported from `dav-parse.wasm` (TASK_LIFECYCLE_IMPL). The lifecycle is the coarse "where is this task in its life" state of a Code task (#511/#512, #701): a guarded state table plus a fold over the jobs.cjs jo |
| crate | tenant-assertion | Diary's per-request tenant assertion check, matching noevia-services' `diary/agent/tenant_assertion.py` (`verify` without its nonce cache, and `storage_secret_ref`). The header is `X-Cowork-Tenant-Assertion: v2.<unix seconds>.<nonce hex>.<base64url HMAC-SHA256 |
| crate | test-ports | Loopback ports for tests. Dev-only: no product crate depends on this crate. A test that starts a process (or a server) on a port it chooses, or that needs an address where nothing listens, needs a port nothing else can take in the meantime. `bind(0)` followed  |
| crate | tool-dispatch | noevia-core's `server/toolboxes.cjs` tool executor (`executeToolCall` and `runToolCall`) in Rust: which executor one chat tool call goes to, the argument checks with core's texts, and whether the call's result counts as failed. Nothing here runs a tool, touche |
| crate | tool-exchange | noevia-core's `server/tool-exchange.cjs` in Rust, exported from `dav-parse.wasm` (TOOL_EXCHANGE_IMPL). The exchange itself (one instance per chat turn, the result cache, the serial execution, the approval gate and audit around it) stays in the JS; this decides |
| crate | tool-gate | noevia-core's `server/tool-gate.cjs` rules in Rust, exported from `dav-parse.wasm` (TOOL_GATE_IMPL): whether one message should make the chat loop prefetch a read-only tool (run it first with arguments that follow from the message) or require it (force the fir |

## Rust crates and binaries (7) (1/3)
_source: rs/crates, rs/bins_

The server is Rust (workspace `rs/`); the Node tree (`core/`) is the twin that still serves what the Rust front has not taken over.

## Rust crates and binaries (7) (2/3)
_source: rs/crates, rs/bins_

| kind | name | what it is |
|---|---|---|
| crate | tool-rate-limit | noevia-core `server/tool-rate-limit.cjs` (#1693, #1701) in Rust: a tool provider that answered 429 (rate limited, or its quota spent) is not called again at once. The back-off doubles on each 429 from 15 s up to 5 min (a `Retry-After` the provider sends wins,  |
| crate | toolboxes-permitted | noevia-core's `server/toolboxes-permitted.cjs` in Rust, exported from `dav-parse.wasm` (TOOLBOXES_PERMITTED_IMPL): which toolbox ids one request carries, and which tools an account could use this turn, with each box's and tool's state and reason code. - [`proj |
| crate | upload-sniff | Upload checks (noevia#977): the Rust port of noevia-core's `server/upload-sniff.cjs` (`validateJs`, `classifyJs`, `decodeTextJs`, moved there unchanged from `uploads.cjs`). - [`validate`]: the plain-filename rule (reused from `storage-path`, not duplicated), t |
| crate | urlopen-probe | A loopback HTTP health probe with Python `urllib.request.urlopen(url, timeout)` semantics, in plain std networking (no dependency, no TLS). Image `HEALTHCHECK`s that ran `python -c "import urllib.request; urllib.request.urlopen('http://127.0.0.1:PORT/health',  |
| crate | workspace-restore-verify | Diary workspace archive verification, a port of noevia-services' `diary/agent/workspace_restore.py` `_verify` (noevia#982). It is the gate in front of the isolated operator restore, the ZIP restore preview and the in-app ZIP import: an untrusted upload of up t |
| binary | cli-runner | The CLI runner (subscription sign-in slice 1; plan 2026-12-04 §D, contract `2026-12-04-cli-runner-contract.md`): the unmodified official CLIs, each account's in its own uid and home, behind a Unix socket that only answers requests carrying a capability web sig |
| binary | code-sandbox-supervisor | Native socket and process lifecycle for the isolated Code sandbox. Source-only: no image or selector uses this binary yet. |
| binary | code-verify-native | Executable-private boundaries for the complete native verifier (unpublished work in progress). These routines do not establish execution, isolation, cleanup or measured-report authority. |
| binary | dav-parse-wasm | `dav-parse.wasm`: the WebAssembly face of noevia-rs's storage parsers: `dav-parse` (noevia#967), `s3-list-parse` (noevia#976), `storage-path` (noevia#978), `upload-sniff` (noevia#977) and `secret-envelope` (noevia#979). One module, one pin: noevia-core's `serv |
| binary | diary-corpus-write | Source-only bounded subprocess transport for pure Diary write/edit transforms. |
| binary | docx-text | `docx-text extract`: read a DOCX on stdin and print `{"text", "truncated", "scope"}` on stdout, as noevia-services' `ocr/docx_text.py` `extract_docx` returns it (noevia#981). Exit 0 on success. A refused document: nothing on stdout, `docx-text: refused: <class |
| binary | egress-proxy | Deny-by-default egress proxy for sandboxed coding tasks: the Rust port of the server half of noevia's `apps/web/server/code-egress.cjs`, on top of the `egress` policy crate. * `CONNECT host:port` opens a tunnel; an absolute-URI `http://` request is forwarded.  |
| binary | gguf-meta | `gguf-meta <path>`: print a GGUF file's metadata summary as JSON on stdout. Exit 0 on success; on error, a message on stderr and exit 1 (2 for bad usage). |

## Rust crates and binaries (7) (3/3)
_source: rs/crates, rs/bins_

| binary | model-autoconfig | `model-autoconfig size`: read a size request (JSON) on stdin and print the size plan (JSON) on stdout, as noevia model-manager's `autoconfig_core.size_plan` returns it. `model-autoconfig check`: read `{"prep"?, "size"?, "values"?, "spec"?, "files"?, "present"? |
| binary | model-files | `model-files tree`: read a Hugging Face tree listing (a JSON array) on stdin and print `{"files": [...]}` on stdout, as noevia model-manager's `files_from_tree_py` returns it. `model-files unicode-version`: print the Unicode version the character tables came f |
| binary | noevia-diary | noevia-diary: the Rust Diary server process (port contract D4). Python's lifespan starts it on 127.0.0.1:8011 and forwards the routes named in DIARY_RUST_ROUTES to it; every other route, and every request this side declines, stays with Python. |
| binary | noevia-laya |  |
| binary | noevia-model-manager |  |
| binary | noevia-router | noevia-router: one OpenAI-compatible endpoint, one local model loaded at a time. noevia-router --config router.toml [--host H] [--port P] [--logdir D] [--preload MODEL] noevia-router --config router.toml --check     # validate, print the names, exit Loopback o |
| binary | reviewed-source | Reviewed Git-export source check: the native port of noevia-core `code-sandbox/verify-native-source.py`. The digest binds every path, kind, executable bit and content of one archive root, independent of tar owner/time and gzip metadata. Nothing is written befo |

## Rust crates and binaries (8)
_source: rs/crates, rs/bins_

The server is Rust (workspace `rs/`); the Node tree (`core/`) is the twin that still serves what the Rust front has not taken over.

| kind | name | what it is |
|---|---|---|
| binary | sandbox-bridge-wasm | `sandbox-bridge.wasm` (noevia#999): the WebAssembly face of the `sandbox-bridge` crate, loaded by noevia-core's `code-sandbox/sandbox-bridge-wasm.cjs` under `SANDBOX_BRIDGE_IMPL=rust`. noevia-core pins its sha256 in `code-sandbox/sandbox-bridge.lock`. Separate |
| binary | tenant-assertion | `tenant-assertion check`: one request as a JSON object on stdin, the decision on stdout (noevia-services' diary/agent/tenant_assertion.py, TENANT_ASSERTION_IMPL=rust). Input (stdin only; the key never travels in argv or the environment): {"op":"verify","key":. |
| binary | web-supervisor | Native port of noevia `build/web-supervisor.sh`, the web image's entrypoint (inert: no image starts this binary yet; the script stays the entrypoint until a release switches it). noevia-server faces the network on UI_HOST:UI_PORT with Node behind it on UI_PORT |
| binary | workspace-restore-verify | `workspace-restore-verify verify`: one workspace ZIP on stdin, the decision on stdout (noevia-services' diary/agent/workspace_restore.py, WORKSPACE_RESTORE_VERIFY_IMPL=rust). Output: `accept <64 hex>` (the verified listing's SHA-256, see `Verified::listing_sha |

## Sidecar services and compose files
_source: services/, compose*.yaml_

Python sidecars live in `services/` (each also has a Rust twin in `rs/bins`).

| service | purpose |
|---|---|
| .github |  |
| diary | Diary Companion is Cowork's optional, independently runnable FastAPI service. It has no UI of its own (noevia web is its only client). It exposes `/api/*` storage and entry endpoints plus an OpenAI-compatible `POST /v1/chat/completions`, as |
| docling | Document extraction for noevia's project sources. **Opt-in**: with |
| laya | CPU-only typed decisions for Noevia, independent of the answering provider. This is |
| model-manager | The production image runs `noevia-model-manager` as its sole process owner on port 8090. |
| ocr |  |

Compose files and the services they define:

| file | services |
|---|---|
| compose.docling.yaml | docling, web |
| compose.embed.yaml | embed, model-loader, embed-next, web, diary |
| compose.llamacpp.yaml | llama, inference-gate, model-loader, web, diary |
| compose.n8n.yaml | n8n, web, n8n |
| compose.rerank.yaml | rerank, web, rerank |
| compose.yaml | laya, diary, web, ocr, laya, ocr |

## Product > Users
_source: PRODUCT.md_

## Users

The server's admin (the owner, technical, runs it on a home Unraid box) plus a few people they
invite to the same server. Each has their own account and private diary. Most use is in a desktop
browser; phones come second but everything has to work on them. (Confirmed 2026-09-18.)

## Product > Product Purpose
_source: PRODUCT.md_

## Product Purpose

noevia is a self-hosted AI workspace over a local model engine (llama.cpp): chat, projects with
sources, a private diary, MCP connectors with tool calling, model management and backups. Nothing
leaves the server unless the user connects something that sends it. Success means everyday AI work
without a cloud subscription, and the owner always knows what the model can touch.

## Product > Positioning
_source: PRODUCT.md_

## Positioning

A local, multi-user workspace that shows its machine: inference state, model fit against this
server's memory, and a human approval gate on every write. Hosted assistants can't truthfully
claim "runs on your box, and you can see it running".

## Product > Operating Context
_source: PRODUCT.md_

## Operating Context

The admin sets up, deploys and monitors from the browser (no terminal handoffs). Invited users chat,
keep a diary and use projects. Connectors include Google Drive (which also carries offsite
backups), Nextcloud and custom MCP servers added by URL. Skills and plugins come from a marketplace
of Claude-compatible repositories, any GitHub repo, your own imports and a curated noevia list.

## Product > Capabilities and Constraints
_source: PRODUCT.md_

## Capabilities and Constraints

- Tenant isolation between accounts; every write asks for approval (three approval actions).
- Voice is planned, not built: show it as unavailable, never as a working control.
- Out of scope for this web app: billing/plans, browser and computer use, desktop-app extensions,
  Reveal in Finder.
- Internal `cowork` identifiers (env vars, cookies, storage keys) are compatibility contracts.
- Stack: React 19 + Vite + plain CSS (no Tailwind), Node server.

## Product > Brand Commitments
_source: PRODUCT.md_

## Brand Commitments

Name: **noevia**, lowercase. The visual direction is pinned by the user's brief
(docs/ui-overhaul-master-prompt.md): Apple HIG discipline, Material 3 color roles with Ramps
Studio character, Aero/UniFi structural panes, Liquid Glass only on foreground controls. The
pre-2026-09-18 look is not a reference.

## Product > Evidence on Hand
_source: PRODUCT.md_

## Evidence on Hand

Real usage counts come from the server (tokens, replies, activity days). There are no customers,
testimonials, install counts or benchmarks to show; never fabricate them. Marketplace install
counts only when a source provides them.

## Product > Product Principles
_source: PRODUCT.md_

## Product Principles

1. Show real state: online/offline, loaded model and approval status are always truthful.
2. Setup happens in the app, one pane at a time. Never tell the user to paste a command.
3. Nothing fake: unavailable features look unavailable.
4. Private by default: the diary and each account's data stay theirs.

## Product > Accessibility & Inclusion
_source: PRODUCT.md_

## Accessibility & Inclusion

WCAG AA as a floor (primary text 7:1 on its surfaces), visible focus on every surface including
glass, 44px touch targets on phones, and reduced motion and transparency preferences honored.

## Service boundaries and migration contracts — spec
_source: docs/spec-service-boundaries.md_

# Service boundaries and migration contracts — spec

> Hostnames and network addresses in this document are illustrative examples, not live targets.

platform", workstream 1. Written 2026-09-25 from `main` at `a6663cc`. **Status: proposed, not
reviewed.** This document maps what exists, names the seams and proposes contracts. It does not
move code, change a Compose file, or authorise any routing, provider or model-lifecycle change
(see [§9](#9-what-this-does-not-authorise)).

Every architectural claim cites a file. The code was read for this document, but no server was
reachable from the session that wrote it: anything that depends on the live deployment-host
configuration (the Compose Manager copy, `.env`, which overlays are active) is marked
**[live: verify]** and has a matching check in [Appendix A](#appendix-a--live-verification-on-the-deployment-host).
The agent brief warns that its architecture notes are not a release snapshot
([agent-brief.md](agent-brief.md)); where this document and the brief disagree, the code cited
here wins until the appendix is run.

Diagrams are Mermaid. No other file in `docs/` uses Mermaid yet; GitHub renders it, and each
diagram is repeated as a table so the document still reads where Mermaid does not.

## Service boundaries and migration contracts — spec > Contents
_source: docs/spec-service-boundaries.md_

## Contents

1. [Summary of conclusions](#1-summary-of-conclusions)
2. [Current topology](#2-current-topology)
3. [Dependency and data-flow map](#3-dependency-and-data-flow-map)
   1. [Web process: mounts and their order](#31-web-process-mounts-and-their-order)
   2. [Core orchestration](#32-core-orchestration)
   3. [Inference and the model manager](#33-inference-and-the-model-manager)
   4. [MCP](#34-mcp)
   5. [Diary sidecar](#35-diary-sidecar)
   6. [Stateless and sandbox sidecars](#36-stateless-and-sandbox-sidecars)
   7. [Storage (WebDAV/S3)](#37-storage-webdavs3)
   8. [Auth, sessions and CSRF](#38-auth-sessions-and-csrf)
   9. [Secrets and `.env` ownership](#39-secrets-and-env-ownership)
   10. [Per-tenant state on disk](#310-per-tenant-state-on-disk)
4. [Extraction seams and verdicts](#4-extraction-seams-and-verdicts)
5. [Versioned internal API and compatibility contracts](#5-versioned-internal-api-and-compatibility-contracts)
6. [Migration plans](#6-migration-plans)
7. [Findings the map surfaced](#7-findings-the-map-surfaced)
8. [Recommendations for #268–#271](#8-recommendations-for-268271)
9. [What this does not authorise](#9-what-this-does-not-authorise)
- [Appendix A — live verification on the deployment host](#appendix-a--live-verification-on-the-deployment-host)

## Service boundaries and migration contracts — spec > 1. Summary of conclusions
_source: docs/spec-service-boundaries.md_

## 1. Summary of conclusions

- **The web process is already the core.** `apps/web/server/index.cjs` hosts the browser API,
  the chat loop, approvals, tool policy, MCP wiring, auth, secrets, the job store, the code-egress
  proxy, the DAV listener and noevia's own MCP listener. Tenant scope is an in-process
  `AsyncLocalStorage` (`requestScope`, `index.cjs`), and the approval gate is an in-memory map
  (`approvals.cjs`). Those two facts decide most verdicts: anything that needs tenant scope or
  approval state is cheapest and safest in the same process.
- **Every existing sidecar already sits on a real boundary**: a device (llama.cpp, the GPU), the
  Docker socket (model-loader), untrusted file parsing with resource caps (OCR, Docling), untrusted
  code (code-sandbox), a different runtime and irreplaceable state (Diary), or a separate model
  (Laya, embed). None of them should be merged back.
- **No new container is justified by the code today**, with one exception: the browser executor
  launches Chromium *inside the web process* — `index.cjs` passes a `launch` that calls
  `playwright.chromium.launch` into `browser-service.cjs` — whenever the operator has installed
  Playwright (an operator-installed module, not a package dependency). If it is ever enabled it
  needs the same sandbox treatment as Code mode. That is a boundary the code demonstrates.
- **The weakest existing contract is web → Diary.** The sidecar trusts `X-Cowork-User-ID` from any
  holder of one shared token, `DIARY_AUTH_TOKEN` may be empty (open mode), and each request carries
  the tenant's *decrypted* storage credential in `X-Cowork-Storage` (`diary.cjs`,
  `services/diary/agent/app.py`). Any Diary extraction or repository move (#271) should first
  harden this contract, not change the process layout.
- **One state file has two writers**: `models.ini` is written by the web process
  (`llamacpp-presets.cjs`) and by model-loader (`PUT /api/v1/sections/{name}`,
  `services/model-manager/app/api.py`). Any inference/model-lifecycle work (#269) should pick one
  owner before it picks a process boundary.

Per-seam verdicts are in [§4](#4-extraction-seams-and-verdicts); the four issue recommendations
are in [§8](#8-recommendations-for-268271).

## Service boundaries and migration contracts — spec > 2. Current topology (1/2)
_source: docs/spec-service-boundaries.md_

## 2. Current topology

Base stack: `compose.yaml` (web, diary, ocr, laya under a profile). Overlays:
`compose.llamacpp.yaml` (llama, model-loader, the `models` network), `compose.docling.yaml`
(docling), `deploy/examples/kiwix.override.yml` (kiwix), `deploy/examples/code-sandbox.override.yml`
(code-sandbox, the `code` network). The live `embed` service exists only in the live Compose
Manager override (recorded in [deployment.md](deployment.md), "Release ea57c83"); no repo file
defines it **[live: verify]**. The live Compose Manager project also has a
`docker-compose.override.yml` attaching the external `lemonade_default` network
([deployment.md](deployment.md) "Three copies of the compose config"); its members are not in any
repo file **[live: verify]** (Appendix A2). The roadmap lists ten live containers ([roadmap.md](roadmap.md),
"Where things stand").

```mermaid
flowchart LR
  browser((Browser)) -->|HTTPS via tunnel, :8021| web
  web -->|"/v1 chat (default, models)"| llama
  web -->|"/v1 embeddings (default)"| embed
  web -->|"/api/* + X-Cowork-* (default)"| diary
  diary -->|"/v1 chat, embeddings (default)"| llama
  web -->|"/api/v1 + X-Model-Loader-Token (models)"| loader[model-loader]
  loader -->|restart, logs, run| dock[(docker.sock)]
  web -->|"OCR (ocr, internal)"| ocr
  web -->|"extract (ocr, internal)"| docling
  web -->|"decide (laya, internal)"| laya
  web -->|"search (kiwix, internal)"| kiwix
  web -->|"ACP over TCP (code, internal)"| sandbox[code-sandbox]
  sandbox -->|"CONNECT via egress alias (code)"| web
  web -->|WebDAV / S3| storage[(Nextcloud / S3)]
  diary -->|WebDAV / S3| storage
  web -->|MCP JSON-RPC| mcpx[(remote MCP servers)]
```

Edge labels name the network each hop uses. The table below is authoritative for network
membership (a Mermaid node can sit in only one subgraph, so the diagram does not draw networks).

## Service boundaries and migration contracts — spec > 2. Current topology (2/2)
_source: docs/spec-service-boundaries.md_

| Service | Image and pin | Networks | Published port | Privilege or resource boundary | Defined in |
| --- | --- | --- | --- | --- | --- |
| web | `cowork-web:${COWORK_VERSION}` | default, ocr, laya; +models, kiwix, code via overlays | `${COWORK_PORT:-8021}:8021` | Holds all account state and secrets | `compose.yaml`, overlays |
| diary | `cowork-diary:${DIARY_VERSION:?}` | default | none (`expose: 8010`) | Python runtime, irreplaceable corpus state | `compose.yaml` |
| ocr | `cowork-ocr:${OCR_VERSION:?}` | ocr (internal) | none | read-only root, `cap_drop: ALL`, 1 GiB, 64 pids | `compose.yaml` |
| laya | `cowork-laya:0.3.5-noevia1` | laya (internal) | none | read-only, uid 1000, 6 GiB, own model | `compose.yaml` (profile `laya`) |
| llama | chat router, digest-pinned | models (behind inference-gate, #2115) | none | GPU render/card devices, 14 GiB | `compose.llamacpp.yaml` |
| inference-gate | `cowork-model-loader:${MODEL_MANAGER_VERSION:?}`, `noevia-inference-gate` | default, models | none (one host) | read-only, uid 65534, `cap_drop: ALL`, 512 MiB, no socket or model files | `compose.llamacpp.yaml` |
| model-loader | `cowork-model-loader:${MODEL_MANAGER_VERSION:?}` | models only | none | `/var/run/docker.sock`, token-gated | `compose.llamacpp.yaml` |
| docling | `cowork-docling:${DOCLING_VERSION}` | ocr (internal) | none | read-only, offline models, 6 GiB | `compose.docling.yaml` |
| kiwix | `kiwix-serve:3.7.0` | kiwix (internal) | none | read-only ZIMs | `deploy/examples/kiwix.override.yml` |
| code-sandbox | `cowork-code-sandbox:${CODE_SANDBOX_VERSION}` | code (internal) | none | read-only, uid 1000, `cap_drop: ALL`, 3 GiB | `deploy/examples/code-sandbox.override.yml` |
| embed | pinned llama.cpp, CPU | default, models | none | CPU-only embedding model | live override only **[live: verify]** |

## Service boundaries and migration contracts — spec > 3. Dependency and data-flow map > 3.1 Web process: mounts and their order (1/3)
_source: docs/spec-service-boundaries.md_

### 3.1 Web process: mounts and their order

`handleRequest` (`index.cjs`) first takes the inference maintenance gate for non-GET `/api/chat`
and `/api/diary/*` (`modelManager.enterInference`), then `handleRequestInner` authenticates once,
loads the workspace and runs everything inside `requestScope.run({ workspace, authn })`.
`handleRequestScoped` then applies security headers and mounts, in this order:

