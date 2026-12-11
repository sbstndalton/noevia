---
name: noevia-self-architecture-1
description: Services, crates and how data flows between them (part 1 of 7)
version: 86d564a9
---

# Services, crates and how data flows between them

## Rust crates and binaries (1) (1/3)
_source: rs/crates, rs/bins_

The server is Rust (workspace `rs/`); the Node tree (`core/`) is the twin that still serves what the Rust front has not taken over.

## Rust crates and binaries (1) (2/3)
_source: rs/crates, rs/bins_

| kind | name | what it is |
|---|---|---|
| crate | ag-ui-core | Core type library for the AG-UI protocol (vendored from ag-ui-protocol/ag-ui, MIT; see VENDORED.md), extended for Noevia. |
| crate | autoengine-link | Noevia's thin link to the autoengine planner (owner 2026-11-18: the model engine and its tuning are the autoengine's; Noevia only calls it). Three parts, each small: - [`PlanCommand`] / [`run_plan`]: `ae-plan plan GGUF --hw FILE --rules FILE --images LIST --no |
| crate | autorouter | Autorouter v2.1 — Unified Harness Router & Specialist Arbiter. Gated behind `AutorouterConfig::enabled` (`autoRouterV2`, default **OFF**). Consumes L2's `QueueDepthProvider` and `ThinkingPolicyProvider` via traits so there is zero file overlap with L2's router |
| crate | backend-runtime | Experimental native execution implementation. Not wired into the production front. Existing migration and activation gates still apply; this crate does not claim parity. |
| crate | backend-telemetry | noevia#1318 step 3c: the model manager's passive request telemetry, ported from noevia-services `model-manager/app/telemetry.py`. The pure parts, matching Python to the bit: - [`parse_log`] (`parse_log`): `docker logs -t` text of one backend into the request s |
| crate | boot-schema | cowork.db's boot schema (track R12): what core's start does to `UI_DATA_DIR/cowork.db` before it serves anything, for the front to do once Node no longer starts first (the removal release calls `noevia-server --ensure-schema`; nothing calls it before). In core |
| crate | browser-cdp | Browser mode's production engine: crate browser-task's [`engine`] traits over the Chrome DevTools Protocol, driving an external headless Chromium (a container exposing `--remote-debugging-port` on the deployment's private network). `NOEVIA_BROWSER_ENGINE` ([`E |
| crate | browser-policy | noevia-core's `server/browser-policy.cjs` in Rust, exported from `dav-parse.wasm` (the BROWSER_POLICY_IMPL switch is retired): what noevia decides before every browser action, from the facts the executor read off the real page (never from the model's descripti |
| crate | browser-task | Browser mode as a project feature (core server/browser-service.cjs, browser-executor.cjs and the answers of routes/browser.cjs), in Rust for the front (Rust port track R5, shift 2). One task is one durable job (kind `browser`, server-projects' task store, the  |
| crate | calendar-tools | In-app calendar, to-do and contact tools over CalDAV/CardDAV (noevia#2767, slice L): the `calendar` box definition, strict argument parsing, the request bodies, a bounded multistatus reader, and a bounded iCalendar/vCard reader and writer, with the model-facin |
| crate | chat-egress | One pure per-call tool egress gate and cloud hold for a chat turn (#844 PR-A): what noevia-core `server/chat.cjs` decides for every tool call and every tool result of a turn that answers through an external provider or a cloud route, so the native executor can |
| crate | chat-graph-pages | A user's chats and projects as an outliner graph, in the plain-markdown page/journal file format (file format only: no outliner code, no server, nothing hosted). [`render`] is pure and deterministic: the same [`GraphInput`] gives the same [`GraphOutput`], byte |

## Rust crates and binaries (1) (3/3)
_source: rs/crates, rs/bins_

| crate | chat-graph-writer | Writes one user's chats, projects and daily journals into their outliner graph folder, in the plain-markdown page/journal file format (file format only: no outliner code, server or sync service), without ever overwriting what the user wrote there (noevia#3488, |
| crate | chat-prepare | The native chat turn's preparation (track R8, phase 2): the system message and the replayed history of a turn, as noevia-core's `server/chat.cjs` `handleChat` builds them before routing (its `sysParts`, `msgs` and `wire`). Slice P1: a turn without a project; s |
| crate | chat-turn | The native chat turn (track R8): noevia-core's `chat.cjs` turn from the point core hands a prepared turn off (rust-chat-native.cjs, the `prepared` frame) to its saved end, replayed against recorded Node turns (`tests/record_turns.cjs`, `tests/native_turns.rs`) |
| crate | chat-upstream | The provider call path of a native chat turn: what noevia-core `chat.cjs` does between the settled route and the first byte sent to the provider (lines ~1009-1440 and the call sites at ~1911/2116/2277), in Rust, for the turns `rust-chat-native.cjs` still refus |
| crate | cli-runner-proto | The private protocol between `noevia-server` (web) and the CLI runner (`bins/cli-runner`), subscription sign-in slice 1 (plan 2026-12-04 §D; contract `2026-12-04-cli-runner-contract.md`). - [`Cli`]: the three official programs the runner may start (`claude`, ` |
| crate | code-acp | noevia-core `server/code-acp.cjs` in Rust (R7): the minimal Agent Client Protocol client a Code task's harness is driven through. JSON-RPC 2.0, one JSON object per line, over the sandbox's TCP endpoint (`socket`: one noevia start line first, then the ACP strea |
| crate | code-actions | noevia-core's `server/code-actions.cjs` in Rust, exported from `dav-parse.wasm` (the CODE_ACTIONS_IMPL switch is retired). code-actions.cjs is the CodeHarness contract v0: it reads one ACP tool call of a coding agent into noevia's own action classes, decides w |

## Rust crates and binaries (2) (1/3)
_source: rs/crates, rs/bins_

The server is Rust (workspace `rs/`); the Node tree (`core/`) is the twin that still serves what the Rust front has not taken over.

## Rust crates and binaries (2) (2/3)
_source: rs/crates, rs/bins_

| kind | name | what it is |
|---|---|---|
| crate | code-engine-relay | Core's Code engine relay (code-machine.cjs `createEngineRelay`, noevia#1853 and the #1876 hardening), ported for the Rust front: noevia-server code_relay.rs runs it behind NOEVIA_RUST_CODE_RELAY=1. When the Code role (or Smart, its fallback) runs on an inferen |
| crate | code-harness | noevia-core's Code harness in Rust, its pieces so far: `server/code-meta.cjs` ([`meta`]), `server/code-tool-schemas.cjs`, the Executor guard ([`tool_schemas`]), and code-harness.cjs's `defaultFiles`, the agent's file API ([`files`]). The session itself (`creat |
| crate | code-harness-config | The harness's own configuration files, ported from noevia-core `server/code-harness-config.cjs` (spec-agent-execution §3). A coding harness takes its permissions and its model endpoint from files it treats as authoritative, so noevia writes those files before  |
| crate | code-net-guard | noevia-core's `server/code-net-guard.cjs` decisions in Rust, exported from `dav-parse.wasm` (CODE_NET_GUARD_IMPL). The guard refuses (bare 403) a request that arrived on web's own address on the internal code network, so a sandboxed Code task cannot reach the  |
| crate | code-pipeline | noevia-core's Code pipeline in Rust, its model-free and I/O-free pieces: from `server/code-pipeline.cjs` the constants, the Executor's brief (`renderExecutorBrief`), the plan hash (`planHashOf`), the stage-deadline text, the feedback after failed tests or a `r |
| crate | code-verify | noevia-core `server/code-verify.cjs` and `server/code-pipeline-verify.cjs` in Rust (R7): server-measured verification for Code tasks (#703, part of #511), and the adapter the pipeline (#705) reads it through. After the Executor's work is on the branch the pipe |
| crate | code-workspace | noevia-core `server/code-workspace.cjs` in Rust (R7 step 2, part 1): one writer per workspace. A Code task never runs in the registered repository's own tree; it gets a git worktree (or, when the harness runs as another user, a `git clone --shared`) on its own |
| crate | completeness-report | noevia-core's `server/completeness-report.cjs` in Rust, exported from `dav-parse.wasm` (COMPLETENESS_REPORT_IMPL). Given a derived job (jobs.cjs `derive()`, as `JSON.stringify` writes it) and the caller's expected artifact names, [`build`] gives: - the five na |
| crate | current-time | noevia-core's built-in chat tool `get_current_time` (the branch of `toolboxes.cjs` runToolCall) and `current-time-part.cjs` calendarFacts/factsLine, replayed byte for byte on recorded Node 22 output (tests/fixtures/current-time-node.v1.json). The tool answers  |
| crate | dav-parse | Bounded WebDAV PROPFIND (`Depth: 1`) listing parser (noevia#967, strangler slice 4). A multistatus body comes from a storage server the user (or an administrator) configured, so every byte is untrusted. This crate is a byte-for-byte port of the JS reference in |
| crate | decision | noevia-core's `server/decision/index.cjs` pure checks in Rust, exported from `dav-parse.wasm` (DECISION_IMPL). The decision layer never carries authority: the caller passes the allowed options or items and a fallback, and a backend's answer is used only if it  |

## Rust crates and binaries (2) (3/3)
_source: rs/crates, rs/bins_

| crate | diary-answer | The Diary's answering runtime (R9): the exchange deadline and the async model client, over the I/O-free protocol of `diary-core::llm`. Nothing calls this crate in production yet; it is wired behind `DIARY_RUST_ANSWER` (off by default) in a later step. |
| crate | diary-backup-format | Pure `noevia-diary-backup-v1` format, not workspace ZIP or whole-app backup. No filesystem, database, network, activation or clock operations. |
| crate | diary-backup-run | Shared snapshot, immutable manifest and backup bookkeeping orchestration. |
| crate | diary-core | Pure pieces of the Diary language-model and retrieval core (R9 head start). Ported from `diary/agent/util.py` and `diary/agent/retrieval_trace.py` on the Python service. Nothing here does I/O, reads the environment or touches the database; nothing calls this c |
| crate | diary-corpus-backend | The Diary's corpus storage backends for tenants that are not on app-managed storage, ported from noevia-services `diary/agent/`: the backend contract and factory (`storage.py`), dedicated tenant volumes (`dedicated_storage.py`), the local-folder backend (`loca |
| crate | diary-corpus-parse | Pure tolerant Diary parsing and retrieval chunk projection (#1071). No storage, editing, rendering, model calls, or production consumer. |
| crate | diary-corpus-write | Pure Diary corpus rendering, marker, edit and month-append transforms. These functions mirror the format-level Python corpus helpers. They do no filesystem, journal, authorization, service, or model work. Callers retain consent, duplicate protection and write  |
| crate | diary-entity-focus | Pure Diary entity focus and post-search candidate decisions. Temporal filtering is supplied as a validated original-rank partition by the caller. |
| crate | diary-index-transform | Pure transformations for Diary's INDEX.md format. This crate does no IO, journal work, authorization, clock reading, or service selection. |
| crate | diary-operator | Offline operator support. Never starts a Diary server or contacts storage. |
| crate | diary-retrieval | The Diary's chunk index (ported from `diary/agent/retrieval.py` and `vector_slots.py`) and the embedding profile, configuration and address guard (`diary/agent/embedding.py`, see [`embedding`]). One SQLite file per tenant holds the chunks of every month file a |
| crate | diary-score-gap | Pure score-gap leaf from noevia-services diary/agent/score_gap.py. This foundation has no production consumer yet. The host retains config parsing, Python score coercion, entity/time focus, row ownership, and safe trace assembly. Pass scores after focus filter |
| crate | diary-storage-backoff | Pure decisions for Diary remote-storage cooldowns. No HTTP transport, credentials, registry, mutex, filesystem, database, or wall/monotonic clock is owned here. The caller supplies clock samples and serializes access to a gate shared by one credential fingerpr |

## Rust crates and binaries (3) (1/3)
_source: rs/crates, rs/bins_

The server is Rust (workspace `rs/`); the Node tree (`core/`) is the twin that still serves what the Rust front has not taken over.

## Rust crates and binaries (3) (2/3)
_source: rs/crates, rs/bins_

| kind | name | what it is |
|---|---|---|
| crate | diary-temporal-focus | Diary temporal anchor parser and ranked candidate cutoff. |
| crate | diary-workspace-export | Bounded, filesystem-free authoring of Diary workspace ZIP exports (#1071). See README.md for the versioned stdin framing and refusal contract. |
| crate | diary-workspace-import-apply | Opt-in source-half of managed Diary import APPLY (#1071). No service selector is wired. Owns one existing SQLite transaction, never creation, migration, networking or indexing. |
| crate | diary-workspace-rules | Pure legacy-compatible rules used by the managed Diary workspace. This crate owns no database, filesystem, HTTP, or process boundary. Its caller supplies the configured paths and locale month names from the Python store. Legacy capsule reads intentionally acce |
| crate | diary-workspace-transaction | Source-only transactional workspace engine. Production activation and its schema/backup migration are deliberately outside this crate. |
| crate | docling-extract | The Docling service's extraction policy in Rust: a port of noevia-services docling/extract.py `extract()`, `_figures()`, `_clean_native()`, `_visible()`, `_env_int()` and the non-engine half of `_convert()` (page range and admission limits). Port of the behavi |
| crate | docling-service | Bounded Docling engine transport. HTTP ownership lives in this crate, not Python. |
| crate | document-read | What a stored project document says about itself and its pages: noevia-core `server/document-sources.cjs` `notes`, `noteText`, `problem`, `problemNotes`, `notice` and `readPages`, answer for answer, recorded from core (`tests/record_document_read.cjs`). Node s |
| crate | docx-text | Bounded DOCX main-body text, a port of noevia-services' `ocr/docx_text.py` `extract_docx` (noevia#981): the ZIP end-of-central-directory pre-check, member count / size / encryption / compression-ratio limits, the DOCTYPE/ENTITY and encoding refusal, and the wa |
| crate | drive-tools | The pure half of noevia-core's `server/gdrive-tools.cjs` (the Google Drive toolbox), in Rust. What is here, each with the Node function it ports: - [`Tool`], [`TOOLS`], [`Tool::label`], [`Tool::is_write`]: the seven tools in the order and words Settings lists  |
| crate | edit-target-lookup | noevia-core `project-edit-target.cjs` `resolveEditTarget` and `targetDigest` over a project as JSON (track R14 step 3): the stored path a project edit tool call would change, with the storage account a move into the project folder is bound to, or the model-rea |
| crate | egress | Policy core of noevia's code-task egress proxy, ported from `apps/web/server/code-egress.cjs` and `ssrf.cjs` (`isPrivateIp`). Deny by default: a request needs a live task token, a target on the web ports, a host on the task's list, and only public addresses be |
| crate | egress-issuer | The native issuer of the code-sandbox egress proxy's control key and signed task grants, ported from noevia-core `code-egress-control.cjs` (kept as the oracle in `tests/reference/`). The Rust front is the only issuer: it generates, persists, publishes and rota |
| crate | embedding-admin | noevia-core's `server/routes/embedding.cjs` (#1636, #1668, #1686) in Rust: the parts of `POST /api/embedding` that decide an answer without touching state. - [`read_request`]: `handle()` and `apply()` up to the first state read. Either the request the Node cod |

## Rust crates and binaries (3) (3/3)
_source: rs/crates, rs/bins_

| crate | embedding-migration | noevia-core's embedding model switch in Rust (track R11): the decisions behind `GET`/`POST /api/embedding`, over a [`Host`] the front implements. - [`target`]: `embedding-config.cjs` `normalizeTarget`, `seedFromEnv`, identity and `sameTarget`; `embedding-profi |
| crate | embedding-worker | Native embedding-service refresh, migration and durable source outbox execution. Server lifecycle is gated by paired ownership proof. Adapters enforce the storage fences documented by [`Host`]. |
| crate | engine-facts | The facts noevia-core still supplies to the Rust front, computed in Rust (track R11). Pure: the caller reads the environment, the account's files and the inference machines registry and passes them in; nothing here touches a file, the network or a clock. - [`p |
| crate | framing-reasoner | noevia-core's `server/framing-reasoner.cjs` reasoner completion and admission decision in Rust (port queue 41a): [`EngineCompletion`] is `createEngineCompletion` (with plan-constrained-decoding.cjs `requestPlanArtifact` / `constrainedPayload`), and [`admit_rea |
| crate | gguf | Bounded GGUF metadata reader for noevia (strangler slice of `<noevia-services>/model-manager/app/gguf_meta.py`). [`read_raw`] / [`read_raw_bytes`] parse the key/value header without trusting any declared length; [`summarize`] builds the same summary shape the  |
| crate | gguf-memtest | Test-only crate. Its integration tests install a counting global allocator (the only `unsafe` in the workspace) to measure peak heap use of `gguf`, the way noevia's Python tests use tracemalloc. It exports nothing and is never published. |
| crate | hw-baseline | The hardware baseline for a downloaded model (noevia#3068 part 2): a pure, deterministic rule table from what the machine reports ([`HardwareFacts`]: `/api/models/hardware` and the machine probes), what the GGUF header says ([`ModelFacts`]: gguf-meta `summariz |

## Rust crates and binaries (4) (1/3)
_source: rs/crates, rs/bins_

The server is Rust (workspace `rs/`); the Node tree (`core/`) is the twin that still serves what the Rust front has not taken over.

## Rust crates and binaries (4) (2/3)
_source: rs/crates, rs/bins_

| kind | name | what it is |
|---|---|---|
| crate | js-json | JSON with JavaScript's semantics, for Rust ports of Node route handlers (full-Rust migration M3): what `JSON.parse` gives a handler, what `JSON.stringify` sends back, and the coercions handlers apply to body fields (`String(v)`, `!!v`, `typeof`). - [`parse`] o |
| crate | kiwix-tools | noevia-core `server/kiwix.cjs` (`createKiwixTools`, D9) in Rust: the read-only "Offline Wikipedia" built-in toolbox, `wikipedia_search` and `wikipedia_read`, over an internal kiwix-serve. Behaviour, not lines: `tests/fixtures.rs` replays `tests/fixtures/kiwix- |
| crate | llamacpp-autoconfig | noevia-core's `server/llamacpp-autoconfig.cjs` in Rust, exported from `dav-parse.wasm` (LLAMACPP_AUTOCONFIG_IMPL). The pure sizing logic only; reading the GGUF header, file sizes, presets and the budget stays in JS, and nothing here starts llama.cpp or loads w |
| crate | llamacpp-presets | noevia-core's `server/llamacpp-presets.cjs` validation in Rust, exported from `dav-parse.wasm` (LLAMACPP_PRESETS_IMPL): which llama.cpp preset options the web may write and in which range. Preset values end up on llama-server's command line, and an oversized o |
| crate | mcp-client | The pure parts of noevia-core's `server/mcp.cjs` (the streamable-http MCP client), in Rust. What is here: - the protocol constants and timeouts (`PROTOCOL_VERSION`, `CLIENT_INFO`, the `rpc` and `listTools`/`callTool`/`disconnect` defaults, `MAX_RESPONSE_BYTES` |
| crate | mcp-servers | noevia-core's `server/mcp-servers.cjs` in Rust, exported from `dav-parse.wasm` (MCP_SERVERS_IMPL): - [`parse_servers`]: `parseMcpServers(env)`. `MCP_SERVERS` is a comma-separated list of `id\|url\|auth` entries (auth `none`, `nextcloud`, `internal` or `bearer:EN |
| crate | mem-return | #1833: the Rust front builds tens of MiB per export in a blocking-pool thread's arena and frees it, but glibc keeps much of the freed heap, so a long-running front sits above one export's peak. [`trim`] asks glibc to return it. A no-op on every other target. |
| crate | model-card-settings | A model hub card's recommended settings, parsed from the repo's files (noevia#3068 part 1). When a model is downloaded, Noevia reads what its makers recommend: sampling per mode (default, thinking, non-thinking and named task modes such as "general" or "math") |
| crate | model-decider | Which of an Automatic turn's models fits the request best. Today's choice (noevia-core `auto-router.cjs` and `system-one-router.cjs`, ported in `chat-prepare`) reads the message and names a role: Fast, Smart or Code. It never looks at what the role's model mea |
| crate | model-manager-proxy | noevia-core's `/api/model-manager/*` proxy (`routes/models.cjs`, the model-manager block with the write prelude and the wrapper around `handle`), as decisions over a [`Host`] the server implements: the HTTP calls, the shared folder-scan cache, the inference ga |
| crate | model-pull | The model pull and the MTP artifact check noevia-core still answers, ported as pure functions over a [`Host`] (track R11), from `routes/models.cjs`, `models.cjs` `deriveUserModelName`, `model-manager.cjs`, `llamacpp-manager.cjs` (`pull`, `headers`), `llamacpp- |

## Rust crates and binaries (4) (3/3)
_source: rs/crates, rs/bins_

| crate | model-router | noevia-router: one OpenAI-compatible endpoint in front of several local inference engines, with exactly one model loaded at a time. The request's `model` (or an alias) picks a `[[models]]` entry. When another model is loaded, the router drains in-flight reques |
| crate | model-writes | The model settings' writes noevia-core still answers, ported as pure functions (track R11): - [`budget`]: `PUT /api/models/inference-budget` (`routes/models.cjs` and `inference-budget.cjs` `hostRamGib`, `range`, `save`, `get`): the request body read as `http.c |
| crate | offsite-backup-format | The off-site backup's store format (`noevia-offsite-v1`), ported from noevia-core's `server/offsite-backup.cjs` and `offsite-dir.cjs`, byte-compatible both ways so a store written by Node is read by Rust and the other way round (rollback). No filesystem, netwo |
| crate | passkey | WebAuthn verification for the Rust port of noevia-core's passkeys (full-Rust migration M3): @simplewebauthn/server v14's `verifyRegistrationResponse` and `verifyAuthenticationResponse` as core auth.cjs calls them (`requireUserVerification: true`, an array of e |
| crate | policy-leaves | Two small pure leaves of noevia-core in Rust, exported from `dav-parse.wasm` (POLICY_LEAVES_IMPL): - [`auth_tokens`]: `resolveAuthTokens(env)` of `server/auth-tokens.cjs` (#294): the trimmed DIARY_AUTH_TOKEN and UI_AUTH_TOKEN (no fallback between them), LEGACY |
| crate | project-edit-target | noevia-core's `server/project-edit-target.cjs` `planEdit` in Rust, exported from `dav-parse.wasm` (PROJECT_EDIT_TARGET_IMPL): which stored file a project edit tool (`project_append_file`, `project_replace_text`) may change, the plain name the write path is han |
| crate | project-file-names | noevia-core's `server/project-file-names.cjs` in Rust, exported from `dav-parse.wasm` (PROJECT_FILE_NAMES_IMPL, retired in noevia-core#185). One resolver for every tool that reads or edits a project file by the name a model gave (#642): the stored name verbati |

## Rust crates and binaries (5) (1/3)
_source: rs/crates, rs/bins_

The server is Rust (workspace `rs/`); the Node tree (`core/`) is the twin that still serves what the Rust front has not taken over.

## Rust crates and binaries (5) (2/3)
_source: rs/crates, rs/bins_

| kind | name | what it is |
|---|---|---|
| crate | project-retrieval | The pure rules of the project retrieval path (R4 head start, not wired anywhere yet). Ported from noevia-core `server/rag.cjs`, checked against outputs recorded from that file on synthetic inputs (`tests/fixtures`, recorded by `tests/generate_fixtures.cjs`): - |
| crate | prompt-framing | noevia-core's prompt-injection boundary in Rust, byte-identical to the JS references over UTF-16 code units (a JS string may hold lone surrogates; they pass through): - [`framing`]: `server/prompt-framing.cjs` (`frameUntrusted`, `escapeClosing`). - [`provenanc |
| crate | provider-egress | noevia-core's `server/provider-egress.cjs` in Rust, exported from `dav-parse.wasm` (PROVIDER_EGRESS_IMPL, retired in noevia-core#186): what may leave the server through an EXTERNAL provider (#447). - [`external`]: `isExternalProvider` / `isTrialTermsHost` (a C |
| crate | provider-slots | The 9-slot provider configuration behind `/api/providers/slots` (plan `agents/plans/2026-12-03-9slot-autorouter.md` §1): the closed slot set, the stored file, the read-time seed, write validation, the member redaction and the status view. Pure: the caller read |
| crate | release-assemble | Slices of `noevia/deploy/tools/assemble-release.sh` in Rust (council p5, pool item 9). The shell assembler stays the release source. This crate ports the parts that do not depend on the ownership pairing guards, with the shell as the oracle: - [`lock`]: `lock_ |
| crate | review-verdict | noevia-core's `server/code-review-verdict.cjs` (#519) in Rust, exported from `dav-parse.wasm` (CODE_REVIEW_VERDICT_IMPL): - [`read_verdict`]: `readVerdict(raw)`, the strict reading of what a reviewer model returned. Either the cleaned verdict or which of the J |
| crate | role-context | noevia-core's `server/role-context.cjs` in Rust, exported from `dav-parse.wasm` as `role_context` (ROLE_CONTEXT_IMPL): the per-role context projection of the multi-agent pipeline (#511/#515, #519 reviewer, #702 shared dossier). Given a role (or roles) and the  |
| crate | role-engine | noevia-core's `server/role-engine.cjs` in Rust (#702, part of #511; R7): the Code pipeline's role engine. A task pins ONE model ([`RoleEngine::pin_model`]); every role call ([`Session::call`]) sends exactly that id, refuses when the router reports another chat |
| crate | route-pins | Node shims and route tables (council p2, pool item 8): what is left of core's ownership refusal stubs once the Rust front pins a route natively. Core's `server/index.cjs` runs about 65 refusal checks before any of its own routes (`require('./rust-X.cjs') .refu |
| crate | rs-capability | Release-assembly capability detector, ported from noevia `deploy/tools/lib/rs-capability.cjs` and `dockerfile-rs-features.cjs` (behaviour, verdicts and refusals; see `deploy/tools/lib/rs-capability.md` there). The assembler's ownership pairing guards ask wheth |
| crate | s3-list-parse | Bounded S3 ListObjectsV2 page parser (noevia#976, strangler slice): a byte-for-byte port of noevia-core's `server/s3-listing.cjs` (`s3PageRecordsJs`), the body scan `s3List` runs on each page an S3-compatible endpoint returns. The endpoint is user-configured a |

## Rust crates and binaries (5) (3/3)
_source: rs/crates, rs/bins_

| crate | s3-sign | Minimal AWS Signature Version 4 signer for S3-compatible object storage (path-style), and the region rule, ported from noevia-core's `server/s3-sign.cjs` (`signS3Parts`) and `server/s3-region.cjs` (`normalizeS3Region`). The output (canonical request, string to |
| crate | sandbox-bridge | The code-sandbox bridge's untrusted-input handling (noevia#999), ported from noevia-core's `code-sandbox/pi-acp-bridge.cjs` and `code-sandbox/supervisor.cjs`: - [`frame`]: `lines()`, the strict LF JSONL framing of the agent's and the client's streams; - [`tool |
| crate | secret-envelope | Credential envelopes (noevia#979): the Rust port of noevia-core's `server/secret-envelope.cjs` (`versionOf`, `decryptWith`, `open`, `encrypt`, moved there unchanged from `secrets.cjs`). Formats (the text after the prefix is base64url of `iv(12) \| tag(16) \| bod |
| crate | secrets-rotate | The secrets rotation's own part (track R12): core `server/secrets.cjs` `reseal` and `rotate`, and `server/secrets-rotate.cjs` `runRotation`'s merge, for `POST /api/admin/secrets/rotate` answered by the Rust front. Node's rotation runs, in a fixed order: the fr |
| crate | sensitivity-service |  |
| crate | server-agents | Agents S1 store (agents-backend PLAN.md sections 2 and 5): `UI_DATA_DIR/agents.db` (SQLite, WAL). Every row is keyed by `user_id`, and every read and write takes the user it acts for: a user never reads or changes another user's row (an id of another user's ro |
| crate | server-dav | Inbound Diary DAV HTTP contract. The dedicated server adapter owns the listener and signs guarded Diary API calls for the verified account. |
| crate | server-dav-adapter | Source-only inbound Diary DAV adapter preparation. This crate has no listener, binary, router registration or production Backend implementation. Mutations are unavailable before any transport send. The account revocation fence, last-used writer, guarded Diary  |

## Rust crates and binaries (6) (1/3)
_source: rs/crates, rs/bins_

The server is Rust (workspace `rs/`); the Node tree (`core/`) is the twin that still serves what the Rust front has not taken over.

