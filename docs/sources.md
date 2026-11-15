# Sources

Every outside repository, product and document this project has leaned on, and what it was used
for — including what was read and rejected. Gathered 2026-09-20 from the docs, specs, research
notes, the code, and the session transcripts (which is where anything we only looked at in
conversation lives).

It has two halves: **what we read** (the tables below), and **what came of it** — the ideas
section near the end, which records where each feature's idea came from and what happened to the
ones we dropped.

Three kinds of entry, kept apart on purpose:

- **Runs here** — code or a service that is part of the deployment.
- **Vendored** — copied into this repo (so it has to be licence-compatible and re-checked on update).
- **Read, not used** — a reference, a measurement someone else published, or an idea taken from a
  design; nothing of theirs ships.

Two planned variants also appear: *Read; fork source* (read now, to become Vendored when a PR copies code from it) and
*Build tooling* (used to build or measure things; nothing of it ships).

## Engine, models and serving

| Source | Kind | Used for |
| --- | --- | --- |
| [ggml-org/llama.cpp](https://github.com/ggml-org/llama.cpp) | Runs here | The inference engine. Its server README, `common/arg.cpp`, `common/fit.cpp` and `tools/server/*.cpp` (pinned at build `b10920`) are the reference for every flag noevia sets, the model router's behaviour and the `--fit` work. Issue [#19818](https://github.com/ggml-org/llama.cpp/issues/19818) and discussion [#18839](https://github.com/ggml-org/llama.cpp/discussions/18839) back the context and MTP notes |
| [llama.cpp GGUF constants](https://github.com/ggml-org/llama.cpp/blob/master/gguf-py/gguf/constants.py) | Read | Reading GGUF headers for model details (`gguf-meta.cjs`) |
| [lemonade-sdk/lemonade](https://github.com/lemonade-sdk/lemonade) | Read | The previous backend. Its `runtime_config.cpp`, `llamacpp_server.cpp` and `auto_tune.h` (v10.8.0) informed the auto-tune and preset work after the move to direct llama.cpp; [docs](https://lemonade-server.ai/docs/guide/configuration/) |
| [scratchhax/model-loader](https://github.com/scratchhax/model-loader) | Runs here | The model-manager sidecar (`cowork-model-loader-1`), and the parity audit target for noevia's own model pages |
| [unslothai/unsloth](https://github.com/unslothai/unsloth) (Apache-2.0) | Read | Quantisation guidance: [dynamic v2](https://unsloth.ai/blog/dynamic-v2), [dynamic 3.0 GGUFs](https://unsloth.ai/docs/basics/dynamic-3.0-ggufs), [Qwen3.5 GGUF benchmarks](https://unsloth.ai/docs/models/qwen3.5/gguf-benchmarks). Its UD (dynamic) GGUF quants are the files the GPU model-evaluation campaign tests |
| [wici-ai/inferssd](https://github.com/wici-ai/inferssd) (Apache-2.0) | Read | A fork of llama.cpp that streams experts from SSD. A SYCL build for two GPUs compiled without changes on the first attempt, but no speed could be measured (the big test model was not on disk); on SYCL its experts run on the CPU, so only its reader design is of interest |
| noevia-router prototype (private, Python, 2026-11-11) | Read | The origin of the native router's design: one OpenAI-compatible endpoint, one model loaded at a time, drain → verified stop → start → health → proxy, per-model ttl and swap timings. Ported by behaviour to Rust as `model-router` and `bins/noevia-router` in noevia-rs (noevia#2440); the prototype itself does not ship |
| [Tiiny-AI/PowerInfer](https://github.com/Tiiny-AI/PowerInfer) (MIT, C++) | Read | Hot/cold-neuron hybrid CPU/GPU inference: a reference for tiered serving of models larger than VRAM on a two-GPU host |
| [crit-labs/crit](https://github.com/crit-labs/crit) (Apache-2.0, Python) | Build tooling | The toolkit the GPU engine work is built and measured with (owner decision 2026-11-12): its agent workflow, technique plugins with ablation switches, and its eval suite of hardware limits and correctness checks. Its GPU kernels target another vendor's cards, so the kernels are ours to port; its process guardian, ownership and lease code and its admission, residency and disconnect handling are a reference for the native model router. Nothing of it ships; engines built with it run as external binaries |
| [unslothai/llama.cpp](https://github.com/unslothai/llama.cpp) (MIT, C++) | Read | A fork of the engine with pinned sets of upstream changes; to be compared with our own GPU-specific image through the eval queue before any switch |
| [unslothai/notebooks](https://github.com/unslothai/notebooks) (LGPL-3.0) | Read, not used | Fine-tuning notebooks; a reference for the later code-side work. LGPL: nothing is copied into these repos |
| [Hugging Face GGUF docs](https://huggingface.co/docs/hub/gguf) and the Hub API | Runs here | Model search, downloads and cache layout in Discover |
| [vLLM](https://docs.vllm.ai/en/latest/getting_started/installation/gpu/) ([GGUF](https://docs.vllm.ai/en/v0.20.1/features/quantization/gguf/)), [ROCm inference](https://rocm.docs.amd.com/projects/ai-ecosystem/en/latest/inference/vllm.html), [llm-tracker AMD GPUs](https://llm-tracker.info/howto/AMD-GPUs) | Read | Backend-portability research; no migration ([spec](spec-backend-portability.md)) |

## Protocols and agent interfaces

| Source | Kind | Used for |
| --- | --- | --- |
| [Model Context Protocol](https://modelcontextprotocol.io) | Runs here | The tool protocol noevia speaks (`server/mcp.cjs`: streamable HTTP, `initialize`/`tools/list`/`tools/call`), its authorization spec (protected-resource metadata, PKCE, resource indicators) and the [public registry](https://registry.modelcontextprotocol.io) browsed in Plugins |
| [Agent Client Protocol](https://agentclientprotocol.com/overview/introduction) | Runs here | Code mode's harness transport ([agents](https://agentclientprotocol.com/get-started/agents.md), [tool calls](https://agentclientprotocol.com/protocol/v1/tool-calls.md), [streamable HTTP RFD](https://agentclientprotocol.com/rfds/streamable-http-websocket-transport.md)) |
| [OpenCode](https://opencode.ai) | Read | The ACP agent Code mode is built against; the live run is still pending |
| [cbcoutinho/nextcloud-mcp-server](https://github.com/cbcoutinho/nextcloud-mcp-server) (AGPL-3.0-only, runs as its own container; nothing copied) | Runs here | The Nextcloud MCP server behind the Notes, Files, Calendar, Tasks, Talk and Mail toolboxes; its quirks (SSE-wrapped JSON-RPC, session header) shaped the client |
| [microsoft/playwright-mcp](https://github.com/microsoft/playwright-mcp) and [Playwright MCP security notes](https://qaskills.sh/blog/playwright-mcp-security-best-practices-2026) | Read | Browser-capability research; not adopted |
| [earendil-works/pi](https://github.com/earendil-works/pi) (MIT, TypeScript) | Runs here (opt-in) | The code sandbox's alternative agent harness (`@earendil-works/pi-coding-agent` 0.87.0 through the pi ACP bridge; the default `HARNESS_PACKAGE` is OpenCode). Also a reference for the agent loop and a unified LLM API |
| [apache/burr](https://github.com/apache/burr) (Apache-2.0, Python) | Read | A state-machine agent framework: a reference for durable agent and task state and for tracing. The owner asked for an assessment in October 2026; it was queued but no written assessment was produced, and a timeline view modelled on it was deferred. Nothing of it ships |
| [pingdotgg/t3code](https://github.com/pingdotgg/t3code) (MIT) | Read (tooling) | The development orchestration app used to run the coding agents; nothing of it ships |
| [pingdotgg/ts-rust](https://github.com/pingdotgg/ts-rust) (MIT, Rust) | Read (tooling) | An experimental Rust port of the TypeScript compiler; a candidate for faster web type checks in CI, to be measured before any use. Nothing of it ships |
| [Anthropic Agent Skills](https://agentskills.io) and [Claude Code skills docs](https://code.claude.com/docs/en/skills) | Read | The `SKILL.md` format noevia's instruction skills follow |
| [anthropics/skills](https://github.com/anthropics/skills) | Read | The skills catalogue Plugins browses and installs from (one `SKILL.md` per skill, fetched on request) |

## Skills and MCP selection follow-up — 2026-09-23

These sources seed [a measured research plan](research-skills-mcp-loading.md). None is installed or adopted by that plan.

| Source | Kind | Used for |
| --- | --- | --- |
| [getfounded/mcp-tool-kit](https://github.com/getfounded/mcp-tool-kit) | Read, not used | Archived catalogue/group and lazy-disclosure reference; its transports and broad registration do not match Noevia's current client and curated manifests |
| [ezyang/codemcp](https://github.com/ezyang/codemcp) | Read, not used | Historical predeclared-command and recoverable-edit ideas; its maintainer calls it obsolete and its auto-accept behavior is not adopted |
| [modelcontextprotocol/servers](https://github.com/modelcontextprotocol/servers) | Read, not used | Educational reference servers for individual schema/client qualification, never bundle installation |
| [nickclyde/duckduckgo-mcp-server](https://github.com/nickclyde/duckduckgo-mcp-server) | Read, not used | Optional search/fetch candidate pending pinned transport, quality, citation, latency, rate-limit, fetch-control and maintenance checks |
| Practitioner observation supplied by the user on 2026-09-23 | Read, anecdotal | Hypothesis that Markdown skills vary across providers and script-backed skills depend on their execution host; original speaker, URL, date, versions and measurements were unavailable |
| User's prompt-driven System-One proposal, 2026-09-23 | Proposed, not implemented | A model proposes relevant skill/toolbox IDs; deterministic code validates and loads only the existing authorized capabilities |

## Coworkers and Spaces — 2026-11-11/12

Sources for the persistent coworkers feature ([#2446](https://github.com/sbstndalton/noevia/issues/2446)). The decision
(2026-11-11/12): build our own native version — Rust-owned routes and stores, our web client, local models — and fork and
adapt MIT code where it works. Rejected outright: the hosted conversation and memory service the OpenDots, OpenBot and OpenDuet templates require
(separately licensed, with online licence renewal), their Node agent runtime, and their telemetry. Each
**fork source** row turns to **Vendored** in the PR that copies code from it, with the pinned commit and a
`THIRD_PARTY_NOTICES.md` entry.

| Source | Kind | Used for |
| --- | --- | --- |
| [CopilotKit/OpenDots](https://github.com/CopilotKit/OpenDots) (MIT, TypeScript) | Vendored (adapted, MIT) @ 46eaf96c | The product model for coworkers, Spaces and review-before-save. Its web components are the starting point for ours, cut free of the hosted thread layer. Adapted into noevia-web: the Spaces library, the page editor chrome, the autosave state machine and the coworker settings (files listed in `THIRD_PARTY_NOTICES.md`). The timeline and review card are not taken yet |
| [CopilotKit/OpenBot](https://github.com/CopilotKit/OpenBot) (MIT, TypeScript) | Read; fork source | The container supervisor and computer service (a browser, files and shell per coworker, every action decided before it happens and recorded after): to be ported to Rust on our sandbox bridge, egress policy and browser crates, with its computer panel adapted for the web client (phase 2) |
| [CopilotKit/OpenDuet](https://github.com/CopilotKit/OpenDuet) (MIT, TypeScript) and the [introduction post](https://www.copilotkit.ai/blog/introducing-openduet) | Read | The proactive agent that briefs, works in the background and asks before acting; the behaviour reference for background schedules (phase 4) |
| [CopilotKit/openmuse](https://github.com/CopilotKit/openmuse) (MIT, TypeScript) | Read | A second reference for long-running work on a persistent computer |
| [CopilotKit/CopilotKit](https://github.com/CopilotKit/CopilotKit) (MIT, TypeScript) | Read, not used | The React SDK. Not a dependency: it would only be considered against our own event endpoint with telemetry removed, never with its runtime or hosted service |
| [ag-ui-protocol/ag-ui](https://github.com/ag-ui-protocol/ag-ui) (MIT) | Vendored (ag-ui-core, MIT) @ 8a951d14144e7dde986ccec23364e01a36111a63 | The open agent-to-interface event protocol (run, text message, tool call, state and interrupt events over SSE). Its community Rust crate `ag-ui-core` (`sdks/community/rust`) is vendored into noevia-rs as `crates/ag-ui-core` (`VENDORED.md` there lists the local changes) and carries the coworker event stream (`GET /api/specialists/{id}/events`); its Swift SDK is noted for the later Mac client |
| [deepseek-ai/deepseek-harness](https://github.com/deepseek-ai/deepseek-harness) (MIT, TypeScript) | Read | A plugin-based agent harness; a reference for the per-coworker tool loop once the chat path is native |
| [odysseus-dev/odysseus](https://github.com/odysseus-dev/odysseus) (AGPL-3.0, Python) | Read, ideas only | A self-hosted workspace close to noevia in scope. AGPL: no code is copied. Read for feature ideas (hardware-aware model picks, blind side-by-side comparison, a writing-first document editor, mail triage, notes and tasks) and for its provenance and threat-model files |

## Design references

| Source | Kind | Used for |
| --- | --- | --- |
| [Apple Human Interface Guidelines](https://developer.apple.com/design/human-interface-guidelines) ([materials](https://developer.apple.com/design/human-interface-guidelines/materials)) | Read | Touch targets, legibility, materials and motion throughout the UI overhaul |
| [Material 3](https://m3.material.io) | Read | The colour-role system behind the tokens, and the Material mode in Settings → Appearance |
| [emilkowalski/skills](https://github.com/emilkowalski/skills) (MIT) | Read | Installed at user level; `apple-design`, `emil-design-eng`, `animate`, `mobile-native` guide motion and polish work |
| [pbakaus/impeccable](https://github.com/pbakaus/impeccable) | Read | Deterministic design-rule check (D4), run against `apps/web/src` |
| [justinwetch/HIGAgentSkills](https://github.com/justinwetch/HIGAgentSkills), [aka-kika/akakika-skills](https://github.com/aka-kika/akakika-skills), [Appllama/appllama-skills](https://github.com/Appllama/appllama-skills), [nextlevelbuilder/ui-ux-pro-max-skill](https://github.com/nextlevelbuilder/ui-ux-pro-max-skill) | Read | Patterns and checklists consulted during the UI passes |
| [Ramps Studio](https://www.ramps.studio/), [zoxilsi/studio](https://github.com/zoxilsi/studio) ([site](https://studio.zoxilsi.cc/)), [AetherCSS](https://aethercss.lovable.app), [nikdelvin/liquid-glass](https://github.com/nikdelvin/liquid-glass), [CSS liquid glass roundup](https://freefrontend.com/css-liquid-glass/) | Read | Visual character: ramps, glass and the three materials. `public/lens.js` adapts the MIT-licensed nikdelvin lens technique; attribution is in `public/liquid-glass-LICENSE.txt` |
| `ui mockups/inspiration/` (in this repo) | Read | The merged screenshots and descriptions the overhaul's architecture came from |

## Documents, files and storage

| Source | Kind | Used for |
| --- | --- | --- |
| [Docling](https://github.com/docling-project/docling) and [ds4sd/docling-models](https://huggingface.co/api/models/ds4sd/docling-models) | Runs here (opt-in) | The layout/table extraction sidecar (`services/docling`, `server/docling.cjs`), layout + TableFormer only |
| [OCRmyPDF](https://ocrmypdf.readthedocs.io/en/stable/cookbook.html) ([advanced](https://ocrmypdf.readthedocs.io/en/stable/advanced.html)) and [Tesseract](https://tesseract-ocr.github.io/tessdoc/ImproveQuality.html) | Runs here | The OCR sidecar and its quality settings |
| [unpdf](https://github.com/unjs/unpdf) | Vendored (dependency) | Text extraction from PDFs in the web server |
| [Nextcloud](https://docs.nextcloud.com/server/latest/admin_manual/configuration_files/external_storage_configuration_gui.html) ([reverse proxy](https://docs.nextcloud.com/server/latest/admin_manual/configuration_server/reverse_proxy_configuration.html), [macOS VFS](https://docs.nextcloud.com/server/stable/user_manual/en/desktop/macosvfs.html)), [nextcloud/notify_push](https://github.com/nextcloud/notify_push) | Runs here | Diary storage over WebDAV, the AIO deployment beside noevia, and live-update research |
| [RFC 4918 (WebDAV)](https://www.rfc-editor.org/info/rfc4918/) | Read | The DAV contract for rename, delete, copy and locks ([docs/dav.md](dav.md)) |
| [opencloud-eu/opencloud](https://github.com/opencloud-eu/opencloud) (Apache-2.0) | Read | The second WebDAV server type for connected storage (track S1, noevia#2751): its proxy routes, app-token Basic auth, LibreGraph `GET /graph/v1.0/me/drives` (`root.webDavUrl` = the personal space address), `status.php`, and the reva copy it vendors, read at `15d181d3` (reva `03685668969d`). Nothing copied |
| [opencloud-eu/reva](https://github.com/opencloud-eu/reva) (Apache-2.0) | Read | That server's WebDAV layer (`internal/http/services/owncloud/ocdav`) at `3acb80d1`: href and property escaping, ETag format, MKCOL/PUT/DELETE codes, and the two conditions it does not hold (`If-None-Match` on PUT, `If-Match` on DELETE) that the storage client checks first on a space address (noevia#2751). Nothing copied |
| [nextcloud/server](https://github.com/nextcloud/server) (AGPL-3.0-or-later) | Read | Today's WebDAV server, `apps/dav` and the trash/versions apps read at `61424d94` to compare the two dialects. Read only, nothing copied |
| [LaubPlusCo/mcp-webdav-server](https://github.com/LaubPlusCo/mcp-webdav-server) (MIT), [dominik1001/caldav-mcp](https://github.com/dominik1001/caldav-mcp) (MIT) | Read, not used | Candidate self-hosted replacements for the WebDAV and CalDAV tools (`790d887d`, `5a1cdf90`); small tool sets and no Diary-folder guard, so the file tools move into noevia instead |
| [Samba SMB2 leases](https://www.samba.org/samba/docs/current/man-html/smb.conf.5.html#SMB2LEASES), [SQLite over a network](https://www.sqlite.org/useovernet.html) | Read | The SMB pilot and why the Diary index stays local ([spec](spec-diary-smb.md)) |
| [rclone](https://rclone.org) | Retired | Host-side mirror of the encrypted backup store, replaced by noevia's own Google Drive upload |
| [Google Drive API](https://developers.google.com/drive/api/guides/about-sdk) (device flow, `drive.file`) | Runs here | Off-site backups and the Drive connector |
| [Kiwix](https://kiwix.org) / `kiwix-serve` with `wikipedia_en_all_nopic` | Runs here | The offline Wikipedia toolbox (D9) |
| [Moodiary](https://docs.moodiary.net/guide/) | Read | Diary product reference |
| [File System Access API](https://developer.chrome.com/docs/capabilities/web-apis/file-system-access) | Read | Considered for the Diary workspace; not adopted |

## Libraries in the app

| Source | Kind | Used for |
| --- | --- | --- |
| [React](https://react.dev) + [Vite](https://github.com/vitejs/vite) + TypeScript | Vendored (dependency) | The web client and its build |
| [SimpleWebAuthn](https://simplewebauthn.dev) (browser and server) | Vendored (dependency) | Passkeys |
| [@node-rs/argon2](https://github.com/napi-rs/node-rs) | Vendored (dependency) | Password hashing |
| [better-sqlite3](https://github.com/WiseLibs/better-sqlite3) + [sqlite-vec](https://github.com/asg017/sqlite-vec) | Vendored (dependency) | The auth/settings database and vector search for project files |
| [Lucide](https://lucide.dev) | Vendored (SVG paths) | Every icon in the app; paths are copied into `src/components/icons/`, no CDN |
| [Playwright](https://playwright.dev) | Read (dev only) | The QA suites; the runtime is not installed in the repo |

## Networking and the box

| Source | Kind | Used for |
| --- | --- | --- |
| [Tailscale](https://tailscale.com) | Runs here | Remote access to the deployment host |
| [Headscale](https://headscale.net) and [NetBird](https://netbird.io) | Read | Remote-access alternatives; [research](research-remote-access.md) says don't migrate |
| [Unraid](https://docs.unraid.net) Compose Manager and the appdata backup plugin | Runs here | How noevia is deployed and backed up |
| [canirun.ai](https://github.com/midudev/canirun.ai) ([models](https://github.com/midudev/canirun.ai/blob/main/packages/models/src/index.ts), [compatibility](https://github.com/midudev/canirun.ai/blob/main/packages/compatibility/src/index.ts)) | Read | Fit estimates: how someone else judges whether a model runs on given hardware |

## Web search and offline reference

| Source | Kind | Used for |
| --- | --- | --- |
| [Tavily](https://docs.tavily.com/) (`mcp.tavily.com`) | Runs here | The web-search and web-crawl toolboxes, and the search step in deep research |
| [Kiwix ZIM downloads](https://download.kiwix.org/zim/wikipedia/) | Runs here | `wikipedia_en_all_nopic_2026-06` behind the offline Wikipedia toolbox |

## Looked at, not adopted

Gathered from the session transcripts, so the record includes what was read and rejected. None
of this ships; each line says what it was weighed for.

**System-One decision models (2026-09-21, [research/system-one](research/system-one/README.md))** — [a closed System-1 API (vendor)](https://docs.typesafe.ai/models) (yardstick), [a public System-1 benchmark](https://github.com/fstandhartinger/jevbench) (independent benchmark), [TheoLeeCJ/SemIf](https://github.com/TheoLeeCJ/SemIf) (option-logit readout; the technique the prototype uses), [bespokelabsai/nimble](https://github.com/bespokelabsai/nimble), [jaredpalmer/kev](https://github.com/jaredpalmer/kev), [convaiinnovations/laya](https://huggingface.co/convaiinnovations/laya) and its Node/ONNX wrapper [receptron/laya](https://github.com/receptron/laya), djev ([mmastrac/djev-spark](https://github.com/mmastrac/djev-spark)). Weighed as decision backends; none adopted yet. [Qwen3-Reranker-0.6B GGUF](https://huggingface.co/ggml-org/Qwen3-Reranker-0.6B-Q8_0-GGUF) on llama.cpp `/v1/rerank` is what the RAG rerank prototype runs.

**Subscription access (2026-09-21, [oauth matrix](research/system-one/08-oauth-subscription-matrix.md))** — [EvanZhouDev/openai-oauth](https://github.com/EvanZhouDev/openai-oauth) (Apache-2.0, unofficial): a local OpenAI-compatible proxy (`127.0.0.1:10531/v1`) that reuses the Codex CLI's tokens from `~/.codex/auth.json`, logs in and refreshes with the **Codex CLI's own OAuth client id** (`app_EMoamEEZ73f0CkXaXp7hrann`), and forwards to the private `chatgpt.com/backend-api/codex` endpoint. **Rejected:** that is presenting as the official Codex client to a non-public backend, which OpenAI's own docs say ChatGPT sign-in is not intended for ("isn't intended for third-party integrations", [learn.chatgpt.com/docs/auth](https://learn.chatgpt.com/docs/auth)), and it falls under the design's safety boundary (no impersonating official apps, no private APIs, no credential reuse outside the vendor's client). It also concentrates every user's ChatGPT token in one proxy, which breaks tenant isolation. The legitimate OpenAI route stays the unmodified Codex CLI in Code mode, signed in by the user.

**Other ways to serve models** — [ollama/ollama](https://github.com/ollama/ollama),
[vllm-project/vllm](https://github.com/vllm-project/vllm),
[LostRuins/koboldcpp](https://github.com/LostRuins/koboldcpp),
[mostlygeek/llama-swap](https://github.com/mostlygeek/llama-swap) (MIT, Go; read again in 2026-11 as the design reference for the native router: config semantics, groups, aliases, ttl, `cmdStop`, `checkEndpoint` and client disconnects mid-stream. Not run, vendored or copied),
[danveloper/flash-moe](https://github.com/danveloper/flash-moe),
[RaymondHuang210129/llama.cpp-adaptive-kv-streaming](https://github.com/RaymondHuang210129/llama.cpp-adaptive-kv-streaming),
[ROCm/ROCm](https://github.com/ROCm/ROCm), and the Lemonade forks. Weighed while deciding to run
llama.cpp directly and how to schedule one GPU; [vLLM vs Ollama](https://tech-insider.org/vllm-vs-ollama-2026/)
and the local-inference write-ups on dev.to
([Gemma 4 on a Ryzen mini PC](https://dev.to/hrodrig/21-toks-gemma-4-on-a-ryzen-mini-pc-llamacpp-vulkan-and-the-messy-truth-about-local-chat-m82),
[Lemonade v10.3](https://dev.to/arshtechpro/lemonade-v103-run-local-llms-image-gen-and-speech-on-your-own-gpu-for-free-29ob),
[Windows vs Linux VRAM limits](https://dev.to/lanternproton/windows-vs-linux-for-local-ai-my-radeon-890m-has-96gb-of-ram-but-windows-only-lets-me-use-35gb-39ln))
came from the same reading.

**Hardware comparisons** — [NotebookCheck GPU pages](https://www.notebookcheck.net/Radeon-780M-vs-Radeon-890M_11564_12524.247598.0.html)
for the iGPU generations, and r/LocalLLM, r/IntelArc and r/AI_Agents threads on VRAM, vision
models and [how many tools a model can be given](https://www.reddit.com/r/AI_Agents/comments/1lwxh4r/what_is_the_maximum_number_of_tools_that_can_be/) —
that last one informed the tool-routing work.

**Agent harnesses and protocols** — [zed-industries/claude-agent-acp](https://github.com/zed-industries/claude-agent-acp),
[agentclientprotocol/codex-acp](https://github.com/agentclientprotocol/codex-acp),
[svkozak/pi-acp](https://github.com/svkozak/pi-acp),
[deepseek-ai/deepseek-harness](https://github.com/deepseek-ai/deepseek-harness),
[mufasadb/ai-lego-bricks](https://github.com/mufasadb/ai-lego-bricks),
[omnigent-ai/omnigent](https://github.com/omnigent-ai/omnigent). Read while choosing ACP and
OpenCode for Code mode.

**Browser and computer use** — [browser-use/browser-use](https://github.com/browser-use/browser-use),
[trycua/cua](https://github.com/trycua/cua),
[Angeluis001/playwright-mcp](https://github.com/Angeluis001/playwright-mcp) and the
[qaskills.sh Playwright MCP guides](https://qaskills.sh/blog/playwright-mcp-security-best-practices-2026).
Recorded as a later capability, not built.

**Skills and agent writing** — [addyosmani/agent-skills](https://github.com/addyosmani/agent-skills),
[anthropics/claude-code](https://github.com/anthropics/claude-code),
[Red Hat: MCP servers vs skills](https://www.redhat.com/en/topics/ai/what-is-model-context-protocol-mcp)
([article](https://developers.redhat.com/articles/2026/01/08/building-effective-ai-agents-mcp),
[OpenCode piece](https://developers.redhat.com/articles/2026/04/22/opencode-model-neutral-ai-coding-assistant-openshift-dev-spaces)),
[agentskills.io best practices](https://agentskills.io/skill-creation/best-practices). Shaped
skill auto-loading and the split between skills and MCP servers.

**Nextcloud and identity** — [nextcloud/all-in-one](https://github.com/nextcloud/all-in-one),
[Rello/nextcloud-dynamic-mcp-server](https://github.com/Rello/nextcloud-dynamic-mcp-server),
and the Jellyfin SSO projects
([9p4](https://github.com/9p4/jellyfin-plugin-sso),
[registration portal](https://github.com/DevJernejTDO/Jellyfin-Registration-Portal),
[SSO UI](https://github.com/gergogyulai/jellyfin-sso-ui)) — single sign-on across the box, not
pursued.

**Front-end odds and ends** — [vercel/satori](https://github.com/vercel/satori),
[snapdom](https://github.com/zumerlab/snapdom), [resvg-js](https://github.com/yisibl/resvg-js)
(server-side rendering of images, not needed);
[Impeccable's own gallery](https://impeccable.style) for the design-rule work;
[this StackOverflow thread](https://stackoverflow.com/questions/38619762/how-to-prevent-ios-keyboard-from-pushing-the-view-off-screen-with-css-or-js)
for the iOS keyboard fix, which did ship.

**Products whose interfaces were studied** — ChatGPT and Claude's own apps (sidebar behaviour,
settings structure, the collapsed rail, the model and thinking menus), opened in the browser
during the UI passes at the user's request. Patterns only.

**Also seen** — [CodebuffAI/freebuff](https://github.com/CodebuffAI/freebuff) and its forks (the
report that prompted an audit), [leonickson1/Swiftlet](https://github.com/leonickson1/Swiftlet)
and [trycua/cua](https://github.com/trycua/cua) (noted as ideas to explore),
[siddsachar/row-bot](https://github.com/siddsachar/row-bot), [ayghri/i-have-adhd](https://github.com/ayghri/i-have-adhd).

## Ideas, and where each came from

The sources above are what we read; this is what came out of them. Each row is an idea, its
origin, and what happened to it. Read at source means someone read the actual code at a pinned
commit, not the README.

### Shipped

| Idea | Came from | Where it lives now |
| --- | --- | --- |
| One authoritative transcript, with a separate model-facing projection; a preflight before any summariser call; validate the compaction before saving it | [Row-Bot](https://github.com/siddsachar/row-bot) read at source (`e5803e3`), compared against noevia's own code | [spec-context-projection.md](spec-context-projection.md); `chat-context.cjs` |
| Tool calls as atomic groups with explicit interrupted states, and never fabricating a missing result | Row-Bot `_collect_agent_complete_input` and its cleanup rules | `tool-exchange.cjs`, the approval gate |
| Deterministic reducers that shrink tool results while the complete result stays authoritative | Row-Bot's token thresholds | `tool-result-reduce.cjs` |
| Provider-neutral content blocks and token accounting | [DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness) read at source (`0d1f500`) | [spec-agent-execution.md](spec-agent-execution.md); the harness selectors |
| Run records and restart recovery: keep runs that can resume, clear locks, resume rather than restart | Row-Bot `agent_runs.py` | Code mode's job events |
| Whatever drives a browser or a computer, **noevia's approval gate wraps it** — because the reference had no approve-before-act step | [Browser Use](https://github.com/browser-use/browser-use) read at source (`d8110c5`) | The rule in [spec-agent-execution.md](spec-agent-execution.md) §6; every write still asks |
| A deterministic design-rule check over the UI, borrowed selectively rather than adopted whole | [Impeccable](https://github.com/pbakaus/impeccable) read at source (`f2c7051`) | D4 in the roadmap; run against `apps/web/src` |
| Skills and MCP servers are complementary, and a skill should load only when the message matches it | [Red Hat's MCP-versus-skills article](https://developers.redhat.com/articles/2026/01/08/building-effective-ai-agents-mcp) and [agentskills.io](https://agentskills.io/skill-creation/best-practices) | Skill auto-loading (`chat-skill-routing.cjs`); Plugins splits the two |
| Small models pick badly from long tool lists, so send only the matching toolboxes | [r/AI_Agents on how many tools a model can take](https://www.reddit.com/r/AI_Agents/comments/1lwxh4r/what_is_the_maximum_number_of_tools_that_can_be/), then measured here | The tool router; "Using: …" on each reply |
| Fit estimates: judge whether a model runs on this hardware before downloading it | [canirun.ai](https://github.com/midudev/canirun.ai) | Discover's fit and trust badges |
| Safe defaults written for a model the moment it finishes downloading | [model-loader](https://github.com/scratchhax/model-loader)'s own flow, then the parity audit | `POST /sections/{name}/safe-defaults` |
| The sidebar as one scrolling plane; a collapsed rail that names things on hover; New chat floating over the list; settings as one flat list | ChatGPT and Claude's apps, opened side by side at the user's request | The shared Chat/Code sidebar |
| Pin the app to the visible viewport so the iOS keyboard cannot push it off screen | [This StackOverflow thread](https://stackoverflow.com/questions/38619762/how-to-prevent-ios-keyboard-from-pushing-the-view-off-screen-with-css-or-js), sent by the user | `public/viewport.js`, the fixed shell |
| Liquid glass as a material for things you can touch, aero for overlays, ramps for colour | [Apple HIG](https://developer.apple.com/design/human-interface-guidelines), [Material 3](https://m3.material.io), [Ramps Studio](https://www.ramps.studio/), the liquid-glass roundups | The three materials in Settings → General; bounded lens adaptation in `public/lens.js`, with MIT attribution |
| A diary that is plain Markdown files you can open anywhere | [Moodiary](https://docs.moodiary.net/guide/) as a shape to beat | The Diary workspace |
| An offline encyclopaedia the model can read with no internet | [Kiwix](https://kiwix.org) | The offline Wikipedia toolbox (D9) |
| Browse and install published skills and MCP servers from inside the app | The [MCP registry](https://registry.modelcontextprotocol.io) and [anthropics/skills](https://github.com/anthropics/skills) | The Plugins page |
| An external audit is worth acting on even when its report is wrong in places | The Freebuff report (2026-09-14) | `qa/markdown-fidelity.cjs`, `qa/mobile-audit.cjs`, and the fixes behind them |

### Parked — written down, not built

| Idea | Came from | Why it is waiting |
| --- | --- | --- |
| Computer use in a sandboxed desktop, with the approval gate owning every action | [trycua/cua](https://github.com/trycua/cua) read at source (`8cb8f6d`, MIT) | Take parts, not the platform: it couples toward a hosted product, and its telemetry is on by default. A VM boundary looks like the right shape if it is ever built |
| A Mac node running models locally, streaming experts from SSD | [leonickson1/Swiftlet](https://github.com/leonickson1/Swiftlet) read at source (`909c042`, Apache-2.0) | Metal-only, so irrelevant to the deployment host; a candidate if the Mac ever becomes a trusted node |
| Cheaper mixture-of-experts serving | [danveloper/flash-moe](https://github.com/danveloper/flash-moe) read at source (`3601d41`) | Noted as an idea to explore; nothing measured here yet |
| A browser capability noevia owns end to end | Browser Use, playwright-mcp and the Playwright MCP security guides | Recorded as later work; the approval rule above is the part that already applies |
| Single sign-on across the box | [nextcloud/all-in-one](https://github.com/nextcloud/all-in-one) and the Jellyfin SSO projects | Not pursued; noevia keeps its own accounts and passkeys |
| A Mac-native client | Jan.ai as a reference for the client only | Later; it must never imply unrestricted control of the Mac |

### Rust port reuse research (2026-11-11)

A survey of what the remaining Rust port could reuse, area by area. Licences (as GitHub reports them; some
projects are dual-licensed) and activity were checked with the GitHub API on 2026-11-11; kreuzberg's
rename was confirmed there too. Everything here is **Read**: an entry moves to *Runs here* or
*Vendored* only when a port slice adopts it.

| Source | Planned use |
| --- | --- |
| [mitsuhiko/minijinja](https://github.com/mitsuhiko/minijinja) (Apache-2.0) | Adopt: GGUF chat templates in the chat pipeline |
| [boinkor-net/governor](https://github.com/boinkor-net/governor) and [tower-rs/tower](https://github.com/tower-rs/tower) (MIT) | Adopt: rate limits and admission |
| [huggingface/tokenizers](https://github.com/huggingface/tokenizers) (Apache-2.0) | Adopt, or use llama-server `/tokenize` instead |
| [64bit/async-openai](https://github.com/64bit/async-openai) (MIT) | Adapt: OpenAI wire types, gated on our fixtures |
| tool-parser (Apache-2.0; activity unverified) | Adapt: tool-call parsing, gated on our fixtures |
| [aaif-goose/goose](https://github.com/aaif-goose/goose) and [openai/codex](https://github.com/openai/codex) (Apache-2.0) | Reference: agent loops, extensions, exec policy and apply-patch |
| [0xPlaygrounds/rig](https://github.com/0xPlaygrounds/rig) (MIT) and [jeremychone/rust-genai](https://github.com/jeremychone/rust-genai) (Apache-2.0) | Reference: provider abstractions and RAG |
| [modelcontextprotocol/rust-sdk](https://github.com/modelcontextprotocol/rust-sdk) (rmcp; licence file still to check) | Adopt: MCP transport, under the existing mcp-frame policy layer |
| [landlock-lsm/rust-landlock](https://github.com/landlock-lsm/rust-landlock) | Adopt: Linux confinement |
| [mattsse/chromiumoxide](https://github.com/mattsse/chromiumoxide) (Apache-2.0), [rust-headless-chrome](https://github.com/rust-headless-chrome/rust-headless-chrome) (MIT) as the fallback | Adapt: the browser engine (CDP), behind browser-policy |
| [niklak/dom_smoothie](https://github.com/niklak/dom_smoothie) (MIT) | Adapt: readability extraction |
| [superradcompany/microsandbox](https://github.com/superradcompany/microsandbox) (Apache-2.0) | Reference; a separate binary only |
| [rusqlite/rusqlite](https://github.com/rusqlite/rusqlite) (MIT), [asg017/sqlite-vec](https://github.com/asg017/sqlite-vec) (Apache-2.0), [pulldown-cmark](https://github.com/pulldown-cmark/pulldown-cmark) (MIT) | Adopt: the Diary core |
| [benbrandt/text-splitter](https://github.com/benbrandt/text-splitter) (MIT) | Adapt: to the Diary's day-section chunk unit |
| [apache/opendal](https://github.com/apache/opendal) (Apache-2.0) or [aws-sigv4](https://github.com/awslabs/aws-sdk-rust) (Apache-2.0) | Adapt: WebDAV/S3 transport and offsite backup, after ETag and signer parity tests |
| [bosun-ai/swiftide](https://github.com/bosun-ai/swiftide), [Abraxas-365/langchain-rust](https://github.com/Abraxas-365/langchain-rust) (MIT), [anush008/fastembed-rs](https://github.com/anush008/fastembed-rs) (Apache-2.0) | Reference: RAG pipelines and embeddings |
| [ramosbugs/oauth2-rs](https://github.com/ramosbugs/oauth2-rs) (Apache-2.0) and [ramosbugs/openidconnect-rs](https://github.com/ramosbugs/openidconnect-rs) (MIT) | Adopt: connector OAuth routes |
| [juhaku/utoipa](https://github.com/juhaku/utoipa) (Apache-2.0) | Adapt, if we want an OpenAPI spec |
| [kanidm/webauthn-rs](https://github.com/kanidm/webauthn-rs) (MPL-2.0) | Reference: a differential oracle for our `passkey` crate |
| [atuinsh/atuin](https://github.com/atuinsh/atuin) (MIT) and [kanidm/kanidm](https://github.com/kanidm/kanidm) (MPL-2.0) | Reference: Rust auth/session and sync designs |
| kreuzberg, now [xberg-io/xberg](https://github.com/xberg-io/xberg) (MIT) | Reference: a binary spike against the Docling fixtures only |
| [gpustack/gguf-parser-go](https://github.com/gpustack/gguf-parser-go) (MIT) | Reference: GGUF memory estimates for model authority |
| [tokio-rs/tokio](https://github.com/tokio-rs/tokio) (MIT) `Semaphore` | Adopt: admission leases |
| llama-optimize (repository not pinned down) | Reference: design of experiments for autotune |
| llama.cpp router mode and `--fit` (above) | Adopt as configuration where it matches (the research's recommendation). The owner then chose a native Rust router for engines router mode cannot spawn (noevia-rs#443) |

**Excluded:**
- **Licence.** [Helicone/ai-gateway](https://github.com/Helicone/ai-gateway) is GPL-3.0 and stale. [trailbase](https://github.com/trailbaseio/trailbase) is OSL-3.0. Vaultwarden, Lemmy, Plume and Cherry Studio are AGPL. lldap, PinePods and Chatbox are GPL. Jan, Zed and Tabby have mixed or unverified licences.
- **Archived.** [tensorzero/tensorzero](https://github.com/tensorzero/tensorzero) has been archived since 2026-06.
- **Stale.** [extractous](https://github.com/yobix-ai/extractous) (last push 2024-12; it wraps Tika), [AIChat](https://github.com/sigoden/aichat) (last push 2026-02) and readability-rs.

No existing app replaces a whole noevia subsystem, and no JS-to-Rust transpiler was worth using.

### Tried and rejected

| Idea | Came from | Why not |
| --- | --- | --- |
| Move serving to vLLM | [vLLM](https://docs.vllm.ai/en/latest/getting_started/installation/gpu/), [ROCm](https://rocm.docs.amd.com/projects/ai-ecosystem/en/latest/inference/vllm.html), [llm-tracker](https://llm-tracker.info/howto/AMD-GPUs) | Measured against llama.cpp on this hardware; no silent migration ([spec](spec-backend-portability.md)) |
| One "master container" like Nextcloud AIO | [research-master-container.md](research-master-container.md) | Don't build; Compose Manager already does the job |
| Swap Tailscale for Headscale or NetBird | [research-remote-access.md](research-remote-access.md) | Neither changes the data path; not worth the migration |
| Serve the Diary corpus over SMB from the Mac | [Samba leases](https://www.samba.org/samba/docs/current/man-html/smb.conf.5.html#SMB2LEASES), [SQLite over a network](https://www.sqlite.org/useovernet.html) | Retired 2026-09-18 (D22); plain files and WebDAV won |
| Keep mirroring backups with host rclone | [rclone](https://rclone.org) | Replaced by noevia's own Google Drive upload, so the whole flow is in one place |
| Bulk model delete, and a command palette in the model manager | The model-loader parity audit | Rare and destructive; and a palette is an app-wide concern, not a model one |
| Run an agent-workspace template whole for coworkers | [CopilotKit/OpenDots](https://github.com/CopilotKit/OpenDots), [OpenBot](https://github.com/CopilotKit/OpenBot), [OpenDuet](https://github.com/CopilotKit/OpenDuet) (see Coworkers and Spaces above) | Conversations and memory need a separately licensed service with online licence renewal, the agent runtime is a Node server, and usage telemetry is on by default; noevia is local-first with a Rust backend. The feature is built natively and only permissively licensed (MIT) code from these templates is adapted |
| Vendor an agent framework, or adopt an external harness as noevia's API | Every harness read above | Kept as references and adapters, never as the architecture ([roadmap history](roadmap-history.md#explicitly-not-doing)) |

## Where the longer write-ups live

[research-findings-2026-09-17.md](research-findings-2026-09-17.md) ·
[research-known-good-settings.md](research-known-good-settings.md) ·
[research-master-container.md](research-master-container.md) ·
[research-references.md](research-references.md) ·
[research-remote-access.md](research-remote-access.md) ·
[spec-backend-portability.md](spec-backend-portability.md) ·
[spec-agent-execution.md](spec-agent-execution.md) ·
[dav.md](dav.md)

Adding a source: put it in the table it belongs to, say plainly what it was used for, and mark
whether anything of it ships. A link with no purpose beside it is not a source, it is a bookmark.

Adding an idea: say where it came from and what happened to it. An idea that was dropped is worth
more here than one that shipped — the shipped one is visible in the app, the dropped one is only
visible here, and without it the next person re-reads the same source and re-reaches the same
dead end.

### Material refinement — 2026-09-22

[Material audit](material-audit-2026-09-22.md) records the Apple HIG materials, Meet Liquid Glass,
Material 3 color roles and user-supplied Liquid Aqua 2.0 reference. The CodePen controls were
visually inspected; no CodePen source was copied. Glassmorphism was removed as a separate mode.
