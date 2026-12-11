---
name: noevia-self-architecture-3
description: Services, crates and how data flows between them (part 3 of 7)
version: c5ad4fa5
---

# Services, crates and how data flows between them

## Service boundaries and migration contracts — spec > 3. Dependency and data-flow map > 3.1 Web process: mounts and their order (2/3)
_source: docs/spec-service-boundaries.md_

| # | Mount (factory file) | Auth position | Calls into |
| --- | --- | --- | --- |
| 1 | `publicPage` (`routes/public-pages.cjs`) | before session | static text |
| 2 | `diaryRoutes.connector` (`routes/diary.cjs`) — `POST /api/diary-connector` | before session; own credential (`diary-connectors.cjs`) | `diary.cjs` → Diary sidecar |
| 3 | `webAddressRoutes` for `/api/instance`, `/.well-known/webauthn` (`routes/web-address.cjs`) | before session | `auth.cjs` |
| 4 | `authRoutes.open` (`routes/auth.cjs`) — the `publicAuthRoutes` set | before session; Origin checked on writes | `auth.cjs`, `secrets.cjs` |
| — | **Session gate**: `/api/*` not in `publicAuthRoutes` needs `authService.authenticate`; non-GET needs `originValid` and `csrfValid` | | `auth.cjs` |
| 5 | `featureRoutes` (`routes/features.cjs`) | session | `features.cjs`, `decision-settings.cjs` |
| 6 | `exportRoutes`, `importRoutes` (`routes/export.cjs`, `routes/import.cjs`) | session | `projects.cjs`, `chat-lists.cjs`, `conversation-import.cjs` |
| 7 | `accountRoutes` (`routes/account.cjs`) | session | `account-*.cjs`, `chat-retention.cjs` |
| 8 | `offsiteRoutes` (`routes/offsite-backup.cjs`) | session, admin | `offsite-service.cjs` |
| 9 | `connectorRoutes` (`routes/connectors.cjs`) | session | `drive-accounts.cjs`, `tool-policy.cjs` |
| 10 | `pluginDirectoryRoutes` (`routes/plugin-directory.cjs`) | session | two fixed public hosts |
| 11 | `mcpDirectoryRoutes` (`routes/mcp-directory.cjs`) | checks `authn` itself (OAuth callback) | `directory-mcp.cjs`, `mcp-oauth.cjs`, `mcp-wiring.cjs` |
| 12 | `webAddressRoutes` (admin part) | session, admin | `auth.cjs` |
| 13 | `researchRoutes`, `codeRoutes`, `browserRoutes` for `/api/projects/*` and `/api/code/active` | session, admin, feature flag | `research-service.cjs`, `code-service.cjs`, `browser-service.cjs` |
| 14 | `diaryRoutes.connectors` (`/api/profile/diary-connectors`) | session | `diary-connectors.cjs` |
| 15 | `projectRoutes` (`routes/projects.cjs`) | session | `projects.cjs`, `storage-client.cjs`, `documents.cjs`, `document-sources.cjs`, `rag.cjs`, `source-jobs.cjs` |
| 16 | `authRoutes.account` (profile, passkeys, sessions, `/api/admin/*`) | session | `auth.cjs`, `workspace.cjs`, Diary `DELETE /api/internal/tenant` |
| 17 | `storageRoutes` (`routes/storage.cjs`) | session | `storage-client.cjs`, `ssrf.cjs` |
| 18 | `approvalRoutes` (`routes/approvals.cjs`) | session | `approvals.cjs` |
| 19 | `toolboxRoutes` (`routes/toolboxes.cjs`) | session | `toolboxes.cjs`, `toolboxes-permitted.cjs`, `mcp-status.cjs` |
| 20 | `chatListRoutes` (`routes/chat-lists.cjs`) | session | `projects.cjs`, `chat-lists.cjs` |
| 21 | `providerRoutes` (`routes/providers.cjs`) | session (shared rows admin) | `providers.cjs`, `ssrf.cjs` |
| 22 | `usageRoutes` (`routes/usage.cjs`) | session | `usage.cjs`, `usage-summary.cjs` |
| 23 | `reasoningSettingsRoutes`, `samplingSettingsRoutes` | session | `reasoning-effort.cjs`, `sampling-presets.cjs` |
| 24 | `healthRoutes` (`routes/health.cjs`) | session | provider `/v1/models`, Diary `/api/health` |
| 25 | `modelRoutes` (`routes/models.cjs`) | session; `/api/model-manager/*` admin | `models.cjs`, `model-manager.cjs`, model-loader |
| 26 | `diaryRoutes.diary` (`/api/diary/*`) | session | `diary.cjs` → sidecar |
| 27 | `chatRoutes` (`routes/chat.cjs`) — `POST /api/chat` | session, rate limit | `chat.cjs`, `code-service.cjs` |
| 28 | Static files with SPA fallback (`static-files.cjs`) | none | `apps/web/dist` |

## Service boundaries and migration contracts — spec > 3. Dependency and data-flow map > 3.1 Web process: mounts and their order (3/3)
_source: docs/spec-service-boundaries.md_

Additional listeners in the same process, started under `require.main === module` in `index.cjs`:

| Listener | Bind | Auth | File |
| --- | --- | --- | --- |
| Main UI/API | `UI_HOST:UI_PORT` (`0.0.0.0:8021`) | session cookie + CSRF | `index.cjs` |
| DAV file sharing | `COWORK_DAV_PORT` (default 0 = off) | per-user app passwords; `X-Cowork-Dav-Proxy-Token` behind HTTPS | `dav.cjs`, `dav-settings.cjs` |
| noevia's own MCP | `127.0.0.1:MCP_INTERNAL_PORT` (default 0 = off) | 30-second HMAC token from `secretStore.derive('mcp-internal-token')` | `mcp-internal.cjs`, `mcp-internal-tools.cjs` |
| Code egress proxy | `CODE_EGRESS_BIND:CODE_EGRESS_PORT` (default bind: web's own address on the `code` network, resolved at start via its `CODE_EGRESS_HOST` alias; loopback if that does not resolve; off unless the port is set) | per-task grant token | `code-egress.cjs` (`startEgressFromEnv`, `resolveEgressBind`) |

The main UI/API and DAV listeners bind every interface, which includes web's address on the
internal `code` network when the code-sandbox override is in use. With `COWORK_CODE_NET_ADDR` set
(IPs and/or host names; the override sets `egress`), both refuse with a bare 403 any request whose
connection arrived on that address (`code-net-guard.cjs`, #853). The egress proxy is not wrapped.

Background work in the same process: `offsiteBackup.schedule()` (`offsite-service.cjs`), the Diary
backup worker (`diary-backup-worker.cjs`, `POST /api/storage-backup` every 30 s per enabled
tenant), MCP discovery warm-up, calibration/autotune recovery and the model folder sync
(`model-folder-sync.cjs`).

## Service boundaries and migration contracts — spec > 3. Dependency and data-flow map > 3.2 Core orchestration
_source: docs/spec-service-boundaries.md_

### 3.2 Core orchestration

| Concern | Files | State | Crosses a process today? |
| --- | --- | --- | --- |
| Chat loop | `chat.cjs` (built by `createChatHandler` in `index.cjs`), `tool-exchange.cjs`, `prompt-framing.cjs` | transcripts via `projects.cjs` `writeHistory` | Yes, outbound only: provider `/v1/chat/completions` (180 s / 300 s `AbortSignal.timeout` in `chat.cjs`), Diary `/v1/chat/completions` stream (`diary-stream.cjs`) |
| Routing | `auto-router.cjs`, `system-one-router.cjs`, `decision-endpoint.cjs`, `decision-settings.cjs` | `decision-log.cjs` in `DATA_DIR` | Laya over `COWORK_DECISION_URL` (1.5 s default deadline, `decision-settings.cjs`) |
| Approvals | `approvals.cjs` (gate), `routes/approvals.cjs` (decision), waited on in `chat.cjs` | **memory only**; 5 min timeout, 1 h chat-wide TTL | No |
| Tool policy | `tool-policy.cjs` (allow/ask/block in `cowork.db`), `toolboxes.cjs` (`isWriteTool`, `resolveTools`, `toolCapFor`, `toolTokenBudgetFor`), `toolboxes-permitted.cjs` | `cowork.db` | No |
| Toolboxes | `toolboxes.cjs`, `mcp-boxes.cjs`, `mcp-toolbox-manifest.cjs`, `mcp-servers.cjs` (`ENABLED_TOOLBOXES`), `chat-tool-routing.cjs`, `chat-skill-routing.cjs` | derived | Embeddings for routing via `rag.embed` |
| Context projection | `chat-context.cjs`, `context-log.cjs`, `tool-result-reduce.cjs`, `prefill.cjs` ([spec-context-projection.md](spec-context-projection.md)) | derived; record never rewritten | Summariser calls go to the provider |
| Durable jobs | `jobs.cjs` (append-only events in the tenant directory, "callers run the work in-process"), `source-jobs.cjs`, `diary-jobs.cjs`, `code-service.cjs` | tenant dir | No |
| Retrieval | `rag.cjs` (sqlite-vec per project under `DATA_DIR/rag`) | files | Embedding endpoint (`EMBEDDING_BASE_URL` or the inference base) |
| Usage | `usage.cjs`, `usage-summary.cjs` | tenant dir | No |

```mermaid
flowchart TB
  route[routes/chat.cjs] --> loop[chat.cjs loop]
  loop --> proj[chat-context.cjs projection]
  loop --> router[system-one-router.cjs / auto-router.cjs]
  loop --> tb[toolboxes.cjs resolveTools / isWriteTool]
  tb --> pol[tool-policy.cjs]
  loop -->|write tool| gate[approvals.cjs awaitApproval]
  gate <-->|decision| aroute[routes/approvals.cjs]
  tb --> exec[executeToolCall]
  exec --> mcpw[mcp-wiring.cjs executeMcpToolCall]
  exec --> kiwix[kiwix.cjs]
  exec --> drive[gdrive-tools.cjs]
  loop --> store[projects.cjs writeHistory]
  loop --> prov[(provider /v1)]
```

Everything in this box shares `requestScope` and the approval maps. That is why [§4](#4-extraction-seams-and-verdicts)
keeps it together.

## Service boundaries and migration contracts — spec > 3. Dependency and data-flow map > 3.3 Inference and the model manager
_source: docs/spec-service-boundaries.md_

### 3.3 Inference and the model manager

| Edge | Caller file | Target | Auth | Timeout |
| --- | --- | --- | --- | --- |
| Chat completions | `chat.cjs`, `research` tools in `index.cjs`, `auto-router.cjs` | provider base (`INFERENCE_BASE_URL`, live `http://inference-gate:8080/v1` per `compose.llamacpp.yaml` (#2115)) | `Authorization: Bearer INFERENCE_API_KEY` unless `local` (`providerHeaders`, `providers.cjs`) | 180 s / 300 s (`chat.cjs`), 120 s research |
| Embeddings | `rag.cjs` | `EMBEDDING_BASE_URL` (live `http://embed:8080/v1` **[live: verify]**) or inference base | **no** `Authorization` when `EMBEDDING_BASE_URL` is set (`rag.cjs`, `rag-embedding-endpoint.test.cjs`); `inferenceHeaders` (`index.cjs`) only on fallback to the inference base | in `rag.cjs` |
| Router lifecycle (load, unload, presets, calibration, autotune) | `llamacpp-manager.cjs` via `model-manager.cjs` (`MODEL_MANAGER_KIND=llamacpp`) | `MODEL_MANAGER_BASE_URL` = `http://inference-gate:8080` (#2115) | bearer as above | 60–120 s per verb |
| Preset file | `llamacpp-presets.cjs` (atomic temp-file rename) | `LLAMACPP_PRESET_PATH` = `/llamacpp-config/models.ini` (bind of `LLAMACPP_CONFIG_DIR`) | filesystem | — |
| Model-loader JSON API | `models.cjs` `managerFetch`, `routes/models.cjs` `/api/model-manager/*` proxy (admin only, path allowlist, system-model guards) | `MODEL_LOADER_URL` = `http://model-loader:8090/api/v1/*` | `X-Model-Loader-Token: MODEL_LOADER_TOKEN` (`services/model-manager/app/main.py` middleware; `/api/v1/health` exempt) | via `fetchJson` |
| Folder sync | `model-folder-sync.cjs` | model-loader `models`, `sections/{stem}/safe-defaults` | token | — |
| Model-loader → Docker | `services/model-manager/app/hw.py`, `services.py`, `bench.py` | `/var/run/docker.sock` | root-equivalent ([research-master-container.md](research-master-container.md)) | — |
| Model-loader → preset file | `services/model-manager/app/api.py` `PUT/DELETE /sections/{name}` | `/config/models.ini` (same host dir) | filesystem | — |
| Maintenance gate | `modelManager.enterInference` (`llamacpp-manager.cjs` `maintenance.enter`), taken in `handleRequest` and in research/RAG | in memory | — | — |

The web container mounts `LLAMACPP_MODELS_DIR` read-only and `LLAMACPP_CACHE_DIR` read-only for
header reads and sizing, and `LLAMACPP_CONFIG_DIR` at `/llamacpp-config` (read-only since #269). Model-loader
mounts `/models`, `/config` and `/data` read-write plus `docker.sock`, but not the cache; llama
mounts `/config` read-only (`compose.llamacpp.yaml`). Model-loader (`/config`) is the only
`models.ini` writer; before #295/#269 web (`/llamacpp-config`) wrote it too. Evidence,
calibration, autotune and download state live in web's `DATA_DIR`, keyed by a hash of
`MODEL_MANAGER_BASE_URL` (`index.cjs`).

## Service boundaries and migration contracts — spec > 3. Dependency and data-flow map > 3.4 MCP
_source: docs/spec-service-boundaries.md_

### 3.4 MCP

| Server mode (`MCP_SERVERS` `id|url|auth`, `mcp-servers.cjs`) | Credential sent | Credential source | File |
| --- | --- | --- | --- |
| `nextcloud` | `Authorization: Basic` + `X-Cowork-User-ID` | the account's storage connection, only if its origin is in `MCP_NEXTCLOUD_ORIGINS` | `mcp-wiring.cjs` `mcpAuthHeaders`, `createCredentialOriginCheck` |
| `bearer:NAME` | `Authorization: Bearer $NAME` | web env (for example `TAVILY_API_KEY`) | `mcp-wiring.cjs` `mcpStaticAuth` |
| `directory` (Plugins page) | per-account key or OAuth token | `directory-mcp.cjs`, `mcp-oauth.cjs`, encrypted with `secrets.cjs` | `mcp-wiring.cjs` |
| `internal` | 30 s HMAC token carrying `uid`/`pid` | `secretStore.derive('mcp-internal-token')` | `mcp-wiring.cjs` `mcpInternalAuth`, `mcp-internal.cjs` |
| `none` (default, including misspelt auth) | nothing | — | `mcp-servers.cjs` |

Protocol: `mcp.cjs` implements `initialize`, `tools/list`, `tools/call` only, 30 s default per
RPC, 8 MiB response cap. Discovery is lazy and per server; one failing server does not remove the
others' tools (`mcp-wiring.cjs`). Results are reduced to `TOOL_RESULT_CAP` (`tool-result-reduce.cjs`).
Every server today is an HTTP endpoint: remote, or the in-process loopback listener. **No MCP
server is a local process or container that noevia starts**, so there is nothing for a lifecycle
manager to supervise yet.

The internal listener re-establishes tenant scope *from the token* via `runAs` (`index.cjs`),
never from ambient state, and refuses a write presented with `w:0` (`mcp-internal.cjs`). Diary
reads go to the sidecar with `diaryHeaders()`; `diary_append` exists only with
`features.diaryMcpWrite`.

## Service boundaries and migration contracts — spec > 3. Dependency and data-flow map > 3.5 Diary sidecar
_source: docs/spec-service-boundaries.md_

### 3.5 Diary sidecar

| Direction | Endpoint(s) | Caller file | Headers | Timeout |
| --- | --- | --- | --- | --- |
| web → diary | `/api/months`, `/api/day` | `diary.cjs` corpus adapter | `Authorization: Bearer DIARY_AUTH_TOKEN` (if set), `X-Cowork-User-ID`, `X-Cowork-Storage` (base64url JSON; for a remote connection **including the decrypted secret**, from `authService.getStorage(userId, true)`), `X-Cowork-Legacy-Owner`, or `X-Cowork-Storage-Blocked` | 15 s |
| web → diary | `/v1/chat/completions` (streamed capture) | `chat.cjs` → `diary-stream.cjs` | same | stream |
| web → diary | `/api/files`, `/api/file`, `/api/directory`, `/api/workspace-ops`, trash, import/export, `/api/storage-status` | `routes/diary.cjs`, connector bridge in `diary.cjs`, `dav.cjs` via `index.cjs` `call()` | same | 60 s file routes and connector (`routes/diary.cjs`, `diary.cjs`); 15 s DAV `call()` (`index.cjs`); 600 s local exchange |
| web → diary | `/api/entries/append` | `index.cjs` internal MCP `diaryAppend` | same | 30 s |
| web → diary | `/api/storage-backup` | `diary-backup-worker.cjs` via `index.cjs` | same | 300 s |
| web → diary | `DELETE /api/internal/tenant` | `routes/auth.cjs` user deletion | bearer + `X-Cowork-User-ID` only | 15 s |
| web → diary | `/api/health` | `routes/health.cjs` | same | 5 s |
| diary → inference | `LLM_BASE_URL`, `LLM_AUX_BASE_URL` | `services/diary/agent/llm.py` | `LLM_API_KEY` | — |
| diary → storage | WebDAV/S3 | `services/diary/agent/webdav.py`, `s3_storage.py`, `managed_storage.py` | per-request descriptor, or `WEBDAV_*`/`S3_*` env | — |

Trust model, stated in the sidecar itself (`_tenant_state` docstring, `services/diary/agent/app.py`):
isolation is "network topology plus the shared DIARY_AUTH_TOKEN — any holder of that token can act
as ANY tenant". `check_auth` returns true when no token is configured (open mode). The Compose
healthcheck calls `/api/health` with the bearer and without a tenant (`compose.yaml`).

State: `/app/data` (`COWORK_DIARY_STORAGE` or `COWORK_STATE_DIR/diary`), holding
`users/<UUID>/managed-diary.db`, `managed-index.db`, the activation marker and locks
([spec-managed-diary.md](spec-managed-diary.md)).

## Service boundaries and migration contracts — spec > 3. Dependency and data-flow map > 3.6 Stateless and sandbox sidecars
_source: docs/spec-service-boundaries.md_

### 3.6 Stateless and sandbox sidecars

| Sidecar | Caller file | Contract | Auth | Timeout | Why it is separate |
| --- | --- | --- | --- | --- | --- |
| OCR | `ocr.cjs` | `POST OCR_BASE_URL` with bytes; `/health` (native `noevia-ocr`, #1071) | none; internal `ocr` network | 610 s | Untrusted PDFs/images parsed by Poppler/Tesseract; read-only, 1 GiB cap |
| Docling | `docling.cjs` (off unless `DOCLING_BASE_URL`) | `POST` document; `/health` (native `noevia-docling`, #1071) | none; internal `ocr` network | 3,900 s | Untrusted Office/PDF parsing, 669 MB of models, measured 4.8 GB peak, offline |
| Kiwix | `kiwix.cjs` (off unless `features.kiwix` and `KIWIX_URL`) | kiwix-serve HTTP, `redirect: 'error'` | none; internal `kiwix` network | 10 s | Third-party image, read-only data |
| Laya | `decision-endpoint.cjs` via `decision-settings.cjs` | `/health` and decision calls (`services/laya/server.py`) | none; internal `laya` network | 1.5 s default | Separate CPU model, 6 GiB |
| code-sandbox | `code-acp.cjs` `createAcpTransport` with `CODE_HARNESS_ENDPOINT` | one line naming the worktree, then the ACP stream (`services/code-sandbox/supervisor.cjs`) | none by design; reachability is the control (`services/code-sandbox/README.md`) | connection lifetime | Runs untrusted agent code; only exit is web's egress proxy |
| Browser executor | `index.cjs` (`launch` → `playwright.chromium.launch` **in the web process**, only if the operator installs `playwright`), injected into `browser-service.cjs`, `browser-executor.cjs`, `browser-policy.cjs` | in-process | per-task egress token | — | **Not separated** (see [§7](#7-findings-the-map-surfaced)) |

`code-acp.cjs` also supports `CODE_HARNESS_COMMAND`, which spawns the harness as a child of the web
process; `deploy/examples/code-sandbox.override.yml` warns against it.

## Service boundaries and migration contracts — spec > 3. Dependency and data-flow map > 3.7 Storage (WebDAV/S3)
_source: docs/spec-service-boundaries.md_

### 3.7 Storage (WebDAV/S3)

`storage-client.cjs` (with `s3-sign.cjs`, `s3-region.cjs`) is a library inside web. Callers:
`projects.cjs` (project folders, uploads, sync, `ownsFile`), `routes/storage.cjs` (test, browse,
Nextcloud login flow), `project-sweep.cjs`, `offsite-s3.cjs`. Outbound targets pass the
member-origin policy `createEndpointApproved` and `isPublicUrl` (`ssrf.cjs`). The per-account
connection lives in `cowork.db` `storage_connections`, secret encrypted and bound to the user id
(`auth.cjs` `getStorage`/`saveStorage`, `secrets.cjs` `enc:v2`). The Diary sidecar reaches the same
storage with the descriptor web sends per request ([§3.5](#35-diary-sidecar)); the env-level
`WEBDAV_*`/`S3_*` in `compose.yaml` are the legacy single-corpus path and are also read by
`handleRequestInner` for a one-time admin storage migration (`index.cjs`).

## Service boundaries and migration contracts — spec > 3. Dependency and data-flow map > 3.8 Auth, sessions and CSRF
_source: docs/spec-service-boundaries.md_

### 3.8 Auth, sessions and CSRF

All in `auth.cjs` over `DATA_DIR/cowork.db` (better-sqlite3): users, sessions, passkeys
(`WEBAUTHN_RP_ID`, `PUBLIC_ORIGIN`), invitations, recoveries, audit, storage connections, and a
key/value settings table reused by `features.cjs`, `tool-policy.cjs`, `directory-mcp.cjs`,
`mcp-oauth.cjs`, reasoning and sampling settings. Cookies: `cowork_session` (HttpOnly, SameSite=Lax)
and `cowork_csrf`, compared with the session's `csrf_hash` (`csrfValid`); `originValid` checks the
Origin against `PUBLIC_ORIGIN` plus `ADDITIONAL_TRUSTED_ORIGINS`. `LEGACY_AUTH_COMPAT` (default
`false`) enables the old bearer path using `UI_AUTH_TOKEN`, which **defaults to
`DIARY_AUTH_TOKEN`** (`index.cjs`). `TRUST_PROXY` controls client-address derivation. The LLM rate
limiter is in memory (`createRateLimiter`, `index.cjs`).

## Service boundaries and migration contracts — spec > 3. Dependency and data-flow map > 3.9 Secrets and `.env` ownership
_source: docs/spec-service-boundaries.md_

### 3.9 Secrets and `.env` ownership

| Secret | Owner (reads it) | Stored | Sent to | File |
| --- | --- | --- | --- | --- |
| `secrets.key` (+ `.previous` / `SECRETS_KEY_PREVIOUS`) | web | `DATA_DIR/secrets.key`, 0600 | nobody; `derive()` for sub-keys | `secrets.cjs`, rotation `secrets-rotate.cjs` |
| Storage connection secrets | web | `cowork.db`, `enc:v2` bound to user | Diary sidecar (`X-Cowork-Storage`), Nextcloud MCP (Basic), storage hosts | `auth.cjs`, `diary.cjs`, `mcp-wiring.cjs` |
| Provider API keys | web | `DATA_DIR/users/<id>/providers.json` and shared providers, encrypted | provider | `workspace.cjs`, `providers.cjs` |
| MCP directory keys, OAuth tokens | web | `cowork.db`, encrypted | that MCP server only | `directory-mcp.cjs`, `mcp-oauth.cjs` |
| Google Drive tokens | web | token files in `DATA_DIR`, key from `secretStore.derive('google-drive-user')` | Google | `drive-accounts.cjs`, `gdrive.cjs` |
| `DIARY_AUTH_TOKEN` | web **and** diary | `.env` | diary | `compose.yaml` |
| `MODEL_LOADER_TOKEN` | web **and** model-loader | `.env`, required by Compose | model-loader | `compose.llamacpp.yaml` |
| `INFERENCE_API_KEY`, `AUX_INFERENCE_API_KEY` | web, diary | `.env` | engine | `compose.yaml` |
| `TAVILY_API_KEY` and other `bearer:` names | web | `.env` | that MCP server | `compose.yaml`, `mcp-wiring.cjs` |
| `WEBDAV_PASSWORD`, `S3_SECRET_ACCESS_KEY`, `S3_SESSION_TOKEN` | web, diary | `.env` (legacy corpus) | storage | `compose.yaml` |
| `GOOGLE_OAUTH_CLIENT_SECRET` | web | `.env` | Google | `index.cjs` |
| `COWORK_DAV_PROXY_TOKEN` | web | `.env` | reverse proxy in front of DAV | `dav-settings.cjs` |
| `CODE_ENGINE_API_KEY` | web → written into harness config | `.env` | sandbox harness | `index.cjs`, `code-harness-config.cjs` |
| Code relay token (#1853) | web → written into harness config, per run | minted per Executor run, revoked at its end; never stored | web's relay (`CODE_ENGINE_RELAY_PORT`) | `code-machine.cjs`, `code-harness.cjs` |

The effective `.env` is operator-owned and kept private. Its actual location and access
controls belong in the local runbook; see [deployment.md](deployment.md). The web keys Compose may pass are listed in
`deploy/preflight/web-env-keys.txt` and checked by `apps/web/server/deployment-config.test.cjs` and `deploy/preflight/up.sh`.
Three Compose copies must be kept in step by hand (repo, `deploy/examples/unraid-compose-manager.yml`,
the operator-selected Compose Manager file) — see [deployment.md](deployment.md).

## Service boundaries and migration contracts — spec > 3. Dependency and data-flow map > 3.10 Per-tenant state on disk
_source: docs/spec-service-boundaries.md_

### 3.10 Per-tenant state on disk

| Path (inside container) | Host binding | Contents | Owner | Tenant key |
| --- | --- | --- | --- | --- |
| web `/app/server/ui-data` (`UI_DATA_DIR`) | `COWORK_WEB_STORAGE` or `COWORK_STATE_DIR/web` | `cowork.db`, `secrets.key`, decision log, evidence/calibration/autotune/download state, `model-folder-sync.json`, offsite state | web | global |
| `ui-data/users/<uuid>/` | same | `projects.json`, `providers.json`, `free-chats.json`, `auto-roles.json`, `history-*.json`, jobs, usage, `migration.json` | web | directory name validated as UUID (`workspace.cjs` `userDir`) |
| `ui-data/rag/<projectId>.db` (`RAG_DIR`) | same | sqlite-vec index | web | project id, searched with `userId` (`rag.cjs`) |
| diary `/app/data` | `COWORK_DIARY_STORAGE` or `COWORK_STATE_DIR/diary` | `users/<uuid>/managed-diary.db`, `managed-index.db`, markers, locks, legacy `index.db` | diary | `X-Cowork-User-ID` |
| model-loader `/data` | `MODEL_LOADER_DATA_DIR` | its SQLite (prompts, benchmarks, badges, downloads) | model-loader | global, admin-only |
| `/models`, `/config/models.ini`, `/cache` | `LLAMACPP_MODELS_DIR`, `LLAMACPP_CONFIG_DIR`, `LLAMACPP_CACHE_DIR` | GGUFs, presets, engine cache | shared (see [§7](#7-findings-the-map-surfaced)) | global |
| `/workspaces` | `code-workspaces` volume | repositories and task clones | web creates, sandbox writes | per task |

Backups: [deploy/backups/README.md](../deploy/backups/README.md) and the off-site service
(`offsite-service.cjs`); the managed-Diary spec requires the Diary state dir, `cowork.db` and
`secrets.key` together ([spec-managed-diary.md](spec-managed-diary.md)).

## Service boundaries and migration contracts — spec > 4. Extraction seams and verdicts (1/3)
_source: docs/spec-service-boundaries.md_

## 4. Extraction seams and verdicts

Rule used: **a seam moves to a separate container only if that adds a deployment boundary
(independent release, resource or device isolation) or a security boundary (a privilege,
credential or untrusted input kept away from the rest).** Otherwise it stays in-process and this
section says so.

## Service boundaries and migration contracts — spec > 4. Extraction seams and verdicts (2/3)
_source: docs/spec-service-boundaries.md_

| # | Seam | What crosses it today | Separate container adds | Verdict |
| --- | --- | --- | --- | --- |
| S1 | Browser UI (static SPA) ↔ core API | Same-origin HTTP: `cowork_session` + `cowork_csrf` cookies, JSON and SSE on `/api/*`; the build in `apps/web/dist` served by `static-files.cjs` | Deployment only: a UI release without restarting core (chats in flight, in-memory approvals). **No security boundary** — the browser holds no service credential either way, and the cookie is same-origin | **Contract now, container optional.** Version the `/api` contract ([§5](#5-versioned-internal-api-and-compatibility-contracts)); a static-only container behind the same origin is acceptable later if release cadence demands it |
| S2 | Core HTTP layer ↔ orchestration (chat loop, approvals, toolboxes, projection, jobs) | In-process calls, `requestScope`, approval maps, `cowork.db` handle | Nothing. Splitting would need a network copy of tenant scope and approval state and would add a place where policy could be bypassed | **In-process.** |
| S3 | Auth, sessions, CSRF | `cowork.db` shared with features, tool policy, storage, MCP stores | Nothing; an auth service would still need every route to trust its answer | **In-process.** |
| S4 | Secrets store | `secrets.key`, `derive()`, encrypt/decrypt in `auth.cjs`, `workspace.cjs`, `directory-mcp.cjs`, `mcp-oauth.cjs`, `drive-accounts.cjs` | A vault process would still hand plaintext back to web for every outbound call | **In-process.** |
| S5 | Storage client (WebDAV/S3) | Outbound HTTPS with the account's credential | Nothing; it is a library | **In-process.** |
| S6 | Inference engine (llama, embed) | OpenAI-compatible `/v1`, bearer optional | Device and memory isolation (GPU devices, 14 GiB) | **Already separate; keep.** |
| S7 | Model-loader | `/api/v1/*` + `X-Model-Loader-Token`; shared `models.ini`, models and cache dirs | Docker-socket isolation (root-equivalent) on a network the Diary cannot reach | **Already separate; keep.** Do not add features that widen its socket use |
| S8 | Model lifecycle logic in web (`llamacpp-manager.cjs`, `llamacpp-full-autotune.cjs`, `llamacpp-calibration.cjs`, `llamacpp-presets.cjs`, `model-folder-sync.cjs`) | Router `/models/*` calls, preset writes, maintenance gate taken by chat/RAG/research | Only a single-writer home for `models.ini`. Moving the maintenance gate out of web would turn an in-memory check on every chat into a network call | **In-process for now**; resolve the dual writer first ([§6.3](#63-m3--one-owner-for-modelsini)) |
| S9 | MCP wiring and credential selection (`mcp-wiring.cjs`) | Per-server headers chosen per call from `requestScope`; results reduced in core | Nothing today: every server is remote HTTP or loopback, none is started by noevia | **In-process.** Revisit only for locally run servers ([§8](#8-recommendations-for-268271)) |
| S10 | noevia's own MCP listener | Loopback HTTP, HMAC token → `runAs` | Nothing; it needs project files, RAG and the Diary client that live in core | **In-process** (already a separate listener, not a separate process) |
| S11 | Diary sidecar | `/api/*` and `/v1/*` + bearer + `X-Cowork-*` headers; shared LLM endpoint | Runtime (Python), irreplaceable state, its own release (`DIARY_VERSION`) | **Already separate; keep. Harden the contract** ([§6.2](#62-m2--diary-tenant-assertion)) |

