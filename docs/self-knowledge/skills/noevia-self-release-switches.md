---
name: noevia-self-release-switches
description: Feature flags, kit switches, dependencies and holds
version: c319f5c7
---

# Feature flags, kit switches, dependencies and holds

## Feature flags (catalog) (1/3)
_source: rs/contracts/features/catalog.json_

Catalog flags are read at `/api/features`. An administrator flips a live flag with PUT /api/admin/features/<id>; a restart flag takes effect at the next web restart. The env var only sets the default.

## Feature flags (catalog) (2/3)
_source: rs/contracts/features/catalog.json_

| flag | env | default | flip | needs | what it does |
|---|---|---|---|---|---|
| stepSupervision | NOEVIA_FEATURE_STEP_SUPERVISION | off | live | decisionChoice | Let a decision provider advise whether to continue, verify tool results or pause for review between chat steps. Keeps existing behavior if unavailable. Approval |
| systemOneRouting | NOEVIA_FEATURE_SYSTEM_ONE_ROUTING | off | live | systemOne | Use the configured decision service to choose Fast, Smart or Code for new Auto-routed messages. Falls back to the current router when unavailable. Manual model  |
| toolGate | NOEVIA_FEATURE_TOOL_GATE | off | live | decisionChoice | Let the decision service decide when a message needs a tool, then pre-run read-only tools or require the model to call one. Writes still go through the approval |
| previews | NOEVIA_FEATURE_PREVIEWS | off | live | none | Show early versions of Scheduled, Plugins, Explore and Code that are still being built. |
| diaryMcpWrite | NOEVIA_FEATURE_DIARY_MCP_WRITE | off | restart | none | Let the assistant add new entries to your Diary, and only after you approve each one. It cannot change or delete what is already there. |
| deepResearch | NOEVIA_FEATURE_DEEP_RESEARCH | off | live | none | Administrators can run bounded research jobs that save a cited report to a project. |
| offsiteBackup | NOEVIA_FEATURE_OFFSITE_BACKUP | off | live | none | Nightly encrypted copies of the whole server, to a folder mirrored to Google Drive or to an S3-compatible target. |
| toolRouter | NOEVIA_FEATURE_TOOL_ROUTER | off | live | none | Send only the project's toolboxes that match each message (needs a search model); falls back to all of them. |
| codeHarness | NOEVIA_FEATURE_CODE_HARNESS | off | live | none | Administrators can run a coding assistant on a separate copy of the code for each task, with every change going through the approval card. |
| plannerReview | NOEVIA_FEATURE_PLANNER_REVIEW | off | live | none | After a Code task finishes, a reviewer model reads the change and gives an approve or request-changes verdict on a final card. It is advice only: you still acce |
| browserExecutor | NOEVIA_FEATURE_BROWSER_EXECUTOR | off | live | browser | Administrators can run a domain-scoped Chromium session as a durable job, with every consequential action through the approval card. |
| constrainedPlanDecoding | NOEVIA_FEATURE_CONSTRAINED_PLAN_DECODING | off | live | none | Ask the local llama.cpp engine to constrain the plan artifact to its JSON schema. Adds to the after-the-fact validation and falls back to unconstrained generati |
| codePipeline | NOEVIA_FEATURE_CODE_PIPELINE | off | live | codeSandbox | Offer a Planner preparation for Code tasks: the Planner writes a plan, the coding agent carries it out, the operator’s tests run in a separate verifier, the Pla |
| codeMerge | NOEVIA_FEATURE_CODE_MERGE | off | live | codeSandbox | When you accept a Planner pipeline task, fast-forward the branch it started from to the reviewed commit. Nothing is merged if that branch has moved or the task  |
| executorGuard | NOEVIA_FEATURE_EXECUTOR_GUARD | off | live | none | Check every tool call the coding agent makes against its schema before anything else sees it. A malformed call is refused with the reason, so the agent can corr |

## Feature flags (catalog) (3/3)
_source: rs/contracts/features/catalog.json_

| chatFraming | NOEVIA_FEATURE_CHAT_FRAMING | off | live | decisionChoice | Suggest a frame for a new chat from its first message: one of your projects, a kind (search, action, idea, question or code), an existing tag and related chats. |
| framingReasoner | NOEVIA_FEATURE_FRAMING_REASONER | off | live | decisionChoice | For a lookup or a request to get something done, a model condenses what a read-only tool returned into a short, checked summary for the answer. It needs Chat fr |
| brainContext | NOEVIA_FEATURE_BRAIN_CONTEXT | off | live | none | Write every chat and project as Logseq Markdown pages, plus a daily journal, in the Noevia Brain folder of your workspace, and let a chat read its linked pages, |
| provenancePolicy | NOEVIA_FEATURE_PROVENANCE_POLICY | off | live | none | Before a write runs, check where its recipient, web address, host, path or command came from. If any of it is text from a web page, a connector, a document, the |
| routingModes | NOEVIA_FEATURE_ROUTING_MODES | off | live | none | Let each account choose where Auto sends its chats: only local models, a cloud provider it names, or hybrid. In hybrid a message that looks sensitive (Diary con |
| kiwix | NOEVIA_FEATURE_KIWIX | off | restart | none | Look things up in an offline copy of Wikipedia kept on this server. Read-only. |
| chatgptOAuth | NOEVIA_FEATURE_CHATGPT_OAUTH | off | live | none | Let each person connect their own ChatGPT account as a private AI provider. Chats that use it are sent to OpenAI; Diary text, Diary tools and project images nev |
| nativeClientAuth | NOEVIA_FEATURE_NATIVE_CLIENT_AUTH | off | live | trustProxy | Let a native app (such as the macOS client) sign in by showing a short code that you approve in this browser. Each device gets its own token, listed with a Revo |
| steerQueue | NOEVIA_FEATURE_STEER_QUEUE | off | live | none | While a reply is being written, line up your next messages in a queue you can edit, or steer: stop the reply and send your message instead. |
| engineView | NOEVIA_FEATURE_ENGINE_VIEW | off | live | none | Add a Live tab to Engine that shows what the GPU and CPU are doing right now. |

## Web switches the release kit may set
_source: deploy/release-kit/web-switches.txt_

Each row: key, the pattern its value must match, and which side reads it (front, core, both, supervisor). A key not in this table is refused by switch.sh. A flip is a web recreate. Never print a value.

| key | value pattern | read by |
|---|---|---|
| NOEVIA_RUST_RETRIEVAL | ^(shadow\|on)$ | both |
| NOEVIA_RUST_SUPERVISOR | ^1$ | supervisor |
| NOEVIA_RUST_SUPERVISOR_ACK | ^1$ | supervisor |
| NOEVIA_CHAT_EXECUTOR | ^(native\|native:[A-Za-z0-9-]{6,64})$ | front |
| NOEVIA_RUST_MCP_CALLS | ^1$ | both |
| NOEVIA_RUST_DRIVE_TOOLS | ^1$ | both |
| NOEVIA_CODE_EXECUTOR | ^rust$ | both |
| NOEVIA_RUST_SETTINGS_ROUTES | ^1$ | front |
| NOEVIA_RUST_EDIT_TARGET | ^1$ | front |
| NOEVIA_RUST_LEGACY_WEBDAV | ^1$ | front |
| NOEVIA_RUST_SECRETS_ROTATE | ^1$ | front |
| NOEVIA_RUST_PROJECT_CATALOGUE | ^1$ | front |
| NOEVIA_RUST_USAGE_WRITES | ^1$ | both |
| NOEVIA_RUST_PROJECT_WRITE | ^1$ | core |
| NOEVIA_RUST_READ_FILE | ^1$ | front |
| NOEVIA_RUST_INAPP_READS | ^1$ | front |
| NOEVIA_RUST_MODEL_WRITES | ^(rust\|node)$ | both |
| NOEVIA_RUST_MODEL_MANAGER | ^(rust\|node)$ | both |
| NOEVIA_RUST_ENGINE_FACTS | ^(shadow\|rust)$ | front |
| NOEVIA_CHAT_PREPARE | ^(shadow\|shadow:[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})$ | front |
| NOEVIA_RUST_AUTO_ROLES_NATIVE | ^1$ | front |
| NOEVIA_RUST_INFERENCE_BUDGET | ^1$ | front |
| NOEVIA_RUST_FRAMING_SETTINGS | ^1$ | both |
| NOEVIA_RUST_CHAT_PREPARE | ^1$ | front |
| NOEVIA_RUST_TURN_FENCE | ^1$ | both |
| NOEVIA_RUST_MODEL_MANAGER_SCAN | ^1$ | front |
| NOEVIA_RUST_BROWSER_REFUSE | ^1$ | front |
| NOEVIA_RUST_MCP_INTERNAL | ^1$ | both |
| NOEVIA_RUST_CODE_RELAY | ^1$ | both |
| NOEVIA_RUST_CODE_RELAY_LOCAL | ^1$ | front |
| NOEVIA_RUST_CHAT_FACTS | ^1$ | front |
| NOEVIA_RUST_ADMISSION_LATCH | ^rust$ | front |
| NOEVIA_RUST_SWEEP_GUARD | ^rust$ | both |
| CODE_ENGINE_RELAY_PORT | ^[1-9][0-9]{3,4}$ | both |
| NOEVIA_RUST_CHAT_PREPARE_IMAGES | ^1$ | front |
| NOEVIA_RUST_MODEL_FACTS | ^1$ | front |
| NOEVIA_RUST_LOAD_REFUSAL | ^rust$ | front |
| NOEVIA_RUST_CHAT_BRIDGES | ^1$ | front |
| NOEVIA_RUST_CHAT_FENCE | ^1$ | both |
| NOEVIA_RUST_APPROVAL_REVOKE | ^1$ | front |
| NOEVIA_RUST_EMBEDDING_OWNER | ^1$ | front |
| NOEVIA_RUST_MODEL_ASSIGNMENTS_FACTS | ^1$ | front |
| NOEVIA_RUST_MACHINE_PROBES | ^1$ | front |
| NOEVIA_RUST_MAINT_AUTHORITY | ^1$ | front |
| NOEVIA_RUST_TOOL_EXEC | ^(drive\|page-save\|mcp\|drive,(page-save\|mcp)\|page-save,(drive\|mcp)\|mcp,(drive\|page-save)\|drive,(page-save,mcp\|mcp,page-save)\|page-save,(drive,mcp\|mcp,drive)\|mcp,(drive,page-save\|page-save,drive))$ | front |
| NOEVIA_RUST_CHAT_GRANTS | ^1$ | front |
| NOEVIA_RUST_ADMISSION_AUTHORITY | ^1$ | front |
| NOEVIA_RUST_DOWNLOAD_TRACKER | ^1$ | front |
| NOEVIA_RUST_MODEL_STATE_FORGET | ^1$ | front |
| NOEVIA_RUST_NODE_PRESENCE_EAGER | ^1$ | front |
| NOEVIA_PROJECT_TEXT_SEARCH | ^1$ | front |
| NOEVIA_AGENTS_FEED | ^1$ | front |
| NOEVIA_UI_V2_DEFAULT | ^1$ | front |
| NOEVIA_RUST_BUDGET_AUTO | ^(shadow\|1)$ | front |
| NOEVIA_FEATURE_AI_PANE | ^1$ | front |
| NOEVIA_FEATURE_MEMORY_SETTINGS | ^1$ | front |
| NOEVIA_GATEWAY | ^1$ | front |

## Switch dependencies and holds
_source: deploy/release-kit/lib.sh_

The kit refuses a flip that would leave a dependency unmet (`<dependent> <required> [value]`; `*` means any non-blank value):

- NOEVIA_RUST_CHAT_BRIDGES NOEVIA_RUST_USAGE_WRITES
- CODE_ENGINE_RELAY_PORT NOEVIA_RUST_CODE_RELAY
- NOEVIA_RUST_CODE_RELAY_LOCAL NOEVIA_RUST_CODE_RELAY
- NOEVIA_RUST_ADMISSION_AUTHORITY NOEVIA_RUST_ADMISSION_LATCH rust
- NOEVIA_RUST_CHAT_FENCE NOEVIA_RUST_TURN_FENCE
- NOEVIA_RUST_BUDGET_AUTO NOEVIA_RUST_INFERENCE_BUDGET
- NOEVIA_GATEWAY MODEL_MANAGER_KIND llamacpp
- NOEVIA_GATEWAY INFERENCE_GATE_AGENT_TOKEN *

Held (must not be in the live env until approved): NOEVIA_RUST_SUPERVISOR_NODE.

Hard holds stay regardless: no chat providers or egress while the brainContext flag is on; memory cloudOk stays off; the Diary is never read, printed or indexed by agents.

## Module web-supervisor/main.rs
_source: rs/bins/web-supervisor/src/main.rs_

noevia-web-supervisor: native port of noevia build/web-supervisor.sh (inert: no image starts it yet).

