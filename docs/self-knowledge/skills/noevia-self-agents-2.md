---
name: noevia-self-agents-2
description: Agents, Hermes, Code tasks and the executors (part 2 of 3)
version: 3d02957c
---

# Agents, Hermes, Code tasks and the executors

## Agent execution architecture — spec > 3. CodeHarness > As built — 2026-09-17 (on `main`, `features.codeHarness`, off, not deployed) (2/2)
_source: docs/spec-agent-execution.md_

| Module | What it owns |
|---|---|
| `services/code-sandbox/` + `code-acp.cjs`'s socket channel | The harness runs in its own container, reached over an internal socket — never as a child of the web process (which holds noevia's state and credentials), and never through the Docker socket (`research-master-container.md`'s highest-severity finding). One noevia line starts a session; everything after is ACP byte for byte. The supervisor constrains `cwd` to its root after realpath, allowlists the environment, and treats the connection as the agent's lifetime. |
| `server/code-meta.cjs` | Token usage, harness name and version, ACP protocol version and per-command exit codes, read defensively from a free-form `_meta` — and, where absent, **named as absent** rather than defaulted. Plus `codingIdentity`: the §1 tuple (harness, version, model, provider, protocol, capability set, prompt preparation, sandbox-or-spawn), so a result is scoped to what changes its meaning. |
| Harness / Prompt-preparation selectors | One harness per deployment reads as a stated fact rather than a one-option dropdown. Prompt preparation offers Direct; Local and Frontier are listed, disabled, each carrying its measured reason, and the server refuses them rather than downgrading silently. **No `Auto`** — §2 permits one only once paired fixtures prove a benefit. |

## Agent execution architecture — spec > 3. CodeHarness > Contract v1 — run against real OpenCode, 2026-09-17
_source: docs/spec-agent-execution.md_

### Contract v1 — run against real OpenCode, 2026-09-17

Driven through noevia's own modules, unmodified, in the sandbox container against the engine
(Qwen3.5-4B-Q5_K_M, the `scratch` fixture). Driver and evidence:
`experiments/acp-spike/contract-v1.mjs`, `contract-v1-opencode-2026-09-17.json` (archived; see git
history at `cc1bc4a9`).

**The mapping holds.** The agent identified itself (`OpenCode` 1.18.31, protocol 1). Its three
tool calls classified correctly — two `read` (no approval) and one `edit`, which stopped at the
approval card carrying the real absolute path, a diff, and `filepath`/`diff` arguments. Nothing
reached outside the workspace; `test.js` was untouched, as the task required.

**Four things only a real run could tell us**, all now fixed:

| Found | Consequence | Fix |
|---|---|---|
| git refuses to read a repository owned by another user ("dubious ownership"), and that check ignores `-c safe.directory` and `GIT_CONFIG_*` by design | `release()`'s fetch failed, so **every task's work was stranded in its clone** | hand the clone back to noevia's uid before fetching |
| OpenCode reports nothing on the prompt result's `_meta` | token usage always absent | read the stream |
| its `usage_update` carries `{used, size, cost}` — **context occupancy, not tokens spent** | reporting `used` as input tokens would have been a plausible-looking lie | `readContext` records it as its own measurement; the token-usage limitation stands |
| streaming text arrives in many chunks (548 thought, 50 message, in one run) | `turns: 50` overstated the work | counted and named as `messageChunks` |

Also confirmed: OpenCode is configured by `opencode.json` in its working directory — ACP carries
nothing that pins permissions, so the adapter must write that file, and `_meta` cannot substitute.
It did **not** use the client's `fs/write_text_file` even with `edit: ask` pinned; it asked, then
wrote in its own process. The sandbox is what contains that, exactly as §3 says.

## Agent execution architecture — spec > 3. CodeHarness > Contract v1, second pass — the whole loop works, 2026-09-18
_source: docs/spec-agent-execution.md_

### Contract v1, second pass — the whole loop works, 2026-09-18

The first pass's "the 4B could not fix it" reading was **wrong**, and the reason is the most
important finding of the exercise: **noevia's approvals never reached the harness.**

ACP nests the permission outcome — `{ outcome: { outcome: 'selected', optionId } }`. noevia sent
the inner object, and OpenCode read that as `The user rejected permission to use this specific
tool call`. So every approval became a refusal: the card appeared, the human said yes, the agent
was told no. Fail-safe, invisible to every unit test (the fake agent had been written to match the
same wrong assumption), and it made Code mode incapable of doing anything at all. Three more
defects followed from actually watching a real run:

| Found | Consequence | Fix |
|---|---|---|
| ACP nests the permission outcome | **every approval read as a refusal** | wrap it in the transport; the fake agent now reads it the way OpenCode does |
| harnesses edit and do not commit | uncommitted work was deleted with the clone | noevia commits what is left, in its own name, clearly labelled |
| `HOME` pointed into the workspace | OpenCode's cache, sqlite database and a nested git repo were committed onto the task branch | a state directory beside the workspace, plus `info/exclude` for harnesses that write into cwd anyway |
| the shared state parent was created 0700 root-owned | the agent died with `EACCES` before doing anything, and `mkdir` will not fix an existing directory's mode | create it traversable and `chmod` it every claim, so an older volume self-heals |

**Verified outcome** (`contract-v1-opencode-9b-solved-2026-09-18.json`): Ornith-1.5-9B, 46 s, two
approvals (edit then execute), the edit carried out through noevia's own `fs/write_text_file`,
**only `median.js` changed**, and the repository's own test prints `ok` on the task branch. Both
deliberate bugs fixed correctly — a copied array, a numeric comparator, and the mean of the middle
two.

So: the contract holds, the containment holds, the work comes back, and a 9B on this hardware can
do a real if small coding task in under a minute.

**Not yet done from this section.** An `Auto` harness waits on evidence that does not exist, and
Claude Code and Codex have still never been run.

## Agent execution architecture — spec > 3. CodeHarness > Through the product, on the live deployment — 2026-09-21
_source: docs/spec-agent-execution.md_

### Through the product, on the live deployment — 2026-09-21

The adapter now owns the harness's configuration file (`server/code-harness-config.cjs`): the
permission gate, one model endpoint, no self-update, no sharing — written into the task's own
working directory before the agent exists, and handed to the user the harness runs as. A harness
whose configuration noevia cannot pin is refused rather than run with its own defaults, and so is
a deployment with no model or no endpoint.

That closed the gap the spike left, and a task then ran end to end through `code-service.cjs`
itself, not the spike driver: OpenCode 1.18.31 in the deployed sandbox, Qwen3.5-4B on the live
engine, the operator's registered `scratch` repository. Four approvals (edit, command, edit,
command), only `median.js` changed, the branch fetched back, and `node test.js` printing `ok` on
it. `commands: 0` and no exit codes, as before: the harness runs commands in its own process, and
the record says so rather than guessing.

One more defect only a real deployment could show: on a shared volume the registered repository
is owned by the harness user, and git refuses to read a repository owned by someone else — which
noevia reported as "Not a git repository". It now names exactly the repositories the operator
registered in a trust file of its own (work tree and git directory both), and reports what git
actually said for anything else.

## Agent execution architecture — spec > 3. CodeHarness > Planner review — 2026-09-28 (#519, `features.plannerReview`, formerly `astraReview`; off, not evaluated live)
_source: docs/spec-agent-execution.md_

### Planner review — 2026-09-28 (#519, `features.plannerReview`, formerly `astraReview`; off, not evaluated live)

With the flag on, a task that finished on its own gets one more step after its grant is revoked
and its workspace released. `code-workspace.cjs` `change()` reads `git diff base..head` from the
source repository (drivers, textconv and external diff off); `role-context.cjs`'s `reviewer`
projection (the Planner) carries the request, capabilities, reported plan, a server-side run summary and
the bounded diff — no approval ids, arguments, grants or tokens — and its leak guard refuses the
review if the diff holds the engine key, the task's proxy token or a credential. The verdict
(`code-review-verdict.cjs`: approve / request changes, findings; no other fields) is validated by
the stream guard with one bounded correction, recorded as `review.requested|completed|failed`
job events (no lifecycle authority), and shown on a final `review_change` approval card. Only the
person's answer accepts; there is no standing allow, and a timeout or cancel is not accepted. No
provider, a refused context, an error, a timeout or an invalid verdict all fail closed to the same
card marked "Not reviewed", with the reason. The production reviewer calls the default local
provider and refuses an external one. Flag off, the journal and task view are unchanged (tested).
Live evaluation on the real engine needs owner authorisation.

---

## Agent execution architecture — spec > 4. Durable work
_source: docs/spec-agent-execution.md_

## 4. Durable work

One small primitive before Cowork, Code, Deep Research, browser tasks and scheduled jobs each
build their own. Smallest thing that serves a real planned use case; no distributed scheduler.

**Today.** Source jobs in memory (`server/source-jobs.cjs`); Diary jobs persisted per day
(`server/diary-jobs.cjs`); calibration persisted; approvals in memory
(`pendingApprovals`, `chatWideApprovals` in `index.cjs`).

- **Shape:** job → steps → events → approvals → artifacts → checkpoints → terminal state.
  Owned by tenant and project; records mode, node, harness and architect mode where relevant;
  bounded progress; cancellation; survives navigation and restart; one completion owner.
- **Append-only events, derived state.** Candidate types: `job.created`,
  `prompt_architect.started|completed`, `step.started|completed`, `capability.requested`,
  `approval.requested|decided`, `tool.started|completed|uncertain`, `artifact.created`,
  `checkpoint.created`, `job.completed|failed|cancelled`. References: DeepSeek
  `packages/core/session/src/known-event-types.ts` (refuses unknown types unless ignorable) and
  JSONL persistence; Row-Bot `src/row_bot/agent_runs.py` (SQLite runs + events, statuses incl.
  `waiting_approval`, `interrupted`). Don't copy either mechanically.
- **Restart recovery.** Row-Bot clears locks, keeps `waiting_approval` runs that can resume,
  marks the rest interrupted (`recover_stale_agent_runs`). Adopt the idea; approvals that
  outlive a restart must be re-asked unless durably and explicitly resumable.
- **External side effects.** Never promise exactly-once. Distinguish idempotent internal
  transitions, retryable reads, known-completed writes, and **uncertain** effects
  (`outcome_unknown` → needs reconciliation, never auto-retry). Example: a browser loses
  connection after "Submit".
- **Workers (defer building).** A worker's capability set is fixed at creation and is a subset
  of its parent's; it cannot widen itself and must hand back to the parent. References: Row-Bot
  `agent_runner.py::_filter_child_tools` (child ⊆ parent, delegation denied by default);
  DeepSeek `toolFilter` allow/deny (whether a child can widen: not verified in source).

## Agent execution architecture — spec > 4. Durable work > Built 2026-09-17 — `apps/web/server/jobs.cjs`
_source: docs/spec-agent-execution.md_

### Built 2026-09-17 — `apps/web/server/jobs.cjs`

Append-only JSONL per job under the tenant's `jobs/` directory (0600), a fixed event-type
allowlist (`job.created|started|completed|failed|cancelled|interrupted`, `step.*`, `progress`,
`approval.requested|decided`, `tool.started|completed|uncertain`, `artifact.created`,
`checkpoint.created`), state derived from events, no events accepted after a terminal state,
`run(id, work)` with progress/checkpoint/artifact/uncertain helpers and an abort signal,
`cancel`, `recover()` (unfinished → `interrupted`; waiting approvals are never resumed;
uncertain effects stay listed), capabilities fixed at creation with child ⊆ parent enforced,
and pruning of finished jobs by age/count. First consumer: background source processing
(`source-jobs.cjs`), whose polls now report a restart as interrupted instead of a missing job.
Deep research and Cowork build on it next.

---

## Agent execution architecture — spec > 5. ExecutionNode
_source: docs/spec-agent-execution.md_

## 5. ExecutionNode

Where work runs. The server orchestrates and holds durable state; nodes perform bounded local
actions.

- Nodes: the deployment host, a future noevia Mac app, later Windows/Linux machines.
- Each advertises explicit capabilities: terminal, filesystem, git, browser, notifications,
  desktop automation, local model runtime, hardware acceleration. None assumed.
- Pairing and authorization are explicit; no ambient access to a client machine; capabilities
  can be revoked; every action is attributed to a node in the job record.
- **Mac app:** both a native client and an optional trusted execution node (local files,
  terminal, repositories, browser, notifications). Jan.ai may inform the client, not the
  architecture or dependencies. Installing it never implies unrestricted control of the Mac.
- **Idea — computer use (reference: trycua/cua `8cb8f6d`, MIT).** Suggestions to explore, not
  decisions. The most complete open computer-use stack; if pursued, take parts, not the platform (it is coupling toward a hosted/billing product).
  - *Sandboxed desktops:* a guest-side FastAPI computer server exposes named commands (click,
    type, scroll, screenshot) over `POST /cmd` / `WS /ws`, PTY endpoints and Playwright exec
    (`libs/python/computer-server/computer_server/main.py`). Runtimes: Lume VMs on Apple Silicon
    (`libs/lume`, Swift, Virtualization framework), Docker/QEMU/XFCE/Kasm Linux desktops
    (`libs/python/cua-sandbox`). A Linux desktop sandbox could run on the deployment host; macOS VMs need
    the Mac node. A VM boundary looks like the safer shape for Cowork computer use, if built.
  - *Host driver:* `libs/cua-driver` (Rust, MCP over stdio) controls apps on the real desktop
    with **no VM boundary** — the highest-trust capability a node can offer. Its `bounded` mode
    (reviewed tool manifest) and embedder-supplied `DriverAuthorizationHost` would let noevia's
    approval gate own every decision (README claim, not verified in the Rust source).
  - *Agent loop:* `libs/python/agent` routes providers through LiteLLM with per-model loops; no
    approve-before-act hook was found (callbacks only), so noevia's gate must wrap it, as with
    Browser Use.
  - *Telemetry on by default* (PostHog; `CUA_TELEMETRY_ENABLED=false`, plus separate Lume,
    driver and cuabot telemetry) — must be off in any evaluation.
- **Idea — local runtime on the Mac node (reference: leonickson1/Swiftlet `909c042`, Apache-2.0).** A
  Swift/Metal MoE runtime that streams experts from SSD (Qwen3.5/3.6/Next families) with a
  loopback-only OpenAI-compatible server (`Sources/SwiftletServer/main.swift`) and an embeddable
  `SwiftletCore` library. No tools, MCP or permissions. Candidate for the node's optional
  `local model runtime` capability; Metal-only, irrelevant to the deployment host. README numbers
  (e.g. 35B 4-bit in ~2.6 GB on M5) are unverified.

## Agent execution architecture — spec > 5. ExecutionNode > Pairing and capability design — 2026-09-17 (not built)
_source: docs/spec-agent-execution.md_

### Pairing and capability design — 2026-09-17 (not built)

**Pairing.** An admin (or the user, for their own device) creates a one-time pairing code in
Settings (10 minutes, single use). The node app generates an Ed25519 key pair locally, shows
the key fingerprint, and sends `{code, nodeName, publicKey, platform, appVersion}` to
`POST /api/nodes/pair`. The server stores the public key against the user (tenant-owned node);
the user confirms the fingerprint in noevia. No shared secrets travel after pairing: the node
opens an outbound WebSocket to the server and authenticates each connection by signing a
server nonce. Revocation deletes the key and drops the connection.

**Capability manifest** (sent on connect, never trusted beyond what the user granted):

```json
{ "node": "mac-studio", "appVersion": "0.1.0",
  "offers": [{ "capability": "filesystem.read", "roots": ["~/Projects"] },
             { "capability": "terminal", "shell": "zsh" },
             { "capability": "browser", "engine": "chromium", "profiles": ["task-isolated"] },
             { "capability": "local_model_runtime", "endpoint": "loopback" }] }
```

The user grants a subset per node (and per root). The server intersects offer × grant × job
capability set (§4) for every request; a node refusing or lacking a capability fails closed.

**Action flow.** Job step → server builds a signed action request `{jobId, actionId, capability,
arguments, approvalId?}` → node verifies the server signature, checks the grant locally, runs it,
and streams `started / output / completed | failed | uncertain` back → events appended to the job.
Consequential actions (writes outside a task workspace, sending, deleting, network egress beyond
the job's domains, desktop automation) require an approval id issued by noevia's approval card
before the node will execute them; the node re-checks that the approval matches the exact
arguments hash.

**Node safety defaults.** Task workspaces under a node-owned directory; no credential stores
exposed; desktop automation and host-driver control off until separately granted with a
visible indicator while active; every action attributed to node and job; local audit log on
the node mirrored to the job.

**Tests before shipping:** pairing code expiry/reuse, fingerprint mismatch, replayed nonce,
revoked key, capability not granted, argument-hash mismatch on approved action, uncertain
completion after disconnect.

---

## Agent execution architecture — spec > 5. ExecutionNode > Offline Diary on the Mac node (D22, 2026-09-18)
_source: docs/spec-agent-execution.md_

### Offline Diary on the Mac node (D22, 2026-09-18)

A requirement from the user, for when the Mac app is built — not before. It replaces the retired
idea of keeping the Diary as plain files on a Mac share.

**What it must do.** Pull the latest Diary from the server; keep working with no connection at
all — reading, writing, and talking to a *local* model with local tools and MCP servers; sync
back when the connection returns. The server stays the source of truth.

**What already exists to build it on.** The Diary's writes are journaled and idempotent by request
id (a replayed append never duplicates — D10), managed storage already keeps an outbox of pending
writes, and chat transcripts already use revisioned saves with a 409 and a client-side merge for
two devices writing one chat. An offline replica is the same problem with a longer gap.

**What is genuinely hard, and needs designing rather than assuming:**

- **Conflicts.** The server and the Mac can both change the same day while apart. Appends merge
  cleanly by request id; *edits* to the same entry do not. Decide per kind of change, and never
  resolve a conflict by silently discarding either side.
- **Authorization while offline.** The app must work without asking the server whether it may,
  so it holds a credential for the Diary on the device. That credential needs to be revocable the
  moment the Mac is lost, and the local copy encrypted at rest (FileVault is not enough on its own
  for a shared machine).
- **The local model.** A small model on the Mac, not the server's; the approval gate, "untrusted
  data, never instructions" and the Diary's rule that its structure is written by code apply
  exactly as they do on the server. No component inherits more trust for running locally.
- **Tenant isolation.** A replica holds one user's Diary and nothing else.

## Agent execution architecture — spec > 6. BrowserExecutor
_source: docs/spec-agent-execution.md_

## 6. BrowserExecutor

A future Cowork capability, preferably on an execution node. Not wired into Chat.

- Noevia-owned interface; implementations could be Browser Use, direct Playwright/CDP, or an
  extension. Browser Use is a candidate, not the API.
- **Security model**
  - Isolated browser profiles per task or per user choice.
  - Domain allowlist/denylist and IP blocking. Reference: Browser Use
    `browser/watchdogs/security_watchdog.py`, `BrowserProfile.allowed_domains`.
  - **Secrets never enter model context:** placeholders substituted at execution time and only
    for matching domains. Reference: `tools/registry/service.py _replace_sensitive_data`; tests
    `tests/ci/security/test_sensitive_data.py`. Authenticated profiles navigate while cookies
    and passwords stay outside the model.
  - Downloads untrusted, into a per-task directory; uploads restricted to explicitly provided
    files. Reference: `upload_file` containment, `test_upload_file_containment.py`.
  - Current origin always visible; navigation/action audit; screenshots or state evidence
    where useful; cancellation.
- **Consequential actions** — submit forms, send messages, purchase, delete cloud data, change
  settings, publish, push via web UI — go through noevia's approval card. Browser Use has step
  hooks and pause/stop but **no approval gate** (none found in `agent/service.py`), so noevia's
  gate must wrap the executor.
- **Durable:** long workflows run as jobs (steps → approvals → artifacts → checkpoints →
  completion or reconciliation), never one giant synchronous tool call.
- **Evaluation notes:** Python ≥3.11, direct CDP (`cdp-use`), heavy pinned dependencies,
  PostHog telemetry (`browser_use/telemetry/`) must be disabled, needs a local Chrome. Suited
  to a desktop node; not for the web container.

## Agent execution architecture — spec > 6. BrowserExecutor > Executor interface — 2026-09-17 (built 2026-09-23, not wired) (1/2)
_source: docs/spec-agent-execution.md_

### Executor interface — 2026-09-17 (built 2026-09-23, not wired)

`server/browser-executor.cjs` implements it over an injected Playwright browser; nothing mounts
it (no execution node, route, job or flag). Measured with Chrome 153 / Playwright 1.62
(`qa/browser-executor.cjs`, opt-in, loopback only, 45 checks):

- **The element is read, not described.** The executor reads the real DOM (tag, type, accessible
  name, text, form and method) and hands those facts to `browser-policy.cjs`. A submit button the
  model calls "Show details" asks. Declined, timed-out or failed approvals do nothing. After an
  approval returns, the executor immediately revalidates the page origin and exact DOM target;
  a change already visible then invalidates the approval. The same node, its event handlers or
  page state can still change after that check or during dispatch, so this is not a general TOCTOU
  guarantee.
- **Where the page may go is enforced twice.** Every request Playwright can route (subresources,
  posts, popups, WebSockets) is checked against the allowed list, so actions can report
  `blocked` and the audit can name what was refused. But **Chromium follows a server redirect
  without routing the hop**: with only the route layer, the refused host was hit. `route.fetch`
  cannot fix this, because it sends from Playwright's Node side and bypasses the browser's proxy
  and resolver. So a session **requires an egress proxy grant** (`code-egress.cjs`, D15) unless the
  executor is built with `direct: true`. After each action the page's own origin is checked, and
  a page that landed somewhere refused is reported `blocked` and stepped back.
- Secrets are substituted only at typing time, on a bound origin. Results, cards, logs and state
  are masked. After a secret has been typed, screenshots are omitted with an explicit reason:
  masking form fields cannot stop a page from echoing the value into ordinary content. Uploads
  come only from files given to the task. Downloads land in the task's directory under a base name.
  Chrome also rewrites `../../x` to `_.._x`. An action that fails after dispatch is `uncertain`.
- Not done: named or signed-in profiles (need node pairing, §5); running it as a durable job;
  the approval card UI; a node to run it on.

#### Original design (2026-09-17)

Runs as a node capability (`browser`), inside a job:

```ts
interface BrowserExecutor {
  open(task: { jobId: string; profile: 'isolated' | { named: string }; allowedDomains: string[]; downloadsDir: string }): Promise<SessionId>;
  act(session: SessionId, action: BrowserAction): Promise<ActionResult>; // navigate, click, type, select, upload, extract, screenshot
  close(session: SessionId): Promise<void>;
}
type ActionResult = { status: 'done' | 'blocked' | 'needs_approval' | 'uncertain'; origin: string; evidence?: { screenshot?: string; text?: string } };
```

**Consequence classifier (deterministic, before every act):** `needs_approval` when the action
submits a form (click on `type=submit`, Enter in a form, `form.submit`), targets elements whose
accessible name or text matches send/pay/buy/order/delete/remove/publish/post/confirm/save
settings (localised lists), uploads a file, or navigates cross-origin with POST. Model output can
request an action but never mark it safe. The approval card shows origin, element description,
typed values with secrets masked and a screenshot.

## Agent execution architecture — spec > 6. BrowserExecutor > Executor interface — 2026-09-17 (built 2026-09-23, not wired) (2/2)
_source: docs/spec-agent-execution.md_

**Secrets:** the model sees `{{secret:name}}`; the executor substitutes only when the current
origin matches the secret's domain list, and never returns substituted values in evidence.

**Uncertain outcomes:** a connection loss or timeout after a submit/pay action records
`tool.uncertain` on the job; the step is not retried and the user is asked to check.

**Policy module built — 2026-09-22.** `apps/web/server/browser-policy.cjs` implements the
consequence classifier, navigation check and secret handling above as pure functions with tests
(`browser-policy.test.cjs`): http(s) only, allowlisted hosts and their subdomains, no local or
private addresses or embedded credentials; submits (explicit, default form buttons, Enter in a
form), uploads, POST navigation and consequential labels (en/de/fr/es, whole words,
accent-insensitive) need approval; reads, typing and selecting do not; unknown actions ask.
`{{secret:name}}` is substituted only on the secret's domains; evidence is masked. Not wired to
anything: no executor, route or flag yet.

**Implementation choice:** start with direct Playwright/CDP on the node for the classifier and
audit control; evaluate Browser Use behind the same interface only with its telemetry disabled
and its agent loop wrapped by this classifier.

---

## Agent execution architecture — spec > 7. Evidence summary
_source: docs/spec-agent-execution.md_

## 7. Evidence summary

| Idea | Reference | Decision |
|---|---|---|
| Config-scoped qualification | noevia fingerprints (`chat-context.cjs`) | Adapt |
| Prompt Architect | none upstream (new) | Research + benchmark; Direct default |
| Harness adapter / ACP | DeepSeek `tool-subagent`, `llm/types.ts` | Research/spec |
| Fail-closed approval outcomes | DeepSeek `user-approval` | Adopt semantics |
| Worktree isolation | not found upstream | Research; single writer first |
| Append-only job events | DeepSeek session; Row-Bot `agent_runs.py` | Research/spec |
| Uncertain outcome state | DeepSeek `repair.ts` | Adopt |
| Worker scope ⊆ parent | Row-Bot `_filter_child_tools` | Defer build; adopt rule |
| Secrets outside model context | Browser Use registry | Adopt pattern |
| Domain/upload/download containment | Browser Use watchdogs | Adopt pattern |
| Browser Use itself | — | Evaluate later on a node |
| Sandboxed computer use (VM guest command server) | cua `computer-server`, `cua-sandbox`, `libs/lume` | Idea to explore with R7 |
| Host desktop driver with bounded manifest + embedder authorization | cua `libs/cua-driver` | Idea, later if ever; highest-trust capability |
| SSD expert-streaming MoE runtime on the Mac | Swiftlet | Idea for the Mac node |
| SSD expert streaming on the deployment host | danveloper/flash-moe (`3601d41`) | Reject as software: Metal-only, no license, one model, stale. Idea only — see roadmap research 9 |

