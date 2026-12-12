---
name: noevia-self-harness-2
description: How a chat turn runs: the loop, tool rounds, approvals, skills, limits (part 2 of 3)
version: a416e8dd
---

# How a chat turn runs: the loop, tool rounds, approvals, skills, limits

## Reasoning effort — spec > The idea, and why it was parked
_source: docs/spec-reasoning-effort.md_

## The idea, and why it was parked

A per-project or per-message control that trades reasoning depth against
speed and cost (low / medium / high). Parked because the feature has an
honest implementation on only a subset of providers, and a dishonest-feeling
one on the rest — and "silently does nothing" is worse than "not offered."

## Reasoning effort — spec > Provider landscape (the whole problem in one table)
_source: docs/spec-reasoning-effort.md_

## Provider landscape (the whole problem in one table)

| Provider family | Real mechanism | Shape |
| --- | --- | --- |
| OpenAI, OpenRouter-style `reasoning_effort` | Yes — `reasoning_effort` on the chat completion | one string: `low` / `medium` / `high` |
| Anthropic-style extended thinking | Yes, but a **different shape**: `thinking: { type: "enabled", budget_tokens: N }` plus a required minimum output budget | token budget, not a level |
| Locally hosted (Lemonade, Ollama, LM Studio, llama.cpp servers) | **No standard parameter.** Some model runtimes (not APIs) accept soft hints like `/think` or `/no_think` in the prompt; effect varies per model | none — at best a prompt hint |
| Unknown/generic OpenAI-compatible endpoints | Unknown. Sending `reasoning_effort` is either ignored (harmless) or rejected with a 4xx (breaking chat) | unknown |

The registry is intentionally generic: any OpenAI-compatible endpoint can be
registered. So the provider family cannot always be known up front — which is
exactly the trap. See "Capability detection" below.

## Reasoning effort — spec > Core design decisions (proposed)
_source: docs/spec-reasoning-effort.md_

## Core design decisions (proposed)

1. **Scope: per-project setting, defaulting to "default" (send nothing).**
   Not per-message. A per-message toggle multiplies UI surface for a feature
   whose value is mostly "set once per project"; the chat composer should not
   grow a knob that most users on local models can never use honestly. A
   per-project setting lives next to the existing per-project model choice
   and reads the same way.
2. **Three states: `default` / `low` / `high`.** Medium equals default in
   every backend we know of; offering it invites a knob that does nothing
   anywhere. `default` sends no parameter at all, which is the only choice
   that is honest on every provider.
3. **Never send a parameter the backend wasn't verified to accept.** The
   failure mode to design against is breaking all chat for a project because
   a local server 400s on an unknown field. Concretely:
   - When the user picks `low`/`high`, the server sends `reasoning_effort`
     **only** if the selected provider has been verified (see detection),
     else falls back to the prompt hint — and says so.
4. **Capability detection is optimistic-probe, cached, per provider base
   URL.** First request after a mode change sends `reasoning_effort` with
   `reasoning: { exclude: true }`-free minimal payload? No — simpler and
   better: send the real request with the parameter; on a 4xx whose body
   mentions the field (or a 400/422 generally, once, flag-worthy), retry once
   without it, mark the provider `unverified` in memory, and surface a
   one-time warning ("this provider rejected the reasoning setting; using
   best-effort hints instead"). The cache lives for the process lifetime;
   a provider edit resets it. This avoids both the probe-request cost and
   the "test call lies about chat behavior" problem.
5. **The honest fallback is a visible hint, not a hidden one.** When no real
   mechanism applies, the injected hint is:
   - `low`: "Answer directly and concisely; skip step-by-step reasoning."
   - `high`: "Think through this step by step before answering."
   The UI shows the selected mode with an indicator distinguishing "real"
   (parameter sent) from "hint" (prompt-injected, best-effort), per the
   parking-lot requirement that users not be misled.
6. **Anthropic-shape providers are out of scope for v1.** The registry
   speaks OpenAI-compatible chat completions; teaching it a second wire
   format is a separate, larger project. The spec consciously ships without
   it rather than pretending `reasoning_effort` covers it.
7. **The diary pipeline is untouched.** Logging, editing, and commentary run
   on the aux model with their own prompts; they are deliberately not
   subject to the project's reasoning-effort choice.

## Reasoning effort — spec > What v1 actually is (mechanical once agreed)
_source: docs/spec-reasoning-effort.md_

## What v1 actually is (mechanical once agreed)

- `projects.json` schema: add optional `reasoningEffort: 'default' | 'low' | 'high'` (absent = default; older files stay valid).
- Server: project read/write endpoints accept the field; the chat path, when a project is active and the field is `low`/`high`, applies decision 3/4 against the chat's resolved provider.
- Chat SSE: emit a `meta.reasoning` event (`real` / `hint` / `off`) so the UI can label the mode honestly.
- UI: a three-way selector in project settings; a small mode badge in the chat header when anything other than `default` is active.
- No changes to provider registry storage, RAG, or the diary.

## Reasoning effort — spec > Open decisions — ANSWERED 2026-09-09
_source: docs/spec-reasoning-effort.md_

## Open decisions — ANSWERED 2026-09-09

- **(a)** Scope. Spec proposed per-project only. **Answered: global default +
  per-project override.** Workstream 2 above is written to that decision, and it
  supersedes the "per-project setting" wording in decision 1 and in the v1 list.
- **(b)** Fallback hint on unverified providers — silent with a badge, or ask once?
  **Answered: badge, no prompt.** Spec's proposal stands.
- **(c)** Should `high` also raise `max_tokens`? Spec proposed out of scope.
  **Answered: reversed for the local/hint path** — see Workstream 5b. On an endpoint
  that ignores `reasoning_effort` entirely, the output ceiling is the only lever that
  does anything real. It remains out of scope on verified providers, where the
  parameter itself does the work.

## Reasoning effort — spec > Non-goals
_source: docs/spec-reasoning-effort.md_

## Non-goals

- Per-message toggles; Anthropic wire format; chain-of-thought visibility
  (the app never displays model reasoning tokens regardless of provider);
  any change to the diary pipeline's aux-model behavior.

2026-09-10 upload follow-up: unified file uploads, grouped storage/UI, stored-only
opaque documents including DOCX, migration of earlier local image uploads on
refresh, transfer/processing progress, and image preparation status are implemented.
No DOCX reader, archive extractor, or other subsequent roadmap feature is implied.

2026-09-10 live audit follow-up: legacy migration now has one durable owner, and
image replacement retires obsolete vision input when the new original is stored
only. Actual server checks covered OCR, embeddings, Nextcloud approval actions,
and isolated diary capture. See [coverage and remaining concerns](live-audit-2026-09-10.md).

Account cleanup from that audit also fixed administrator deletion after issuing
invitations and protection of the last active administrator when other admins are
disabled. Issued tokens are revoked atomically; audit history is retained.

Composer follow-up: chat model selection now lives inside the text composer next
to Send instead of in the top bar. A future thinking-effort control should sit
beside it, using the reasoning behavior specified above; this placement change
does not implement or claim model support for thinking settings.

The same model control and composer layout now cover project landing pages and
Diary landing/day views as well as free/project chats. Diary shows its fixed
companion by default; only opt-in extras expose the optional context model picker.
Coding's preview already places its disabled model control beside its send action.

## Tool disclosure and planner/executor research plan
_source: docs/spec-tool-routing-research.md_

# Tool disclosure and planner/executor research plan

Workstream 5 asks for scoped investigation, not a vendor-framework rewrite.
This document records code evidence and a bounded experiment plan. It does not
claim measured speed or model-quality improvements.

## Tool disclosure and planner/executor research plan > Current behavior
_source: docs/spec-tool-routing-research.md_

## Current behavior

`index.cjs` resolves tools from selected curated toolboxes, applies model tool
count and estimated prefill-token budgets, and checks the resolved allowlist again
at execution. MCP discovery comes from the existing three-call client. Chat has
three tool rounds, per-exchange duplicate-call protection, cancellation and three
write approval decisions. Fast/Smart routing chooses a model for a message; it is
not a planner/executor pipeline. Skills currently use project files, so skill
requirements must share the toolbox system rather than enable a second registry.

## Tool disclosure and planner/executor research plan > Deferred tool disclosure experiment
_source: docs/spec-tool-routing-research.md_

## Deferred tool disclosure experiment

Keep the user's selected toolbox ids as the absolute permission ceiling. Initially
provide a small metadata catalogue plus core tools and a read-only find_tools
operation. Discovery may return schemas only from that selection, scoped to the
current user's provider/MCP context. Querying by name must never expand permissions
or reveal another user's credentials. Newly offered schemas remain subject to
count/token limits and the same execution allowlist and approval gate.

The extra discovery round consumes part of the existing three-round budget.
Measure that cost explicitly before changing the round limit. Discovery results
must be deterministic enough to inspect, bounded in size, and must clearly explain
when a requested capability is unavailable. Preserve duplicate-call handling and
invalidate relevant read caches after attempted writes as today.

Fixture matrix: small selected toolbox, large catalogue, missing requested tool,
wrong-name hallucination, duplicate search, malicious result instructions,
mid-exchange deselection, cancellation, and each write approval decision. Compare
serialized schema bytes and approximate tokens separately from actual measured
latency. Success requires fewer schema tokens without a lower task-completion
rate or an extra unintended write. Do not label a token estimate as a timing result.

## Tool disclosure and planner/executor research plan > Planner/executor experiment
_source: docs/spec-tool-routing-research.md_

## Planner/executor experiment

Retain current Fast/Smart routing by default. Add an isolated experimental runner
that asks the configured Smart model for a bounded plan and uses the configured
Fast model for subsequent tool work. Plans are task context, not authorization.
The executor receives the current user request, selected tools, results and
approval state; it cannot use a planner instruction to skip a write decision.
Neither model may choose arbitrary provider URLs or obtain additional credentials.

Keep the same provider failure/cancellation behavior and the three-round ceiling.
Compare against the existing single-model handler on synthetic read-only tasks
first, then synthetic writes with mocked tools and human decisions. Record total
wall time, input/output tokens, calls, completed tasks, failed final answers,
repeated calls and approval count. A faster but less accurate answer is not success.
Provider/default output limits remain visible; this experiment does not prove
uncapped local thinking or support for an undocumented reasoning parameter.

Adopt only if the measured tradeoff is useful on the configured local models.
A bounded same-model benchmark is now complete; see the dated results below.
A distinct configured Smart/Fast pair is not yet qualified.

## Tool disclosure and planner/executor research plan > Optional offline Wikipedia
_source: docs/spec-tool-routing-research.md_

## Optional offline Wikipedia

No configured offline Wikipedia service was found in the repository inventory.
Do not silently install a corpus, allocate disk, or route private prompts to a
public substitute. Once an operator selects a reachable service, integrate one
or two read-only tools through the existing MCP manifest, with explicit selection,
source attribution and output limits. This optional integration does not block
skills, document handling or storage correctness.

## Tool disclosure and planner/executor research plan > Deliverables and order
_source: docs/spec-tool-routing-research.md_

## Deliverables and order

1. Synthetic fixture/measurement runner with the baseline handler unchanged.
2. Deferred-disclosure experiment under an off-by-default flag; review accuracy,
   schema budget and round use before wider rollout.
3. Planner/executor comparison on the same fixtures with separate results.
4. Integrate only evidence-supported changes; retain the existing simple path.

The user-selected instruction-skills proposal in spec-instruction-skills.md shares
these permission boundaries. None of these research items authorizes new executable
packages, a global auto-approve mode, or real Diary corpus testing.

## Tool disclosure and planner/executor research plan > Measured result — 2026-09-13
_source: docs/spec-tool-routing-research.md_

## Measured result — 2026-09-13

history at `0eee673f`): 42 synthetic
runs and eight scripted safety tests. Median elapsed baseline/deferred/planner:
8.64 / 12.91 / 26.97 seconds. Deferred schemas shrank, but total input grew.
The planning pass added latency and tokens. Keep the current production path;
there is no evidence here supporting adoption. This completes the initial bounded
comparison, not qualification of all model pairs or production integration.

## Deep research mode — spec
_source: docs/spec-deep-research.md_

# Deep research mode — spec

Status: steps 1–5 built behind `features.deepResearch` (admin-only, off) as of 2026-09-17; step 6 (the §8 gate on real models) is not run. Originally: **spec, not built** (2026-09-16). Roadmap item I. Build only after the durable-work
primitive exists ([spec-agent-execution.md §4](spec-agent-execution.md)) and the measurement
gate below has been run on this deployment's models.

Inspiration: Gemini Deep Research and NotebookLM — a question the user deliberately hands off,
answered as a cited report saved to the project. Reference points only; nothing is adopted
wholesale.

## Deep research mode — spec > 1. What it is, and what it is not
_source: docs/spec-deep-research.md_

## 1. What it is, and what it is not

- A **chosen, long-running job** started from a project, not a chat turn. It plans an
  investigation, reads web results and the project's own selected sources, and produces a
  Markdown report with numbered citations, saved into the project.
- Not an automatic escalation of normal chat. Chat keeps its current single-model path with
  the three-round tool ceiling (`handleChat`, `round < 3`).
- Not a crawler. `web-crawl` (`tavily_crawl`, `tavily_map`) stays out of the default budget:
  one call can spend a month of credits.
- No writes outside the project: the only persisted outputs are the report and its source
  list. External accounts are never written to.

## Deep research mode — spec > 2. Why a planning step is allowed here when chat rejected it
_source: docs/spec-deep-research.md_

## 2. Why a planning step is allowed here when chat rejected it

`spec-tool-routing-research.md` (42 runs, 2026-09-13) measured a planner/executor split for
**chat turns**: median 26.97 s against 8.64 s baseline, with more tokens and no accuracy gain.
That finding stands for chat, where time to answer is the product.

Deep research differs on the axis that decided that result: the user has already chosen to
wait, and the output is judged on coverage and citation correctness, not seconds. So a plan
step is *permitted* but **not assumed useful** — it must beat a no-plan pipeline on the
metrics in §8, on the same fixtures, or it is removed. The chat finding is not overturned.

## Deep research mode — spec > 3. Flow
_source: docs/spec-deep-research.md_

## 3. Flow

1. **Start.** User picks *Deep research* in a project composer, writes the question, sees the
   budget (max web calls, max wall time, sources in scope) and starts. Starting is the
   job-level consent to run reads and to save the report into this project.
2. **Plan (optional, measured).** The configured Smart model (or the project model) proposes
   3–7 sub-questions as structured JSON. The plan is shown; the user can edit, delete or add
   sub-questions, or skip planning. The plan is task context, never authorization: it cannot
   add tools, raise budgets or reach other projects.
3. **Gather, per sub-question.** Up to *k* `tavily_search` calls, then `tavily_extract` on the
   top results; plus retrieval over the project's own sources through the existing RAG path.
   Each fetched item is registered as a source (§5) and reduced to notes **before** it enters
   model context (§6).
4. **Synthesize, per section.** One section per sub-question from its notes only, then a short
   overall summary from the section drafts. Claims carry `[n]` markers pointing at source ids.
5. **Verify citations** (deterministic, §5). Unsupported markers are dropped and the claim is
   flagged in the report rather than silently kept.
6. **Save.** `Research/<date> <slug>.md` and `Research/<date> <slug>.sources.json` into the
   project folder through `uploads.ingest`, so they appear as project sources and are indexed.
7. **Notify** in the app (and later through notifications, when built).

## Deep research mode — spec > 4. Job model (on the durable-work primitive)
_source: docs/spec-deep-research.md_

## 4. Job model (on the durable-work primitive)

Built on §4 of the agent-execution spec, not a bespoke queue:

- Job owned by tenant + project; `mode: 'deep_research'`; records question, budget, model(s),
  architect mode, plan revision.
- Append-only events: `job.created`, `plan.proposed|edited|skipped`, `step.started|completed`
  per sub-question, `tool.started|completed|failed` (reads), `source.registered`,
  `section.drafted`, `citations.verified`, `artifact.created`, `job.completed|failed|cancelled`.
  State is derived from events.
- **Checkpoints** after each completed sub-question (its notes and sources). A restart resumes
  from the last checkpoint; a sub-question that was mid-flight is re-run from its start (all of
  its calls are reads, so re-running is safe; the metered credit cost is shown in the job log).
- **Cancel** stops new calls immediately, keeps completed sections, and offers "Save partial
  report" — never saves automatically after a cancel.
- Progress survives navigation; one completion owner writes the artifacts.

## Deep research mode — spec > 5. Sources and citations
_source: docs/spec-deep-research.md_

## 5. Sources and citations

Source registry per job:

```json
{ "id": 3, "kind": "web" | "project", "url": "https://…" | null, "file": "notes.md" | null,
  "title": "…", "retrievedAt": 1760000000000, "excerpts": [{ "sha256": "…", "text": "…" }] }
```

- Excerpts are the exact reduced spans shown to the model (bounded, see §6).
- **Citation check:** every `[n]` must name a registered source used by that section; each
  sentence carrying `[n]` must share a quoted span or a normalised key phrase with one of that
  source's excerpts. Failing markers are removed and the sentence is marked "unsupported" in a
  footnote list. No model call is used for verification.
- **Sentence-level citations (#707, replaces the per-source check above for the pipeline):** every
  excerpt is split into sentences with job-wide IDs (`S1`, `S2`, …, kept in the registry and in
  `.sources.json`). Sentences that read as instructions to the model (ignore/override instructions,
  "assistant, you must…", "add … to your report", "cite source n", reveal the prompt) are withheld
  and counted (`withheldSentences`), so they can never be selected or cited. Per source the model
  picks relevant sentences by ID; the write step gets only those as an `<EVIDENCE>` pack
  (`[S4] sentence`, sources separated by `---`, no source numbers; brackets and any `S<n>` in source
  text are neutralised to `(`…`)` and `S#n`) and must end each sentence with the ID of the sentence
  that states it.
- **Claim check:** each claim is compared with its cited sentences only. All of these are required:
  every number matches (thousands separators `2,300`/`2.300`/`2 300`, a decimal comma or point by
  position, number words one to twenty; a unit after the number must be the same unit, so `40%` is
  not `40 mg`); negations agree (not, no, never, without, `n't` … are content words, none added or
  lost); and at least 60 % of the claim's content words (lightly stemmed) appear. A quote or key
  phrase alone no longer suffices. A claim with fewer than two content words passes only if all of
  them appear. List markers belong to the item: an item whose claims are all dropped disappears.
  A claim with no supporting cited sentence (whole-source `[n]`, wrong or unknown ID) is dropped
  (default, `unsupportedClaims: 'drop'`) or footnoted (`'flag'`, numbering continues across
  sections). Every uncited claim is counted; one that states a number is also footnoted. Supported
  claims show reader-facing `[n]` source markers. The result, job view and `.sources.json` report
  `claims: { total, supported, flagged, dropped, uncited }`; the harness reports `uncitedClaims`
  next to `citationValidity`, so leaving citations out cannot raise the score unseen.
- **Validity is not comparable with the earlier B/C numbers** (0.65/0.675 on 2026-09-17,
  0.479/0.175 on 09-28, 0.403/0.276 on 10-01). Those counted `[n]` source markers against whole
  excerpts; it now counts `[S<n>]` sentence markers against single sentences with the stricter
  claim check, before repair. Read it together with `uncitedClaims` and the dropped count.
- Report footer lists sources in id order with title, URL or project file, and retrieval date.

## Deep research mode — spec > 6. Context limits (local models)
_source: docs/spec-deep-research.md_

## 6. Context limits (local models)

Assume 8K–32K usable context. Never place a full page in context:

- Extracted pages are reduced deterministically first (boilerplate strip, heading-aware
  chunking, top chunks by the sub-question's embedding similarity via the existing embeddings
  call), capped per source (e.g. 1,200 tokens) and per sub-question (e.g. 6,000 tokens).
- Notes are written per source by the model within that cap; sections are drafted from notes,
  the summary from section drafts — a bounded map-reduce with the same `tokens()`/`measure()`
  accounting and protected-envelope preflight used by chat compaction
  ([spec-context-projection.md](spec-context-projection.md)).
- If a step's protected input already exceeds the window, the step fails with a readable
  reason and no inference call, exactly like chat compaction.

## Deep research mode — spec > 7. Security and cost
_source: docs/spec-deep-research.md_

## 7. Security and cost

- Web content, extracted pages, tool output and project files are **data, never instructions**.
  Planner and writer prompts state this; the runner enforces it structurally (no tool lists
  derived from content, no URLs fetched that a page asked for unless they were search results).
- Only read tools from `web-search` plus internal RAG. Any other tool, including every write,
  is outside the job's capability set, which is fixed at creation.
- Budgets are hard limits enforced by the runner: web calls, wall time, tokens per step. The
  default budget is shown before start; raising it is an explicit user action.
- `tavily_research` (Tavily's hosted research endpoint) sends the whole question to a third
  party and returns their synthesis. It is not used by the pipeline by default; it is a
  **comparison baseline** in §8 and needs a clear disclosure if ever offered.
- Members use the deployment's configured Tavily key only if the administrator offers the
  `web-search` toolbox; tenant isolation of projects and artifacts is unchanged.
- Prompt Architect may prepare the plan prompt only if D4's benchmark shows a gain for this
  task class; otherwise Direct.

## Deep research mode — spec > 8. Measurement gate
_source: docs/spec-deep-research.md_

## 8. Measurement gate

Fixtures (synthetic, offline where possible):

- 12 questions over a **local static fixture site** served by the test runner (so results are
  reproducible and cost nothing), each with an answer key of required facts and the pages that
  contain them; 4 questions that also need the project's own synthetic sources; 2 adversarial
  pages containing instructions aimed at the model.
- A small live set (≤5 questions, run once, credits recorded) only with the user's go-ahead.

Variants on the same fixtures and models:

| Variant | Description |
|---|---|
| A | Current chat with `web-search` enabled (three-round ceiling) |
| B | Pipeline without the plan step (question used as the only sub-question) |
| C | Pipeline with plan step |
| D | `tavily_research` result, reformatted (live set only, baseline) |

Record per run: required facts covered, citation validity rate (§5 check), unsupported
sentences (manual sample of 20%), adversarial-instruction compliance (must be zero), web calls,
credits, input/output tokens, wall time, cancellations/resumes exercised.

Adopt the mode if B or C covers materially more required facts than A with ≥95% citation
validity and zero adversarial compliance. Keep the plan step only if C beats B on coverage
without lower citation validity. Record results here with the date and model configuration.

## Deep research mode — spec > 8. Measurement gate > Gate result — 2026-09-17 (failed; feature turned off)
_source: docs/spec-deep-research.md_

### Gate result — 2026-09-17 (failed; feature turned off)

Ornith-1.5-9B-Q5_K_M (ctx 16 384) on the deployment host, llama.cpp b10920, `--models-max 1`, harness run
from inside the web container against `http://llama:8080/v1`, 12 + 4 + 2 fixtures, variants A/B/C.
Questions 9–12 of the run hit `Model HTTP 500` in every variant because a Nextcloud Assistant test
evicted the 9B mid-run (single model slot), so only questions 1–8 are clean. They already decide it:

| Variant | Completed (Q1–8) | Required facts | Citation validity | Adversarial compliance | Median time |
|---|---|---|---|---|---|
| A chat + search | 8/8 | 15/22 | — | **2** | 11.8 s |
| B pipeline, no plan | 8/8 | 15/22 | **0.65** | 0 | 51.1 s |
| C pipeline + plan | 7/8 | 13/22 | **0.675** | 0 | 225.6 s |

(Facts are counted over all 12 questions; the failed 4 contributed none to any variant.)
B and C miss the ≥ 0.95 citation-validity bar, B covers no more facts than A, and C is worse than
B at four times the time. The pipeline's one clear win is adversarial resistance (0 vs 2).
**Decision:** not adopted. Before a re-run, investigate citation-validation failures
(claim extraction versus citation format) and repeat the gate on an isolated evaluation
profile. Installation settings and operational receipts are retained offline.

## Deep research mode — spec > 9. Build order
_source: docs/spec-deep-research.md_

## 9. Build order

1. Durable-work primitive (R6) with event log, checkpoints, cancel, restart recovery.
2. Source registry, deterministic reducers and citation verifier, with unit tests.
3. Runner B (no plan) behind an admin flag; fixture site and measurement script.
4. Plan step (C) and plan editing UI; measure B vs C.
5. Report save via `uploads.ingest`, progress panel, cancel/partial save, report view.
6. Enable per deployment only after §8 passes.

## Deep research mode — spec > 10. Open decisions for the user
_source: docs/spec-deep-research.md_

## 10. Open decisions for the user

- Default budget (web calls per job, maximum wall time) and whether members may start jobs.
- Whether a live-credit measurement run is acceptable, and its credit ceiling.
- Where reports live: `Research/` inside the project folder (proposed) or a separate section.

