---
name: noevia-self-brain-memory-1
description: Brain and memory: pages, memory settings, Diary rules, what may leave the box (part 1 of 2)
version: 7322cbc1
---

# Brain and memory: pages, memory settings, Diary rules, what may leave the box

## Chat brain, schema 1
_source: docs/spec-chat-brain.md_

# Chat brain, schema 1

> **Removed (noevia#3488).** The per-chat brain, its builder, the chat reader of linked brains and the
> `POST /internal/chat-mirror/brain` executor were removed once the Logseq chat graph
> (`NOEVIA_RUST_CHAT_GRAPH`, noevia-rs `chat-graph-writer`) replaced them. This page stays as history.
> The `brainContext` feature switch (a row of the locked feature catalog) and the stored `brainContextChars`
> framing setting are kept but do nothing; the chat vault mirror still writes `brain_schema: 0` in its notes'
> frontmatter.

A chat brain is a small, structured note about one chat: what it was about, what was decided, what
was established, what is still open and who or what came up. It is a framework interface, versioned
like the [task packet](spec-task-packet.md). Any model that emits this JSON can fill the reasoner
role, including a future in-house model. The code is in `apps/web/server/chat-brain.cjs` (issue
#742).

## Chat brain, schema 1 > Shape
_source: docs/spec-chat-brain.md_

## Shape

```json
{
  "brain_schema": 1,
  "summary": "Planning a synthetic garden shed. The user settled on timber and a spring build.",
  "decisions": ["Use untreated timber", "Build in spring"],
  "facts": ["The plot is 3 by 4 metres"],
  "open_questions": ["Is a permit needed?"],
  "entities": ["Garden shed", "Synthetic Hardware Store"]
}
```

| Field | Type | Bounds |
| --- | --- | --- |
| `brain_schema` | integer | exactly `1` |
| `summary` | string | 1 to 600 characters after trimming |
| `decisions` | array of strings | at most 12 items, each 1 to 300 characters, one line |
| `facts` | array of strings | at most 16 items, each 1 to 300 characters, one line |
| `open_questions` | array of strings | at most 12 items, each 1 to 300 characters, one line |
| `entities` | array of strings | at most 24 items, each 1 to 80 characters, one line |
| whole brain | | at most 12 KiB serialized (UTF-8) |

All six keys are required; an empty list is `[]`.

## Chat brain, schema 1 > Validation
_source: docs/spec-chat-brain.md_

## Validation

The task packet's rules, unchanged in spirit:

- Strict, all or nothing, no repair. An unknown key, a wrong type, an empty string, a line break in
  a list item or any exceeded bound rejects the brain; the previous brain (or none) stays.
- Control characters other than tab and newline, bidi overrides, zero-width characters and the BOM
  are rejected.
- An unknown `brain_schema` number is rejected. A richer brain gets a new number; validators accept
  only the numbers they know, and a note written with an older number stays readable as it is.
- The model output is accepted as a bare JSON object or that object inside one ```` ```json ````
  fence. Rejection reasons are a JSON path and a rule, never brain text, so they are safe to log.
- Engines with constrained output get `BRAIN_JSON_SCHEMA` through the same request path as the task
  packet (`createEngineCompletion`); the validator always runs.

## Chat brain, schema 1 > Generation
_source: docs/spec-chat-brain.md_

## Generation

- Behind the `framingReasoner` flag (which needs `chatFraming`) AND the user's own "Mirror chats to
  Diary" opt-in. Off by default.
- Runs when a chat goes idle: every change to a chat (the same requests that nudge the mirror)
  restarts a per-chat timer of three minutes. Builds run one at a time across all users, never on
  the request path. A brain that already matches the chat's `updatedAt` is not rebuilt.
- The reasoner model is the `framingReasonerModel` admin setting, on the local default engine.
  Empty means skip. The budget gate is #740's `admitReasoner`: the reasoner runs only when it is
  the model already loaded, or it is on the keep-alongside list and the model manager says it fits.
  It never swaps the answer model out.
- The transcript (the conversation export's Markdown, reasoning left out, start and end kept when
  long) is untrusted and reaches the reasoner inside `frameUntrusted('chat transcript', ...)`.
- Fallbacks, each leaving the previous brain in place: flag off, empty chat, no model, budget,
  deadline (30 s), engine error, invalid JSON, schema failure. Deadline, error, budget and invalid
  output are retried once after 15 minutes.
- Storage: one JSON file per chat in the user's own workspace directory,
  `chat-brains/<sha256(chat id)>.json`, holding `{ chatId, sourceUpdatedAt, builtAt, brain }`
  (at most 32 KiB). A record whose chat id does not match or whose brain fails validation reads as
  none. A tombstoned chat loses its brain, also when it is deleted while its brain is being built (#811).

## Chat brain, schema 1 > In the vault note
_source: docs/spec-chat-brain.md_

## In the vault note

When a chat has a brain, its mirrored note (`chat-vault-mirror.cjs`) gets `brain_schema: 1` in the
frontmatter and these sections right after it, followed by a rule and the transcript as before:

```markdown
---
noevia_id: "c-shed"
...
brain_schema: 1
---
## Summary

Planning a synthetic garden shed. The user settled on timber and a spring build.

## Decisions

- Use untreated timber
- Build in spring

## Facts

- The plot is 3 by 4 metres

## Open questions

- Is a permit needed?

## Entities

- Garden shed
- Synthetic Hardware Store

---

# Garden shed
...
```

The five sections are always present and in this order; an empty one reads `_None._`. Angle
brackets and ampersands are escaped and whitespace is collapsed, so model text cannot open HTML,
a heading or a frontmatter fence. Without a brain the note is exactly as before (`brain_schema: 0`).

## Chat brain, schema 1 > Retrieval
_source: docs/spec-chat-brain.md_

## Retrieval

Behind the `brainContext` flag (off by default; also needs `chatFraming`). For a chat with a
stored, confirmed frame whose `links[]` name other chats, the system prompt gets those chats'
summaries:

- at most 3 brains, in link order; only chats in the signed-in user's own lists, read from the
  user's own workspace;
- each summary in its own `frameUntrusted('chat brain', <title>, ...)` block, under one plain line
  that says they are background;
- the whole block at most `brainContextChars` characters (admin setting in
  `/api/admin/framing-settings`, default 2000, 0 to 200000; 0 turns it into a no-op). Summaries are
  clipped to fit; a brain that cannot get at least a few words in is left out.
- only for the local default engine: a brain may summarise a chat that read the Diary, so the block
  is dropped when the answer goes to any other provider, an external one or a routing-modes cloud
  route, and the routing-modes sensitivity check never reads it (#815).

With the flag off, no confirmed frame, no links or no stored brains, the model request is byte for
byte what it was before.

## Chat brain, schema 1 > Upgrading
_source: docs/spec-chat-brain.md_

## Upgrading

Everything that depends on hardware is a setting: the reasoner model, the keep-alongside list and
budget (model manager), and `brainContextChars`. A larger machine raises them; nothing names a model
or a memory size. A richer brain is `brain_schema: 2` with its own validator; schema 1 notes stay
valid.

## The diary
_source: docs/diary.md_

# The diary

Merged from `diary-master-prompt.md` (requirements) and `diary-workspace.md`
(as-built). Planned changes — zero-state landing, folder scaffolding, first-entry
navigation — are in `roadmap.md` Workstream 4, not here.

**Do not send prompts to the live diary. It is the user's real private journal.**

---

## The diary > Part 1 — Requirements
_source: docs/diary.md_

## Part 1 — Requirements

The clarified requirements are the source of truth. Preserve existing chat,
authentication, tenant isolation, and diary integrity behaviour.

## The diary > Part 1 — Requirements > Diary experience
_source: docs/diary.md_

### Diary experience

- Diary opens to an inviting landing page in the existing light/dark style. A
  greeting and prominent composer are the main focus.
- No separate Today card. Resolve the user's computer date, time and timezone **at
  submission**, including after midnight.
- Month navigation sits below the composer. Opening a month shows a calendar, marks
  days with entries, and lets users open individual dates — including empty past
  dates.
- A selected date displays only that day's entries. Its composer clearly identifies
  the date being appended to. **Merely browsing never mutates diary data.** Return
  home to write to today.
- Replies and thoughtful questions belong inside diary conversations. **No separate
  Insights feature** — it was built, then removed.

## The diary > Part 1 — Requirements > Context and Markdown
_source: docs/diary.md_

### Context and Markdown

- A right-hand panel exposes memory/context files and the active storage location.
- Clicking a Markdown file opens an accessible modal viewer/editor with preview,
  explicit Save, Cancel, unsaved-change protection, and visible errors.
- Edits are scoped to the signed-in user's corpus, size-limited, and protected
  against concurrent overwrites. Updated memory/context must reach subsequent
  responses.

## The diary > Part 1 — Requirements > Storage wizard
_source: docs/diary.md_

### Storage wizard

- Edit location opens a modal wizard offering a folder on the computer running the
  browser, or an online backend: Nextcloud, WebDAV, S3-compatible.
- SMB shares use the folder picker **after the user mounts the share**. Do not
  pretend the browser can connect to arbitrary `smb://` URLs.
- Browser folder permission is granted through the native picker. Detect
  unsupported browsers and explain the alternatives.
- A local folder is a **temporary session override**. Never replace the saved online
  connection, never persist a directory handle. Reopening resumes the saved
  connection.
- A configurable "Also sync to [saved connection]" toggle, enabled by default,
  syncing as changes happen — not only on close. Disabled means local-only.
- Local files may be sent to the inference service to answer questions, but
  local-only mode must not write them to the saved online corpus. Explain this
  distinction in the picker.
- Surface pending and failed sync with retry. Never overwrite divergent changes
  silently. Preserve the local copy when remote sync fails. **Do not rely on unload
  callbacks for persistence.**

---

## The diary > Part 2 — As built > Landing, calendar, and dates
_source: docs/diary.md_

### Landing, calendar, and dates

Diary opens to a writing landing page. Month cards lead to calendars; selecting a
day opens only that day's content. Sending from home uses the browser's local
date/time at submission; sending from a selected day appends to that date. Browsing
writes nothing.

The diary container's `TZ` controls every server-side date/time fallback when a
client omits its entry stamp. Set an IANA timezone in the deployment `.env` (the
compose examples default to `America/New_York`), then recreate the diary container
to load the changed environment; restarting alone retains the old value. Named
zones account for daylight saving automatically. This fallback is shared across
tenants; browser-supplied dates/times still take precedence. Journal event
timestamps remain UTC.

Setup's preferences step detects the browser timezone and lets the user confirm
or edit it, producing the `TZ=...` setting for the administrator to apply. The
wizard does not modify Compose or claim to apply a container environment change.

## The diary > Part 2 — As built > Entry format
_source: docs/diary.md_

### Entry format

Structure is generated **mechanically by code, never by the LLM** — this is the
core division of labour and should stay that way:

```
## Saturday, August 30, 2026
### 14:32 — Topic
**Me:** …
**Assistant:** …
<!-- xid:UUID -->
```

Default layout is `daily`: `Entries/YYYY/<MonthName>/<MonthName> D, YYYY.md`.
Legacy monthly layout is `{year}-{month02}.md`. Writes go journal →
`apply_pending()` → `_guarded_write()` with an ETag create/modify loop (5 attempts).

Standing sections live in `INDEX.md` and are **disabled by default**
(`DIARY_INDEX_ENABLED=false`), so `update_standing_sections()` is a no-op on a fresh
install.

## The diary > Part 2 — As built > Memory and context panel
_source: docs/diary.md_

### Memory and context panel

Browses the configured diary folder. Markdown files open in a modal viewer/editor
with explicit Save. `MEMORY.md`, `context.md`, `instructions.md`, and up to eight
files in `memory/` or `context/` are included as bounded reference material in
subsequent conversations. Existing entry files can also be opened and edited here.
Rendered Markdown supports headings, bold, inline code, lists, quotes, fences and
tables; raw HTML is escaped.

> `AI Memory/` and `Raw Sources/` are named in `services/diary/README.md` but are
> created and surfaced by **nothing**. They are an unimplemented convention —
> `roadmap.md` Workstream 4a proposes scaffolding them.

## The diary > Part 2 — As built > Temporary folder sessions
_source: docs/diary.md_

### Temporary folder sessions

Storage location → Edit → Folder on this computer. The native picker grants
read/write access. Mounted SMB shares can be selected; there is no direct `smb://`
connection. Browsers without the writable folder API get an explanation and can use
online storage. ([Chrome docs](https://developer.chrome.com/docs/capabilities/web-apis/file-system-access))

Directory handles are **not persisted**. A reload or new window returns to the saved
connection; switching between app tabs within the same page keeps the local session.
Only Markdown is scanned — 500 files, 512 KiB per file, 12 MiB total, 10 folder
levels.

Local conversations send the selected Markdown snapshot to the configured inference
service. Local-only processing uses an in-memory backend and SQLite connections
without saving the snapshot to the server or online corpus. Historical local
reference uses bounded keyword-selected excerpts rather than a persistent semantic
index. The normal logging pipeline still decides what gets logged.

## The diary > Part 2 — As built > Sync
_source: docs/diary.md_

### Sync

"Also sync to [saved connection]" is on by default and toggleable. It applies to
changes made while enabled — **not** a bulk upload of existing local files. Writes
save locally first; sync then conditionally updates the same relative path remotely.
A remote file already matching the result makes retry idempotent. Divergent files
are never silently overwritten; pending sync stays visible with a Retry action.
Unsynced local copies remain on the user's computer. There is no background sync
after the window closes and no dependence on unload handlers. The close warning is
best effort — the browser or OS may end a session without allowing it.

## The diary > Part 2 — As built > The service
_source: docs/diary.md_

### The service

FastAPI sidecar, multi-tenant by `X-Cowork-User-ID` (UUID) plus an optional base64
`X-Cowork-Storage` blob. Per-tenant SQLite index at `data/users/<uuid>/index.db`.
**Never expose it directly** — it trusts a single shared `DIARY_AUTH_TOKEN`.

Web proxy routes (`index.cjs`) are all gated on `diaryEnabled(user.id)` and 404 when
off: `/api/diary/files`, `/file`, `/local-exchange`, `/source`, `/today`, `/history`,
`/external-sources` (**admin-only**), `/external-sources/import`, `/entries/edit`.
Diary chat is not a diary route — it is `spaceId === 'diary'` inside the chat
stream, emitting `{type:'diary', decision, xid}`.

Prompts live in `services/diary/config/prompts/`: `system.md` (companion persona,
four-layer context contract, the logging marker line) and `logging.md` (a
`skip_classifier` LOG/SKIP template, a third-person `summarizer`, and others),
consumed by `pipeline.py::_aux_call` and `context.py::_system_prompt`.

## The diary > Part 2 — As built > Safety and validation
_source: docs/diary.md_

### Safety and validation

All remote file operations use authenticated tenant-scoped proxy routes, CSRF
checks, relative-path validation, size limits, and conditional storage writes. Local
snapshots get a bounded 16 MiB proxy allowance; other requests keep the 1 MiB cap.
The local inference endpoint shares the chat rate limiter. Edits invalidate
retrieval before writing and reindex after acknowledgment.

Regression tests cover leap years, split-day views, date/time offsets, past-date
logging, tenant-relative paths, stale-file conflicts, local-only isolation, local
folder scans and writes, sync failures, and idempotent retries. Browser checks
exercise calendar/day navigation, Markdown save and reopen, the storage wizard,
light/dark layouts and phone widths **using synthetic data**. Native folder
selection needs a user permission dialog, so the automated check verifies only that
it opens; file API behaviour is tested with in-memory handles. Real personal diary
data is not modified during verification.

## App-owned Diary with delayed WebDAV backup
_source: docs/spec-managed-diary.md_

# App-owned Diary with delayed WebDAV backup

Deployed as `55b2767` on 2026-09-14 after explicit user authorization. No real
Diary imported; existing users retain their original backend until verified import.
This replaces the proposed dedicated SMB working corpus as the current direction.
All original corpora remain in place. See deployment.md for rollout evidence.

## App-owned Diary with delayed WebDAV backup > Behavior
_source: docs/spec-managed-diary.md_

## Behavior

A fresh account with no existing Diary index, local corpus, dedicated mapping, or
saved remote connection starts with app storage. Saved Markdown and binary corpus
bytes live in a tenant-local SQLite database. Capture, the guarded Markdown
editor, and the scoped Diary API use that same primary. The browser folder mode
remains an explicitly selected advanced workflow.

WebDAV/Nextcloud is a delayed backup destination. Each save commits both bytes and
an updated backup deadline in one SQLite transaction (`synchronous=FULL`). After
three quiet seconds, a server worker checks eligible accounts every three seconds;
network and queue time can add delay. No browser or model call is required. Saves
continue during backup network I/O. A snapshot acknowledges only its own generation,
so edits made during upload remain pending for the next snapshot.

The UI separates saved app changes from pending/complete/failed backups and shows
the last successful backup time. These labels do not claim an unsaved editor or
composer draft has been saved. Failed uploads retain app data and retry after 5,
10, 20, 40, 80, 160, then 300 seconds. Progress and retry state survive restarts.
A rejected backup origin blocks outgoing requests but leaves an already-active
app Diary available. Legacy remote storage still fails closed.

## App-owned Diary with delayed WebDAV backup > Storage and access boundaries
_source: docs/spec-managed-diary.md_

## Storage and access boundaries

Under the existing persistent Diary DB parent:

- `users/<UUID>/managed-diary.db`: primary corpus, settings, generations and backup
  progress. This is irreplaceable state, not a disposable search index.
- `managed-diary.active`: fsynced tenant activation marker. A missing database,
  wrong identity, or interrupted activation fails closed. Never delete the marker
  to dismiss an error or let the service create a replacement empty Diary.
- `managed-index.db`: separate retrieval cache and write journal. Keep it in full
  application backups, particularly while writes are pending.
- `managed-diary.lock` / `managed-backup.lock`: process-shared cutover/worker locks.

The existing persistent DB-parent mount must be writable and reliably backed up.
Do not put SQLite on a network/SMB filesystem or treat only the old loose corpus
folder as sufficient state. Whole-app cold backups must include the full Diary
state directory, web account database and encryption key. For online snapshots,
use SQLite's backup API; do not copy a live database file in isolation.

Credentials remain in the existing encrypted account store. The shared account
storage connection also serves Projects; the Diary connection picker explicitly
says so. S3 remains a legacy corpus/Projects option, but is not a managed Diary
backup destination. The worker obeys Diary opt-in, tenant scoping and approved
outbound-origin rules. Sidecar routes retain the existing shared-token/internal
network trust model; do not expose the sidecar publicly. Tool approval actions
(Allow once, Decline, Allow for this chat) are unchanged.

## App-owned Diary with delayed WebDAV backup > Immutable backup layout
_source: docs/spec-managed-diary.md_

## Immutable backup layout

Relative to the WebDAV base URL:

```
<corpusRoot>/noevia-backups/<tenant UUID>/
  objects/<SHA-256>/<original basename>
  manifests/<SHA-256 of manifest JSON>.json
```

Objects and manifests are create-only and read back for byte verification. A
manifest is published only after every referenced object verifies. It records the
format, tenant, generation, saved timestamp, corpus layout settings, explicit
empty folders, and each file's relative path, checksum and object location.
No existing remote Diary file is overwritten or deleted. Remote edits never flow
back into the app automatically. A conflicting immutable object causes a visible
backup failure; both the remote bytes and app bytes are preserved.

This release has no retention deletion policy. Backup history grows indefinitely;
monitor destination capacity. Identical content objects are reused, but each
changed generation rechecks the complete snapshot. Large corpora or slow WebDAV
servers may take longer than the debounce interval. Completed generations are not
periodically re-audited until another change requires a backup. This is backup,
not two-way sync or a replacement for independent whole-server disaster recovery.

## App-owned Diary with delayed WebDAV backup > Safe import
_source: docs/spec-managed-diary.md_

## Safe import

Existing local, dedicated-volume, WebDAV and S3 corpora stay on their original
backend until the user chooses **Preview import into noevia**, reviews the files,
then chooses **Copy verified files & use app storage**. Close other Diary sessions
and pause external editors before committing an import.

The preview fingerprints file bytes and directory names. Commit reads the source
again, compares the approved fingerprint, then takes a second matching snapshot.
The source is never changed. The app activates the complete copy transactionally,
preserving layout settings and empty directories. A process-shared reentrant lock
and the legacy write guard stop queued old writers from writing after cutover.
Pending journal writes must be drained before import. In-flight capture that reaches
the retired backend after cutover fails instead of silently saving to it; review
its existing recovery record before retrying.

Limits: 5,000 files, approximately 5,000 visited directories, 64 MiB per file and
256 MiB total. Local, WebDAV and S3 import reads enforce byte budgets while reading.
Malformed, duplicated or escaping listings and changed snapshots are refused.
Top-level `noevia-backups` history is excluded. Empty sources are rejected so a
wrong or missing remote folder cannot be mistaken for an intentional blank Diary.
An account that saved a remote connection before its first Diary request therefore
stays on the conservative legacy/import path; no automatic empty-remote cutover.

After activation, changing general storage cannot replace the app corpus. Existing
original files, dedicated mappings and historical journals are retained. Do not
switch back to the originals after new app saves without an explicit reconciled
export: they are now a historical copy.

## App-owned Diary with delayed WebDAV backup > Restore procedure
_source: docs/spec-managed-diary.md_

## Restore procedure

For full service recovery, use the existing cold-state archive procedure. The
synthetic whole-stack check covers login, encrypted provider credentials, Diary
content, continued capture and guarded edits after that restore.

For a portable corpus restore from WebDAV:

1. Download the `noevia-backups` tree, retaining its path relative to the WebDAV
   base (including `corpusRoot`). Select a complete manifest by its `savedAt` and
   generation for the intended tenant; filenames themselves are content hashes.
2. From `services/diary`, use the service's Python environment:

   ```sh
   .venv/bin/python -m agent.backup_restore /path/to/downloaded-webdav-tree /path/to/manifest-hash.json /path/to/new-restored-directory
   ```

3. The command checks the manifest filename hash, format, tenant object scope,
   paths, namespace and every file checksum before creating the destination.
   Existing destinations are refused. It restores Markdown, binary bytes and empty
   folders, and reports the corpus layout settings. It neither chooses a latest
   manifest nor replaces a live database. Restore is bounded to 50,000 files/1 GiB.
4. Inspect that new directory and preserve the report/settings. A live replacement
   is a separate operator recovery: stop writes, preserve the failed state, prepare
   an isolated tenant with matching layout settings, perform the verified import,
   and validate before a deliberate switch. Never remove the activation marker on
   a running service or merge a restored tree into live state blindly.

The portable backup contains the corpus and layout, not account credentials, model
configuration, conversation recovery records, or pending journal operations.

## App-owned Diary with delayed WebDAV backup > Validation
_source: docs/spec-managed-diary.md_

## Validation

Verified locally: 405 web tests; full Diary suite 216 passed / 3 skipped with
two existing dependency warnings; the final bounded-read/path guards pass all
21 managed storage/API tests. Typecheck and production build pass.

Reproducible synthetic checks, no real Diary prompts/corpus changes:

- Full Diary pytest suite (set `DB_PATH` to an isolated `/tmp` directory).
- Web tests, TypeScript check and production build.
- `apps/web/qa/restore-http.cjs`: real web/Diary services, synthetic HTTP inference
  and WebDAV, cold restore, no-browser backup, portable restore, offline saves,
  restart/retry, immutable remote conflict, stale-write rejection and DAV access.
- `apps/web/qa/managed-diary.cjs`: pending/failure/completion, draft preservation,
  reviewed import, long filenames, keyboard focus, 375/768/1440 light/dark layouts.
- Managed storage tests include separate-process cutover, transactional CAS,
  concurrent backup/save, missing database, retained originals, bounded reads,
  empty-folder preservation and corrupt-backup restore refusal.

## App-owned Diary with delayed WebDAV backup > Rollout boundary
_source: docs/spec-managed-diary.md_

## Rollout boundary

This is a reviewable implementation, not authorization to deploy or import the
real Diary. Before any approved rollout, follow `deployment.md`, retain a verified
whole-state backup and previous release, verify the persistent DB-parent mount,
and validate the candidate image with synthetic data. Existing users should see
legacy storage until a separately reviewed import. Deployment and real import are
separate decisions; neither happened while implementing this candidate.

