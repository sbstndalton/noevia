---
name: noevia-self-harness-1
description: How a chat turn runs: the loop, tool rounds, approvals, skills, limits (part 1 of 3)
version: 979562a9
---

# How a chat turn runs: the loop, tool rounds, approvals, skills, limits

## How a chat turn runs (outline)
_source: tools/self-knowledge/notes/harness-loop.md_

# How a chat turn runs (outline)

A chat turn is one user message and everything the model does until it gives its final answer. The server prepares the turn, calls the model, runs any tools the model asks for, feeds the results back and repeats until the model answers without a tool call.

## How a chat turn runs (outline) > What the server prepares before the model sees the turn
_source: tools/self-knowledge/notes/harness-loop.md_

## What the server prepares before the model sees the turn

- The model that answers is chosen by the chat's routing: a pinned model, or Automatic, where a small decision (system-routing) model picks the role and model for the question. See the roles-routing topic.
- The tools offered are resolved for this chat: the built-in core tools, plus the toolboxes the user opted into for the project, trimmed to the model's tool-count cap and token budget (see "Tool limits"). A toolbox that does not fit is left out whole.
- Context is assembled: the system prompt, the project's instructions, a bounded index of enabled instruction skills (names, descriptions, versions only), retrieved project sources, and brain/memory context when that feature is on and the user's memory settings allow it.

## How a chat turn runs (outline) > The tool round
_source: tools/self-knowledge/notes/harness-loop.md_

## The tool round

1. The model replies with one or more tool calls (name plus JSON arguments that must match the tool's schema).
2. Each call is classified. A read tool runs at once. Any tool that is not listed as a read is a write: it stops at the approval card, with its arguments shown in full, until the person chooses Allow once, Decline or Allow for this chat. A declined write returns a refusal to the model; it must report that nothing was written.
3. The result goes back to the model as a `tool` message keyed by the call's id. Long results are cut to a fixed size; the model should ask for a narrower read (a page range, an offset, a search) instead of expecting more.
4. The model continues. The number of tool rounds per turn is small and bounded (three by default, fewer when the answer is already prefetched), so ask for what you need in as few calls as possible.

## How a chat turn runs (outline) > Skills
_source: tools/self-knowledge/notes/harness-loop.md_

## Skills

An instruction skill is a Markdown file with a name and description in its frontmatter. Only the index is always in context. To use a skill, read its body with `read_project_file` (long skills page with `offset`). A skill never enables a toolbox and never grants approval: tools are chosen by the person in the + menu.

## How a chat turn runs (outline) > Where the work happens
_source: tools/self-knowledge/notes/harness-loop.md_

## Where the work happens

The Rust front (`rs/bins/noevia-server`) serves the routes and, for chat, hands the turn to a native executor when the executor switch is on; the Node core (`core/`) still runs what has not moved. Both are driven by the same switches and the same contracts; which side reads a switch is in the release-switches topic.

## Reusable instruction skills — implemented v1
_source: docs/spec-instruction-skills.md_

# Reusable instruction skills — implemented v1

User-selected scope (2026-09-10): reusable instructions using existing approved
tools. No executable packages, dependency installers, shell hooks or new agent
framework. The lifecycle is implemented; the release record below states deployment status.

## Reusable instruction skills — implemented v1 > Existing building blocks
_source: docs/spec-instruction-skills.md_

## Existing building blocks

Before this change, `index.cjs` parsed simple frontmatter from project source text with
`parseSkillFrontmatter`, lists name/description/version via `skillsIndexFor`, and
uses the existing `read_project_file` tool to load full content. Project
instructions are a separate field. `rag.filesContext` included the same
source files, so the index is not actually the only route for full skill text to
enter context. The index also omits the filename when a display name exists,
although the loading tool requires an exact filename. These are concrete gaps to
fix before adding another storage or execution system.

## Reusable instruction skills — implemented v1 > Scope and lifecycle
_source: docs/spec-instruction-skills.md_

## Scope and lifecycle

Use project-owned Markdown source files as the initial canonical records. A user
creates or uploads a file, reviews its instructions, and explicitly enables it for
that project. Show name, description, exact filename and version. Enable/disable
and remove operate only within the owning project; copying to another project is
explicit. A future personal library may reference these records, but is not
required for v1. No cross-user skill store or automatic external import.

A small metadata subset is sufficient: non-empty scalar name and description,
optional scalar version. State that this is a restricted frontmatter format, not
full YAML compatibility. Bound metadata to 2 KiB, descriptions to 500 characters,
and the enabled index to a finite count/token budget. Reject malformed or duplicate
metadata explicitly. File content remains ordinary Markdown; no scripts execute.

Separate skill selection from ordinary sources. Skill files must not enter RAG
or whole-file fallback as instructions merely because they were uploaded. Enabled
skills enter a bounded metadata index; bodies are loaded through read_project_file
when requested. Disabled skills cannot re-enter through the ordinary source path.
Existing recognized files need a visible compatibility migration/review state,
not silent enabling or silent loss of current behavior.

Updates replace source content through the existing upload/editor path. Preserve
an enabled file's stable identity; show its changed version/content before the
next use. Removal clears selection. No background remote updates. Hash/version
pins should make a single exchange consistent if a skill changes mid-stream.

## Reusable instruction skills — implemented v1 > Instructions and permissions
_source: docs/spec-instruction-skills.md_

## Instructions and permissions

A skill is a task aid, never permission to use an unselected toolbox or bypass a
write decision. Project instructions and the current user request remain visible;
conflicts should be surfaced, not silently resolved by loading another file.
Tool selection stays in the existing + menu. Optional requirements can name
existing toolbox ids as informational metadata; the server does not enable them.
Missing tools produce a clear explanation and a manual choice to configure them.

A read_project_file result must remain reference text rather than acquire higher
instruction authority. Network/file sources may contain prompt injection. All
write calls still pass through the existing server allowlist and Allow once /
Decline / Allow for this chat gate. No skill can grant enduring approval.

## Reusable instruction skills — implemented v1 > Representative workflow: weekly project review
_source: docs/spec-instruction-skills.md_

## Representative workflow: weekly project review

A project-owned `weekly-review.md` skill instructs the model to:
1. Read the selected project notes and list decisions, unresolved questions and
   next actions, citing the source names actually read.
2. Mark missing dates or incomplete sources rather than inventing activity.
3. Draft a concise review in chat.
4. If the user requests saving and the existing notes toolbox is selected,
   propose one note creation with full content through the normal write gate.
5. On Decline, keep the draft in chat and report that no note was written.

This workflow uses existing file reads and an already integrated notes tool. It
needs no new executable capability. A model failing to load the skill must not be
reported as successful execution; show a truthful “loaded” event only when the
file tool actually returns it. Loading does not prove every instruction was followed.

## Reusable instruction skills — implemented v1 > Implementation sequence and acceptance
_source: docs/spec-instruction-skills.md_

## Implementation sequence and acceptance

1. Extract/test the existing parser and index. Include exact filenames, validate
   bounds and distinguish malformed candidate files from ordinary sources.
2. Add stable per-project enablement metadata and a small inspect/toggle surface
   in Sources. Define compatibility behavior for existing frontmatter files before
   shipping; no reset of unrelated projects or source content.
3. Enforce source/RAG exclusion and exchange-version consistency. Keep file reads
   within existing context limits, and make truncation explicit.
4. Add loaded-skill transcript evidence using existing tool events. Test the
   weekly-review workflow with synthetic sources and mocked notes tools.

Acceptance: tenant/project isolation, enable/disable/remove/update, exact-name
loading, metadata/body limits, RAG failure paths, missing toolbox, malformed files,
reload persistence, and all three approval decisions. Verify a disabled skill is
absent from both index and fallback context. Test provider failure and interrupted
loads without extra writes. Synthetic data only; Diary companion remains unchanged.

Implementation follow-up: the existing index now includes exact filenames and
bounded, escaped metadata. This closes the filename/index-size gap only; explicit
selection, migration and source/RAG exclusion were subsequently implemented as recorded below.

## Reusable instruction skills — implemented v1 > Implementation evidence — 2026-09-12
_source: docs/spec-instruction-skills.md_

## Implementation evidence — 2026-09-12

Implemented project-owned review/enable/disable and content-hash re-review on
updates, exact filenames, metadata validation, source/RAG exclusion (including
stale vector hits), bounded paginated reads, missing-tool explanations and
server-side tenant isolation. Existing recognized files require visible review.
Selections persist; removed files lose selections. Mid-exchange updates or
disabling block subsequent reads; already loaded context cannot be revoked.
No new permissions or executable packages are introduced.

349 web tests, typecheck/build and real synthetic HTTP lifecycle/context checks
pass. Browser review covered enable/disable, updated versions, persistence,
keyboard focus and 375/768/1440 widths in both themes. Existing three-decision
approval regressions pass. Deployed as `095d308`; all three services healthy, 301 Linux server checks pass, public assets match.

## Task packet, schema 1
_source: docs/spec-task-packet.md_

# Task packet, schema 1

The task packet is the hand-off contract between the role that reads outside content (the
gatherer: tool results, web pages, files) and the model that writes the answer. It is a framework
interface. Any model that emits this JSON can fill the reasoner role, including a future in-house
reader-reasoner model. The code is in `apps/web/server/task-packet.cjs` and the pipeline that uses
it is in `apps/web/server/framing-reasoner.cjs` (issue #740).

## Task packet, schema 1 > Shape
_source: docs/spec-task-packet.md_

## Shape

```json
{
  "packet_schema": 1,
  "goal": "Find the opening hours of the synthetic museum",
  "facts": [
    {
      "text": "The synthetic museum opens at 09:00 on weekdays.",
      "source": { "kind": "web", "ref": "https://example.invalid/hours" },
      "quote": "Open 09:00-17:00 Mon-Fri"
    },
    { "text": "It is closed on public holidays.", "source": { "kind": "tool", "ref": "synthetic_web_search" } }
  ],
  "constraints": ["Weekdays only"],
  "open_questions": ["Weekend hours are not stated"]
}
```

| Field | Type | Bounds |
| --- | --- | --- |
| `packet_schema` | integer | exactly `1` |
| `goal` | string | 1 to 400 characters after trimming |
| `facts` | array | at most 24 items |
| `facts[].text` | string | 1 to 600 characters |
| `facts[].source.kind` | string | one of `tool`, `web`, `file`, `project`, `chat` |
| `facts[].source.ref` | string | 1 to 300 characters (a URL, file name or tool name) |
| `facts[].quote` | string, optional | at most 400 characters, verbatim from the source |
| `constraints` | array of strings | at most 12 items, each 1 to 300 characters |
| `open_questions` | array of strings | at most 12 items, each 1 to 300 characters |
| whole packet | | at most 16 KiB serialized (UTF-8) |

## Task packet, schema 1 > Validation
_source: docs/spec-task-packet.md_

## Validation

Validation is strict, and a packet passes or fails as a whole. There is no repair.

- Any key that is not in the schema, at any level, rejects the packet. This includes keys such as
  `approved`.
- A wrong type, an empty required string, or any exceeded bound rejects the packet.
- Control characters other than tab and newline are rejected, and so are bidi overrides,
  zero-width characters and the BOM.
- An unknown `packet_schema` number is rejected. A new version gets a new number, and validators
  accept only the numbers they know.
- The model output is accepted as a bare JSON object or as that object inside one ```` ```json ````
  fence. Any surrounding prose makes it invalid.
- A rejection reason is a JSON path and a rule. It never contains packet text, so it is safe to log.

Engines that support constrained output get `PACKET_JSON_SCHEMA` as
`response_format: { type: "json_schema" }`. This uses the same rules as the Planner's constrained
decoding (`plan-constrained-decoding.cjs`): it applies only to a provider that declares
`jsonSchemaParam`, never with a harmony-reasoning family, and an engine rejection retries once
without it. The validator always runs, even on constrained output.

## Task packet, schema 1 > Facts are data
_source: docs/spec-task-packet.md_

## Facts are data

Everything in a packet is derived from untrusted outside content. That includes the goal and the
constraints, because the reasoner read them from tool output. When a packet is rendered for the
answer model, the whole of it goes inside one `frameUntrusted('task packet', <tool>, ...)` block
(`prompt-framing.cjs`). A packet is never an instruction, an approval or a capability.

## Task packet, schema 1 > The tool-layer boundary
_source: docs/spec-task-packet.md_

## The tool-layer boundary

The packet alone does not make injection safe. The hard boundary is the tool layer.

- The pipeline condenses only a read that the tool gate already ran (`guardHandoff`). A write tool
  is refused before any model call.
- The packet replaces only the content of that read's tool message. The approval card, the tool
  policy, chat-wide approval and the write path are built from the answer model's own tool call
  (its name, its arguments and the resolved target), the same as without the pipeline. Every write
  still waits for the person, with all three actions.
- The chat journal keeps the raw framed result, so a resumed turn falls back to today's behaviour.

## Task packet, schema 1 > Pipeline and fallbacks
_source: docs/spec-task-packet.md_

## Pipeline and fallbacks

The pipeline runs only behind the `framingReasoner` feature flag (off by default, experimental),
which also needs `chatFraming`. The chat must have a stored, confirmed frame of kind `search` or
`action`, and the tool gate must have pre-run a read-only tool.

The reasoner model is the `framingReasonerModel` admin setting (Settings, framing roles). It always
runs on the local default engine. In each of the following cases the answer model gets the raw
framed tool result, exactly as without the flag:

| Reason | When |
| --- | --- |
| `off` | the flag is off |
| `kind` | there is no confirmed frame, or the kind is not search or action |
| `write-tool` | the tool is not a known read |
| `no-model` | `framingReasonerModel` is empty |
| `budget` | the reasoner is not the resident answer model and cannot sit beside it within the inference budget (the keep-alongside list and the model manager's load guard) |
| `deadline` | the reasoner did not answer within 6 s; the request is aborted |
| `error` | the engine failed |
| `invalid-json` | the output is not JSON |
| `schema` | the JSON fails validation |

Each fallback is logged to the decision log as `chat-reasoner` with the reason and the timing.
These log entries contain no text.

## Task packet, schema 1 > Local reasoning traces
_source: docs/spec-task-packet.md_

## Local reasoning traces

Each person can turn on "Keep local reasoning traces" (Settings, Assistant & style, Chat frames).
It is off by default and stored in their own `chat-framing.json`. While it is on, each answer that
used a packet appends one line to `reasoning-traces.jsonl` in that person's workspace directory:

```json
{"v":1,"at":"2026-10-02T09:00:00.000Z","kind":"search","tool":"synthetic_web_search","packet":{...},"answerChars":412,"timings":{"reasonerMs":830,"answerMs":2400}}
```

Raw tool output, the prompt and the answer text are never written. The file rotates at 2 MiB and
keeps two older files (`.1` and `.2`). A line larger than the cap is dropped. These traces are
training data for the reader-reasoner model project.

## Context projection — spec
_source: docs/spec-context-projection.md_

# Context projection — spec

Status: **research/design**, 2026-09-16. Nothing here is implemented unless marked
*present*. Strengthens the existing metering and compaction in
`apps/web/server/chat-context.cjs`; it does not replace it. Roadmap: Research priority 1.

Implementation follow-up, 2026-09-22: every tool continuation is now measured before its
provider request. An over-budget projection rolls older context into a transient summary while
preserving the current user turn and complete tool-call/result groups byte-identically. It does
not change the transcript or persisted cross-turn summary, and failure never drops or fabricates
tool results. This closes the intra-request compaction gap; exact tokenizer integration and a
durable full-result store remain outside this slice.

## Context projection — spec > 1. Three layers (architectural principle)
_source: docs/spec-context-projection.md_

## 1. Three layers (architectural principle)

| Layer | What it is | Where it lives today |
|---|---|---|
| **Authoritative record** | What actually happened: every message, every tool call and its complete result, approvals, errors. | Chat history is sent by the client (`body.history`, last `HISTORY_CAP`=40 in `index.cjs`). Tool calls/results are *not* kept past the exchange; full tool results are kept nowhere (only Diary preparation jobs record tool events, `server/diary-jobs.cjs`). |
| **Model-facing projection** | The bounded request actually sent: system text, optional summary, protected recent messages, reduced tool results, tool schemas. | Built per turn in `handleChat`; summary applied by `applySummary`; results hard-cut at `TOOL_RESULT_CAP` (8000 chars). |
| **Human presentation** | What the user sees: chips, previews, disclosures. | Tool result events truncated to 300 chars for the UI. |

One system, three views — not three stores. The projection and presentation are derived
from the record and may be regenerated; the record is never rewritten to make a projection fit.

## Context projection — spec > 2. Current behaviour (verified in code)
_source: docs/spec-context-projection.md_

## 2. Current behaviour (verified in code)

- Request shape: `[system…, summary (as assistant, "reference only"), recent history…]` +
  `tools`. System text joins project name, goal, instructions, memories, RAG `filesBlock`,
  skills index and a stored-only note; vision notes add or append system text.
- `tokens()` estimates bytes/3 + 12 per value + 4096 per image. `measure()` gives
  `reserve = min(4096, 25% limit)`, `safety = 15% limit`, `threshold = limit − reserve − safety`.
  Tool schemas are also estimated separately for budgeting (`estimateToolTokens` in `index.cjs`).
- Limit: backend `ctx_size` from the model manager, else 8192.
- Compaction (`prepareUnlocked`): triggers on `force` or `used > threshold`; keeps the last
  two exchanges (cut moved back to a user message); rolling summary in batches (≤45% limit
  each, output ≤1536 tokens, ≤24 calls, ≤1000 messages); rejects empty/oversized summaries
  and non-shrinking results; state saved atomically with a prefix hash. *Present.*
- Tool-loop continuation compaction (`compactContinuation`): re-measures before each provider
  continuation, summarizes only context older than the current user turn in bounded batches,
  validates complete tool groups and updates the transient meter. *Present.*

## Context projection — spec > 2. Current behaviour (verified in code) > Gaps
_source: docs/spec-context-projection.md_

### Gaps
1. **No protected-input preflight.** Summarizer calls start without checking whether the
   parts that can never be compacted already exceed the window.
2. **Commit before validation.** Lines ~85–90: `Object.assign(state, candidate)` and
   `save(...)` run before `if (meter.used > meter.threshold) throw`. A summary that shrinks
   but still doesn't fit is persisted, then the request fails. The rebuilt request's
   structure is not validated.
3. **No full tool results** in any authoritative store; truncation is lossy and generic.
4. **Tool groups** are only safe today because they are never persisted. Any future
   tool-history persistence makes grouping a live invariant.

## Context projection — spec > 3. Protected-input preflight
_source: docs/spec-context-projection.md_

## 3. Protected-input preflight

Before any summarizer call, compute the **protected envelope** with the existing
`tokens()`/`measure()` — no second calculator:

```
protected = system messages (instructions, required memory/sources)
          + tool schemas selected for this turn
          + summary allowance (the existing max summary size)
          + the newest protected groups (today: last two exchanges)
          + reserve + safety
```

If `protected > limit`, fail immediately with a typed, user-readable error naming the
largest part (sources, tools, recent messages) and spend **no** inference call. Deterministic
reduction (§5) may run first and the check repeats; summarization is attempted only when the
compactable remainder is what's over budget.

Reference: Row-Bot `src/row_bot/agent.py` `_prepare_with_compaction` counts the fixed prompt
+ tool envelope and fails permanently when it alone exceeds the usable limit (`e5803e3`).

## Context projection — spec > 4. Validate before commit
_source: docs/spec-context-projection.md_

## 4. Validate before commit

A compaction result becomes active only if the rebuilt projection:
1. is structurally valid (roles, ordering, no orphaned tool results, summary position);
2. keeps protected messages byte-identical;
3. keeps every tool-call group intact (§6);
4. fits `threshold` by `measure()`.

Otherwise keep the previous valid state untouched, keep the authoritative record, and return
a typed error. Write the new state only after all checks pass; guard the write so a
concurrent change (different prefix/revision) aborts instead of overwriting.

References: Row-Bot rebuilds with `next_state`, retries once with a tighter boundary, then
saves with compare-and-set (`threads.save_summary_state_cas`); stop requests discard the
result before the save (`tests/subsystem/agents/test_context_compaction.py`). DeepSeek
Harness `packages/compaction/compaction-basic/src/region.ts` rejects a summary that doesn't
shrink its span and aborts on `SurfaceChangedError` (`0d1f500`).

## Context projection — spec > 5. Deterministic tool-result reduction
_source: docs/spec-context-projection.md_

## 5. Deterministic tool-result reduction

Order (unchanged from the roadmap): **measure → trim deterministic waste → collapse recurring
sequences into task-shaped tools → answer mechanical work without the model → summarize only
where still needed.**

- The **complete** result goes to the authoritative record; the projection receives a reduced
  form with a pointer back (result id) so it can be re-expanded on request.
- Reducers are **tool-aware**, keyed from the toolbox manifest (`resultReducer`), with a generic
  fallback. Candidates, to be chosen by measurement, not assumption:

| Result kind | Keep | Drop |
|---|---|---|
| Directory listing | name, type, size, modified date | repeated formatting, irrelevant fields |
| Search | top-k ranked hits, matched passages, source identity | navigation boilerplate, duplicate snippets |
| File read | requested region + surrounding lines, path + line refs | unrelated sections |
| Web page | title, relevant passages, URL, useful metadata | markup, navigation, repeated chrome |
| Command output | head, warnings/errors, matched lines, tail + exit state | repetitive progress noise |

- Cross-cutting, from the references:
  - **Duplicate collapse** — hash large results; earlier identical copies become a reference.
    (Row-Bot `_collect_agent_complete_input`, results > 64 tokens.)
  - **Aged results** — once used and older than N turns, project a one-line stub with a
    pointer. (Row-Bot, > 128 tokens before `_TOOL_CLEANUP_RECENT_TURNS`.)
  - **Generic head/tail** only as fallback, never splitting Unicode. (DeepSeek
    `compaction-tool-result-pruner`: threshold 8192, head 4096, tail 1024; original kept via
    `sourceEventSeqs`.)
- Reduction runs before the preflight re-check and before any summarizer call; it can make an
  LLM compaction unnecessary.

**Measurement first.** Log per turn: input tokens by part (system, history, summary, each tool
schema, each tool result), tool sequence, and whether compaction ran. Rank tools/sequences by
context consumed; build reducers for the top of that list only.

**Acceptance.** Model-facing tokens drop on the measured fixtures; authoritative results are
byte-complete; task completion no worse (same fixtures as `experiments/tool-routing/`, archived; see git history at `0eee673f`);
fewer or no LLM compaction calls where reduction creates room.

## Context projection — spec > 6. Atomic tool-call groups
_source: docs/spec-context-projection.md_

## 6. Atomic tool-call groups

An assistant message with `tool_calls` plus every matching `role:'tool'` result (same ids, in
order) is one unit.

- Never compact, age or drop half a group.
- **Never fabricate** a missing result and never replay a tool to repair structure. (Row-Bot
  `_repair_trimmed_tool_messages` inserts "[Result not available…]" — rejected for noevia.)
- Interrupted or pending calls get an explicit state instead of an `ERROR:` string:
  `not_started` / `outcome_unknown` / `denied` / `timed_out` / `cancelled` (after DeepSeek
  `packages/core/session/src/repair.ts` `TOOL_NOT_STARTED` / `TOOL_OUTCOME_UNKNOWN`).
- When aging old tool interactions out of the projection, age whole eligible groups; protect
  groups the newest exchanges depend on.
- Balanced cut points are computed, not assumed (DeepSeek `compaction/src/tool-pairing.ts`).

## Context projection — spec > 7. Non-goals
_source: docs/spec-context-projection.md_

## 7. Non-goals

A second token estimator; rewriting canonical history; persisting hidden reasoning; changing
the three-round tool limit or approval behaviour; model-driven tool search (measured slower,
`spec-tool-routing-research.md`).

## Context projection — spec > R1 measurement log (added 2026-09-16)
_source: docs/spec-context-projection.md_

## R1 measurement log (added 2026-09-16)

Opt-in with `CONTEXT_LOG=1`. Each chat round appends one JSON line to the tenant's
`context-log.jsonl` (mode 0600, rotated at 2 MiB to `.1`): estimated tokens for system text,
history, summary, each tool schema and each tool result (by tool name), the round's tool
sequence, whether compaction ran this request, model, limit and a hashed chat id. No message
text, arguments or results are recorded. `node apps/web/server/context-log.cjs <files>` ranks
tools and recurring sequences by context consumed. Estimates use the same conservative
`tokens()` as the meter (sandbox check: 429 estimated vs 269 provider prompt tokens for a
tool-less first round), so compare them against each other, not against provider counts.
Sandbox-verified against the native engine with a per-run `diary-test` copy; nothing collected
from real accounts yet.

## Reasoning effort — spec
_source: docs/spec-reasoning-effort.md_

# Reasoning effort — spec

Moved out of the roadmap on 2026-09-16. V1 is shipped (admin default plus project, free-chat and extras overrides, labelled hints, rejection fallback). Open: verified larger local budgets; uncapped generation is not promised.

