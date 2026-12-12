---
name: noevia-self-brain-memory-2
description: Brain and memory: pages, memory settings, Diary rules, what may leave the box (part 2 of 2)
version: dc1e7986
---

# Brain and memory: pages, memory settings, Diary rules, what may leave the box

## App-owned Diary with delayed WebDAV backup > Tenant assertion and scoped storage credentials (M2, #291, #292) (1/2)
_source: docs/spec-managed-diary.md_

## Tenant assertion and scoped storage credentials (M2, #291, #292)

`DIARY_TENANT_KEY` (shared by web and diary only) turns on a per-request tenant
assertion. Web adds `X-Cowork-Tenant-Assertion: v2.<ts>.<nonce>.<hmac>` to every
tenant-scoped call (`apps/web/server/diary-tenant-assertion.cjs`); the HMAC binds
the tenant id, timestamp, a single-use nonce, method, the percent-encoded wire
path, `sha256` of the raw query string, the body (`sha256` of the exact bytes for
JSON or Content-Type-less requests, the literal `stream` for other media types
such as the ZIP import) and the exact `X-Cowork-Storage`,
`X-Cowork-Legacy-Owner` and `X-Cowork-Storage-Blocked` values. Only `v2` is
accepted (the earlier `v1` format was never deployed). The sidecar
(`services/diary/agent/tenant_assertion.py`) checks it in constant time, within a
60 s clock window, and refuses a replayed nonce; if its nonce cache is full of
unexpired nonces it answers 503 rather than evicting one. With the key set, a
request naming a tenant without a valid assertion gets 401, the header-less
`DIARY_LEGACY_USER_ID` fallback is refused (401) even with a valid bearer (web
always names and signs the tenant; unsigned legacy direct clients stop working
once the key is set), and `DELETE /api/internal/tenant` always needs one. The
existing `X-Cowork-*` headers keep their names and meaning.

Threat model: the assertion covers passive capture of web-to-diary traffic (a
captured bearer alone cannot act as another tenant), replay (single-use nonce,
60 s window) and tampering with the tenant, method, path, query or body of JSON
calls. It does not cover in-flight tampering of bodies signed as `stream`
(non-JSON uploads such as the workspace ZIP import): an on-path attacker could
alter such a body within the one request it rides on. It is not a substitute for
keeping the sidecar on an internal network.

With neither `DIARY_AUTH_TOKEN` nor `DIARY_TENANT_KEY` set the sidecar refuses
to start unless `DIARY_ALLOW_OPEN=1` declares the LAN-only open mode.

Storage credentials: with the key set, a remote descriptor carries `secretRef`
(an HMAC of the tenant and secret) instead of the secret. The sidecar keys its
cached tenant state by that ref; only when it has no state for it (first use,
eviction, restart, rotated secret) does it answer `428
{"detail":{"code":"storage_credential_required"}}`, and web resends that one
request with the secret. The backup worker's `/api/storage-backup` always carries
the secret, because every run writes to the remote destination. Blocked and
local descriptors never carry a secret. Without the key, web sends what it sent
before M2.

Rollout (sidecar first, then web; no step breaks the one before):

1. Deploy the new diary image with `DIARY_TENANT_KEY` unset on diary. It accepts
   requests with or without an assertion (logging once that it is unsigned) and
   already understands `secretRef` descriptors.
2. Set `DIARY_TENANT_KEY` for web and release web. It signs every call and stops
   sending remote secrets except on a 428 retry or a backup; the diary accepts both.
3. Set the same key for diary and restart diary. From now on it requires the
   assertion. A web-only release never restarts the sidecar, so this step is an
   explicit diary restart (`docs/deployment.md`).

## App-owned Diary with delayed WebDAV backup > Tenant assertion and scoped storage credentials (M2, #291, #292) (2/2)
_source: docs/spec-managed-diary.md_

Rollback, in reverse: unset the key on diary and restart it (it accepts unsigned
requests again), then unset it on web if needed (web resumes sending secrets on
every call). Unsetting the key on web while diary still requires it makes every
Diary call fail with 401. Roll the diary image back only after web has no key:
an older sidecar ignores `secretRef` and cannot open a remote legacy corpus.

## Egress grant contract, version 1 (#926)
_source: docs/egress-grant-contract.md_

# Egress grant contract, version 1 (#926)

sandboxed task may reach. The web mints a grant when it starts a networked Code or browser task.
The proxy verifies it and enforces exactly its hosts. Anything else is denied.

Status: dark. It is used only with `CODE_EGRESS_IMPL=rust`; the default `node` keeps the
in-process proxy (`apps/web/server/code-egress.cjs`).

Files:

- `apps/web/contracts/egress-grant.v1.schema.json` is the payload schema.
- `apps/web/contracts/egress-grant.v1.vectors.json` holds the cross-language test vectors. An
  identical copy lives at noevia-rs `crates/egress/tests/fixtures/egress-grant.v1.vectors.json`.
- The minting side is `code-egress.cjs` (`mintGrant`, `createRustEgressClient`).
- The verifying side is noevia-rs `crates/egress/src/grant.rs` (`verify`, `Ledger`).

## Egress grant contract, version 1 (#926) > Token
_source: docs/egress-grant-contract.md_

## Token

```text
token  = "ngr1." B64(payload) "." B64(tag)
tag    = HMAC-SHA256(key, "ngr1." B64(payload))      ; 32 bytes
B64    = base64url, RFC 4648 §5, no padding
```

The prefix `ngr1` names the contract version, and the MAC covers it. The token travels where the
task token always went: as the password in `Proxy-Authorization: Basic base64("task:" token)`,
which is the `http://task:<token>@egress-rs-code:8040` proxy URL the sandbox receives. Every character
of a token is URL-safe.

## Egress grant contract, version 1 (#926) > Payload
_source: docs/egress-grant-contract.md_

## Payload

Canonical JSON: these eight keys, **in this order**, with no whitespace and ASCII only:

```json
{"v":1,"act":"grant","task":"<id>","hosts":["a.example","b.example"],"iat":1800000000000,"exp":1800043200000,"idle":21600000,"nonce":"<22 chars>"}
```

| key | rule |
|---|---|
| `v` | `1` |
| `act` | `"grant"` (needs ≥ 1 host) or `"revoke"` (needs `[]`) |
| `task` | `[A-Za-z0-9._:-]{1,128}` (job ids are UUIDs) |
| `hosts` | ≤ 64 unique entries, each `^[a-z0-9-]+(\.[a-z0-9-]+)*$`, ≤ 253 chars. The web lowercases and drops outer dots first, as `hostAllowed` does. A host also grants its subdomains, but not lookalike suffixes. |
| `iat` | issued at, Unix ms, > 0 |
| `exp` | absolute expiry, Unix ms. `iat < exp`, `exp - iat` ≤ 86 400 000 (24 h). The web uses 2 h by default (`CODE_EGRESS_GRANT_LIFETIME_MS`, capped at 24 h), close to a real task, so a lost revoke expires soon. |
| `idle` | idle TTL ms, `1 ≤ idle ≤ exp - iat`. The web uses `CODE_EGRESS_TOKEN_TTL_MS` (default 6 h). |
| `nonce` | 16 random bytes, base64url (22 chars) |

Every string value is restricted to characters JSON never escapes, so plain concatenation gives
the canonical bytes. Integers are plain decimal.

## Egress grant contract, version 1 (#926) > Key
_source: docs/egress-grant-contract.md_

## Key

`secretStore.derive('code-egress-grant')` produces it: HKDF-SHA256 over `secrets.key` with the
info `noevia:code-egress-grant`, 32 bytes. This key is separate from every other derived key. In
rust mode the web writes it as 64 lowercase hex digits plus a newline to
`CODE_EGRESS_GRANT_KEY_FILE`. The file is replaced atomically with mode 0440, group `CODE_EGRESS_KEY_GID` (default 1006), on the
`code-egress-key` volume. It is never world-readable: web (root) owns it and the proxy (uid 65532) reads it through `group_add` of the same gid. Only web (read-write) and the proxy (read-only) mount that volume; the
sandbox never does. The proxy re-reads the file every 5 s, so it can appear after the proxy
starts and is picked up after a `secrets.key` rotation and web restart. Without a key, signed
tokens are refused with 503. `CODE_EGRESS_GRANT_KEY` (the hex value itself) is an alternative for
tests. Keys and tokens are never logged.

## Egress grant contract, version 1 (#926) > Verification (proxy, stateless part)
_source: docs/egress-grant-contract.md_

## Verification (proxy, stateless part)

The checks run in this order. Each refusal is a 407 with the reason shown, and the reason never
includes the token.

1. The token is no longer than 8192 bytes and starts with `ngr1.`. Another `ngr…` prefix is
   refused with *grant version is not supported*.
2. Split at the last `.` and decode the tag (strict base64url). Recompute the HMAC over everything
   before that dot and **compare in constant time** before parsing anything. A mismatch is
   refused with *grant signature is invalid*.
3. Decode and parse the payload. `v` ≠ 1 is refused with *version not supported*. The payload
   must re-encode to **the identical bytes** and satisfy every rule above; otherwise it is
   refused with *grant is malformed*.
4. If `iat > now + 60 s`, the grant is refused with *grant is not valid yet*. If `now ≥ exp`, it
   is refused with *grant has expired*.

## Egress grant contract, version 1 (#926) > Ledger (proxy, stateful part)
_source: docs/egress-grant-contract.md_

## Ledger (proxy, stateful part)

Replay and ordering:

- **Supersession.** For each task, the grant with the highest `(iat, nonce)` wins. A newer grant
  replaces the current one and closes its connections. An older grant presented later is refused
  with *superseded*. The web stamps a task's grants and revokes with strictly increasing `iat`,
  even within the same millisecond.
- **Revocation.** When a task ends, the web posts `POST /v1/revoke` with
  `Authorization: Bearer <token with act "revoke">` to the proxy on the internal `code` network.
  The proxy answers 204, drops the task's grant and its tunnels, and from then on refuses any
  grant with `iat ≤` the revoke's `iat` (*grant was revoked*). It answers 403 to a forged revoke,
  to a grant token or to an unsigned token. Replaying a revoke does nothing. A revoke is never a
  proxy credential.
- **No replay of dropped grants.** A grant that was superseded, revoked, idle past `idle` or
  past `exp` has its nonce retired until its `exp`. Presenting the same token again is refused
  with *grant was already retired*. Everything is forgotten once its `exp` has passed, because
  `verify` refuses such a grant anyway. Memory is therefore bounded by live lifetimes, plus a cap
  of 65 536 tasks; past the cap the proxy refuses with 503 rather than forget.
- **Idle and absolute expiry** close the grant's live tunnels, as they do in the Node proxy.

A grant is installed the first time it is presented. After that, the stored token is matched in
constant time, exactly like a static token.

## Egress grant contract, version 1 (#926) > Enforcement
_source: docs/egress-grant-contract.md_

## Enforcement

Enforcement is unchanged from the Node proxy and covered by the differential fixtures (3412
cases, 100 % agreement against noevia 0395ff98). A request must be on port 80 or 443, its host
must be one of `hosts` or a subdomain of one, every resolved address must be public, and the
proxy connects to the address it checked. `Proxy-Authorization` and other hop-by-hop headers are
stripped. Connection caps and the tunnel idle timeout are the same.

## Egress grant contract, version 1 (#926) > Control session recovery (#2226)
_source: docs/egress-grant-contract.md_

## Control session recovery (#2226)

A control failure drops web's authority at once. Web then sends Ready until one proves a session other than the
one it lost: `replace` naming that session, then `initial` if the proxy answers 409 (it restarted or saw a new key).
The proxy refuses both while the old session is live, and web stops renewing, so a new session means every older token
is dead. After an uncertain revoke web sends no Ready before that lease has run out. If the key file is missing, web
restores its own key to the same checked directory.

A Ready can commit on the proxy while its reply never reaches web. The proxy then holds a session web cannot name and
refuses both modes with a signed 409. Once those refusals have run unbroken for at least 25 s, longer than any session
web could still renew, web writes a new key over the file and sends `initial`. The proxy reads the file on every request,
and a changed key retires its session. Network failures and unsigned answers never count towards this.

Web replaces a present file only in that case, and only if it still holds this process's own key. Another web's key is
never overwritten, and a process that has seen one never writes the file again. A clock regression is final until web
restarts.

## Egress grant contract, version 1 (#926) > Changing the contract
_source: docs/egress-grant-contract.md_

## Changing the contract

A breaking change gets a new prefix (`ngr2.`), a new `v`, a new schema file and new vectors. The
proxy must accept both versions before the web switches. Both repositories' tests check the
vectors file byte for byte: Rust regenerates it with `GRANT_VECTORS_WRITE=1 cargo test -p egress
--test grant_vectors`, and the result is copied here unchanged.

## Egress grant contract, version 1 (#926) > Not covered
_source: docs/egress-grant-contract.md_

## Not covered

- The per-task host summary (`egress.activity`, "github.com was refused") is a Node-proxy
  feature. In rust mode the task result has no `network` block. The refusals are still logged by
  the proxy as JSON lines with `taskId` and `host`.
- Web retries a revoke 3 times over about 10 s. If all fail, it is lost and logged as
  `egress.revoke_failed`. The grant then still dies at its idle TTL or `exp`, and the sandbox
  container that held it is gone.

## Module chat-graph-writer/lib.rs
_source: rs/crates/chat-graph-writer/src/lib.rs_

Writes one user's chats, projects and daily journals into their outliner graph folder, in the
plain-markdown page/journal file format (file format only: no outliner code, server or sync
service), without ever overwriting what the user wrote there (noevia#3488, slice 1), and
reads linked pages, backlinks and today's journal back as bounded chat context (slice 2, see
[`reader`]).

# Layout

Under the per-user graph root the caller passes to [`GraphWriter::open`]:

- `pages/<chat>.md`: page properties `title::`, `type:: chat`, `noevia-chat::` (a hash of the
chat id, never the id), `project:: [[...]]`, `tags:: [[topic]], ...`, `created::`,
`updated::`, then one block per message, keyed by the caller's stable message id
([`ChatMessage::id`]).
- `pages/<project>.md`: `title::`, `type:: project`, `noevia-project::`, `created::`,
`updated::`, then a `- [[chat]]` block per chat.
- `journals/YYYY_MM_DD.md`: a `- [[chat]]` block per chat created that UTC day.

# The user's blocks are never overwritten

Every block Noevia writes carries the block property `noevia-owned:: <key>`. An update
replaces only those blocks (matched by key, in place) and keeps every other block, and its
order, byte for byte. Child blocks the user nests under a Noevia block are kept under its
replacement. A Noevia block that is no longer wanted is removed, unless the user nested blocks
under it: then it stays, without its mark, as theirs. Of the page properties, Noevia owns only
the keys above; every other preamble line is kept.

**Edits inside a marked block are overwritten.** A block that still carries
`noevia-owned::` is Noevia's: on the next update its text is replaced with Noevia's text, and
anything the user changed in that text is lost. Only these survive inside a marked block:
its child blocks, its block properties other than the mark (the outliner's `id::` for block
references, `collapsed::`, ...) and non-empty column-0 text lines. To keep an edit, delete the
`noevia-owned::` line: the block is then the user's and is never touched again (Noevia writes
a fresh block for that message next to it).

Message blocks are keyed by [`ChatMessage::id`], so deleting or regenerating a message never
moves the user's children to another message: a deleted message's block goes (or, with user
children, stays as the user's); a regenerated message (new id) gets a new block and the old
one is handled like a deleted one.

# Concurrency

Every write takes a per-graph advisory lock (`.noevia-graph.lock` in the root, `flock`), so
Noevia's writers (threads or processes) never interleave a read-merge-write. The wait is
bounded ([`DEFAULT_LOCK_WAIT`], [`GraphWriter::with_lock_wait`]): a write that cannot get the lock
in time fails with [`GraphError::LockTimeout`] and writes nothing. Other programs do
not

## Module chat-graph-writer/scope.rs
_source: rs/crates/chat-graph-writer/src/scope.rs_

The brain's memory policy (Brain v2, PR 2a): who may read or write which memory scope.

Pure decisions, no file access: a [`Caller`] (what is asking), the account's and project's
[`Settings`], an [`Action`] and a [`Target`] go in; [`Decision::Allow`] or a [`Decision::Deny`] with a
[`Reason`] kind comes out. Nothing calls this yet (the callers are wired in a later change behind
the `memoryV2` feature); it is the one place the rules live.

The gate is default-deny: missing or unreadable settings, an unknown shape of caller and every case not
named below deny. The checks run in this order, so the first failing one is the reason reported:

1. The Diary companion is a sealed plane: it never touches the brain ([`Reason::DiaryCaller`]).
2. Diary spaces and the Diary-extras project (compared case-insensitively) and a Diary journal turn
are never part of the brain ([`Reason::DiarySpace`]). These two come first, so a sealed-plane attempt
is reported as such even when the settings are unreadable.
3. Settings missing -> [`Reason::NoSettings`]; a caller whose surface and project disagree (a project
chat with no project, a free chat with one) -> [`Reason::BadCaller`].
4. A tainted chat (a Diary tool ran in it, or Diary text was put into it) neither reads nor writes
the brain, on any provider ([`Reason::Tainted`]).
5. A temporary chat reads and writes nothing ([`Reason::Temporary`]).
6. The master switch, the pause switch and the surface switch ([`Reason::MasterOff`],
[`Reason::Paused`], [`Reason::SurfaceOff`]).
7. A read whose text would go to an external provider needs `cloud_ok` ([`Reason::CloudOff`]); a
write stays on this machine and does not.
8. The target: a project scope is only the caller's own project, and only while the project's
memory is on; the global scope is read from a project chat only while `include_global` is on
and is never written from one; a chat scope is only the caller's own chat.

## Module server-account/memory_settings.rs
_source: rs/crates/server-account/src/memory_settings.rs_

`GET` and `PUT /api/memory/settings`: the account's Brain memory switches (Brain v2 PR 4), kept in
`memory-settings.json` in the account's own folder. Nothing else reads or writes the file.

The record maps onto `chat_graph_writer::scope::Settings` ([`gate_settings`]). Everything is off
until the owner turns the master switch on; a file that exists but cannot be read gives `None`,
and the gate treats that as a denial (never as "on").

Per-project switches (`memoryOn`, `includeGlobal`, `learningLogs`) live in the same record under
`projectSettings.<projectId>`, so they are readable only by the account that owns the project and
need no change to the project record.

## Module chat-graph-pages/lib.rs
_source: rs/crates/chat-graph-pages/src/lib.rs_

A user's chats and projects as an outliner graph, in the plain-markdown page/journal file
format (file format only: no outliner code, no server, nothing hosted).

[`render`] is pure and deterministic: the same [`GraphInput`] gives the same
[`GraphOutput`], byte for byte. It does no inference (topic tags arrive already chosen) and no
I/O. [`write_graph`] hands the files to a caller-supplied [`GraphStore`], one at a time, and
never fails the whole graph for one bad file.

# Output

Every path is exactly `pages/<one file>.md` or `journals/<one file>.md` ([`valid_output_path`]);
the caller places them under its per-user graph root.

- `pages/<chat>.md`: page properties (`title::`, `project::`, `created::`, `model::`,
`tags::`), then one top-level block per message (see [`text`]).
- `pages/<project>.md`: properties and a `- [[chat]]` line per chat.
- `pages/<topic>.md`: a properties-only stub, flagged `only_if_absent` (backlinks do the rest);
[`write_graph`] makes it with the store's atomic [`GraphStore::create_new`], so an existing
page is never replaced.
- `journals/YYYY_MM_DD.md`: `- [[chat]]` for each chat created that UTC day.

# Bounds

Names: [`names`]. A message is cut at [`MAX_MESSAGE_BYTES`], a page at [`MAX_PAGE_BYTES`] (the
rest replaced by one marker line), tags at [`MAX_TAGS`] of [`MAX_TAG_CHARS`] each, the graph at
[`MAX_CHATS`] chats and [`MAX_PROJECTS`] projects (extra ones are counted in
[`GraphOutput::dropped_chats`], not rendered). Errors and reports carry counts only, never
titles, paths or message text.

