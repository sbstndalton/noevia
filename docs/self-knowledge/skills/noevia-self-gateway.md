---
name: noevia-self-gateway
description: The inference gate, the /v1 gateway, service tokens and their scopes
version: 05200ce5
---

# The inference gate, the /v1 gateway, service tokens and their scopes

## n8n inside Noevia (`/app/n8n/`)
_source: docs/n8n.md_

# n8n inside Noevia (`/app/n8n/`)

n8n is a self-hosted workflow tool. Here it runs as an optional, owner-only workspace inside Noevia: it
shares the Noevia sign-in, lives on the same origin under `/app/n8n/`, and has no other way in.

## n8n inside Noevia (`/app/n8n/`) > How it is wired
_source: docs/n8n.md_

## How it is wired

```
browser ──https──▶ Noevia web (Rust front)  ──http, private network──▶ n8n (no published port)
        session cookie        /app/n8n/*  (owner only)                      N8N_PATH=/app/n8n/
```

- **Owner only.** The Rust front (`workspace_proxy.rs`, noevia-rs) answers `/app/n8n/*` only for a signed-in
  *administrator's cookie session*. No session: 401. A member: 403. A device token or bearer: refused.
  A cross-site request (`Sec-Fetch-Site` other than `same-origin`/`none`) is refused, and so is a write
  without a valid `Origin`.
- **No Noevia credential reaches n8n.** `cowork_*` cookies, `Authorization`, the CSRF header and every
  `X-Noevia-*`/`X-Hermes-*` header are dropped on the way in.
- **n8n's own cookies stay on the subpath.** Every `Set-Cookie` is rewritten to `Path=/app/n8n/`, `HttpOnly`,
  `SameSite=Strict`, no `Domain`.
- **Headers.** The front sets `Content-Security-Policy` (`frame-ancestors 'self'`, same-origin sources; the
  editor needs inline/eval script, so only `script-src` allows them), `X-Frame-Options: SAMEORIGIN`,
  `nosniff`, no CORS. Redirects are kept inside the subpath. No WebSocket is relayed: n8n pushes over
  server-sent events (`N8N_PUSH_BACKEND=sse`).
- **No exposure.** The `n8n` container publishes no port. It sits on a private compose network that only
  `web` joins. Webhook URLs are under `/app/n8n/` and need the owner's session too, so no n8n endpoint is
  reachable from the public internet.
- n8n keeps its own login on top (its owner account, created the first time the owner opens `/app/n8n/`).

Health, for the Noevia | Hermes | n8n switcher: `GET /app/n8n/healthz` with the owner's session (`200` and
`{"status":"ok"}` when n8n is up; `502` when the container is down; `404` when the overlay is not enabled).

## n8n inside Noevia (`/app/n8n/`) > Turn it on
_source: docs/n8n.md_

## Turn it on

1. In the release `.env` (never in git, never in a ticket): `N8N_ENCRYPTION_KEY=$(openssl rand -hex 32)` and
   `PUBLIC_ORIGIN=https://<this Noevia>`. Keep a copy of the key somewhere safe: without it n8n cannot read
   the credentials it stored.
2. Unpack the node package (`n8n-nodes-noevia`) to `N8N_NODES_DIR` (default `./integrations/n8n`, where the repo already ships it).
3. `docker compose -f compose.yaml -f compose.n8n.yaml up -d`.
4. Open `/app/n8n/` signed in as the administrator. Create n8n's owner account.

## n8n inside Noevia (`/app/n8n/`) > The n8n node's service token
_source: docs/n8n.md_

## The n8n node's service token

The `n8n-nodes-noevia` node (Chat → Send Message, Agent → Run Task, Brain → Read Page) calls Noevia with a
dedicated **service token**, not with anyone's sign-in or device token. It is the only credential n8n needs
and it can do exactly what its scopes say:

| Scope | Allows |
| --- | --- |
| `chat` | `POST /api/chat` |
| `agent` | `POST /api/agents/runs` |
| `brain_read` | `GET /api/brain/pages/<name>` |
| `inference` | nothing yet (reserved for the future `/v1` gateway) |

Every other request with the token (admin, Diary, settings, projects, files, devices, providers, an unknown
route, another method, a path trick) is refused with one plain `403 {"error":"forbidden"}`. The node needs
`chat`, `agent` and `brain_read`.

What a scope does and does not cover:

- **The Diary is closed to the token.** A chat turn made with it never gets a Diary tool or the Diary space,
  even when the account that made the token uses the Diary: a body that names the Diary or Cowork is refused
  with the same `403`, and a turn that Node runs is marked by the front so Node offers no Diary tool for it.
  The Brain pages (`brain_read`) are built from ordinary chats only; Diary chats never enter the graph, so no
  Diary content can be read through it.
- **`chat` is the account's chat, minus the Diary.** A turn with the token still gets the account's other tools
  and connectors (web, files, the connected services, anything the account allows to chats). Writes still need
  the browser approval card, so a workflow cannot change anything by chat that the account has not approved.
- **`agent` needs the agents feed.** `POST /api/agents/runs` is served by the front only when the server runs
  with `NOEVIA_AGENTS_FEED=1` and the administrator has allowed the account for agents. With the feed off the
  answer is a plain `501 {"error":"agent runs are not enabled on this server"}` (never a silent `401`).
- **Only real service tokens are limited and kept.** A device-flow sign-in that names itself `service:...` is
  an ordinary native sign-in: it is revoked with the others when the native-client switch goes off, purged when
  idle, and does not count toward the 5-token limit. Its name only narrows it on the routes the Rust front
  gates; Node-owned routes see an ordinary device token (it never gets more than a device sign-in has).

- **Create (administrator, signed-in browser session only).** `POST /api/admin/service-tokens` with
  `{"label":"n8n","scopes":["chat","agent","brain_read"],"days":90}` and the usual `X-CSRF-Token` header. The
  `201` answer carries the token (`nvs_...`) once, in the body only; copy it into the node's "Noevia API"
  credential. At most 5 per account, `label` is `a-z0-9-` (1 to 32), `days` is at most 90 (the default).
- **List.** `GET /api/admin/service-tokens`: `id`, `label`, `scopes`, `createdAt`, `lastUsedAt`, `expiresAt`.
- **Revoke.** `DELETE /api/admin/service-tokens/<id>`; the next call is `401`.
- **Rotate every 90 days.** Make a new token, replace it in the n8n credential, revoke the old one.
- It works whether or not the **nativeClientAuth** switch is on. Its calls count against the account that made it.

This credential is separate from the owner's `/app/n8n/` session above: the session lets the owner use the
editor; the service token lets a workflow call Noevia.

## n8n inside Noevia (`/app/n8n/`) > Turn it off / roll back
_source: docs/n8n.md_

## Turn it off / roll back

`docker compose -f compose.yaml up -d` (without the overlay) removes the `n8n` container and unsets
`NOEVIA_WORKSPACE_N8N_UPSTREAM`; `/app/n8n/` stops being proxied at once. The `n8n-data` and `n8n-files`
volumes are kept; delete them only on purpose.

## n8n inside Noevia (`/app/n8n/`) > Upgrade
_source: docs/n8n.md_

## Upgrade

The image is pinned to a digest. To move: pull the new tag, read n8n's release notes, back up `n8n-data`,
change `N8N_VERSION` and `N8N_IMAGE_DIGEST` in the release `.env`, `up -d`, check `/app/n8n/healthz` and open
a workflow. Roll back by restoring the old pin.

## n8n inside Noevia (`/app/n8n/`) > What this does not cover
_source: docs/n8n.md_

## What this does not cover

- A workflow that needs an inbound call from the internet (a public webhook): none is exposed on purpose.
- Hermes (`/app/hermes/`): the Hermes gateway is not deployed yet; the proxy module takes it with its own
  upstream variable when it is.
- The old `n8n-spike` container is untouched.

## Module server-account/service_tokens.rs
_source: rs/crates/server-account/src/service_tokens.rs_

`/api/admin/service-tokens`: the administrator's dedicated, revocable credential for the n8n node.

A service token is a device grant (`device_grants`, `device_tokens`, same hashing as a device
access token) whose `client_name` is `service:<label>:<scopes>` (`server_auth::service`), with ONE
access token (`nvs_…`, no refresh token). server-auth restricts such a grant to the operations its
scopes name (`chat`: `POST /api/chat`, `agent`: `POST /api/agents/runs`, `brain_read`:
`GET /api/brain/pages/<name>`; `inference` is reserved and grants nothing here), whether or not the
nativeClientAuth switch is on. Issuing, listing and revoking need an administrator's signed-in
browser session: not a device, service or legacy credential.

The token is returned once and never stored, logged or audited; only its digest is kept.

## Module server-auth/service.rs
_source: rs/crates/server-auth/src/service.rs_

Service tokens: the dedicated, revocable credentials of the n8n node and of the inbound gateway.

A service token (`nvs_…`) is a device grant (`device_grants`, `device_tokens`; no schema of its
own) whose `client_name` is `service:<label>:<scope>+<scope>…`, scopes sorted and without repeats.
What it may do is the set of scopes it holds, and nothing else:

| scope        | allows                                   |
|--------------|------------------------------------------|
| `chat`       | `POST /api/chat`                         |
| `agent`      | `POST /api/agents/runs`                  |
| `brain_read` | `GET /api/brain/pages/<name>`            |
| `inference`  | reserved: nothing generic (see below)    |

`inference` is for the inbound `/v1/*` gateway, which authorises itself with
[`verify_service_bearer`]; no generic route accepts it, so a service token gets 403 on every `/v1/*`
request until a gateway mounts itself (`GATEWAY_PREFIXES` in noevia-server's identity.rs). A
`client_name` with a missing, unknown or malformed scope part has NO scopes (deny all).

The token itself is shown once, when an administrator issues it (server-account `service_tokens`);
only its digest is stored, exactly as for a device token.

## Module noevia-server/gateway.rs
_source: rs/bins/noevia-server/src/gateway.rs_

The inbound OpenAI-compatible gateway (`/v1/*`), so n8n, Hermes, T3 and scripts can use Noevia as
their one model endpoint (plan: noevia-gateway.md, step B). Behind `NOEVIA_GATEWAY=1` (strict 0/1,
default off): off, `/v1/*` is not this front's and nothing here runs.

What this step does: the bearer check (a service token with the `inference` scope, L8's
`verify_service_bearer`), OpenAI-shaped errors, a per-token request rate limit, and `GET /v1/models`
(the account's configured roles and `auto`; never a model name, file, path or machine). Chat
completions and embeddings are answered by gateway_chat.rs and gateway_embed.rs.

The token's account is the account whose roles are listed. No request body is read or logged here.

Key rules (verify_service_bearer): the header may carry the token with or without the `Bearer ` prefix
(a bare `Authorization: nvs_...` works); a token whose grant was revoked is deleted, so it is the same 401
as an unknown one (403 is for a good token that lacks the scope, or whose account is disabled or expired).
`/v1/models` has no `auto` entry when the account has no role configured (an empty list).

## Module noevia-inference-gate/main.rs
_source: rs/bins/noevia-inference-gate/src/main.rs_

`noevia-inference-gate`: see the library docs. Configuration comes from the environment
(`GATE_*`, see `env.rs`); an invalid value stops the process before it listens.

## Module provider-egress/lib.rs
_source: rs/crates/provider-egress/src/lib.rs_

noevia-core's `server/provider-egress.cjs` in Rust, exported from `dav-parse.wasm`
(PROVIDER_EGRESS_IMPL, retired in noevia-core#186): what may leave the server through an EXTERNAL provider (#447).

- [`external`]: `isExternalProvider` / `isTrialTermsHost` (a ChatGPT sign-in row, a row the
server flagged external, or a custom provider whose URL host is a trial-terms service).
- [`egress_refusal`]: `egressRefusal`, Diary text never goes to an external provider.
- [`private_toolboxes`]: `stripPrivateToolboxes`, the indices of the private toolboxes removed.
- [`tool_refusal`]: `toolRefusal`, Diary tools by name and every path-like argument of a storage
tool that is in (or, for tree tools, contains) the Diary folder; fails closed when the folder
cannot be worked out.
- [`canonical_path`] and [`diary_folder`]: `canonicalPath` and `diaryFolderFor`.

The host (provider-egress.cjs; its JS rules were deleted in noevia-core#186) sends this port the
projections and applies its answer alone. So wherever the port cannot be sure it answers the strict
way, and a refusal, fault or bad reply on the host side is the strict result too.

# Where the port is stricter than the former JS rules (by design)

- **Unicode in paths.** The JS NFC-normalizes a path, percent-decodes it up to three times and
lowercases it. The port carries no normalization or case tables of its own beyond the Rust
standard library's: it canonicalizes a path only when the raw text and its fully decoded text
are made of NFC-inert code points (`project_file_names::NFC_INERT_RANGES`: Latin up to U+02FF,
Cyrillic, CJK, kana, Hangul syllables, general punctuation, fullwidth forms, common emoji),
where NFC is the identity and lowercasing is context-free. noevia-core's differential test
checks every one of those code points, raw and percent-encoded, against the runtime's ICU.
Any other path is *unknown*: a storage call with an unknown path argument is refused as if it
were in the Diary folder, and an unknown Diary folder closes storage for external providers.
(This also closes noevia#1208's decomposed, percent-encoded bypass under wasm.)
- **Unicode or percent signs in a provider URL**, or an `xn--` host label: whether the host is a
trial-terms service is unknown, so the provider counts as external.
- **A storage connection URL with non-ASCII text**: the Diary folder is unknown (storage closed).
- Requests over [`MAX_INPUT_BYTES`] (`too_large`), which the host treats as a refusal.

Linear in the input (the DAV-URL patterns are matched with precomputed next-slash and
line-terminator tables, never by backtracking), bounded recursion (four levels, the JS's own
`depth > 3` limit), no panics. This does not mitigate noevia#1209 under wasm: the host runs the
JS first. The JS itself is bounded since #1209 (a path

## Module egress-issuer/lib.rs
_source: rs/crates/egress-issuer/src/lib.rs_

The native issuer of the code-sandbox egress proxy's control key and signed task grants, ported
from noevia-core `code-egress-control.cjs` (kept as the oracle in `tests/reference/`). The Rust
front is the only issuer: it generates, persists, publishes and rotates the control key, keeps
the authenticated session with the proxy (Ready/Renew/recovery), signs task grants and revokes
them. Node keeps no key material; it asks the front for a grant and hands the token to the task.

- [`files`]: the published shared proxy key (mode 0440, unchanged contract) and the private
issuer state (mode 0600), the key keeper that restores or replaces only its own key.
- [`wire`]: request/response framing, strict header and report validation.
- [`transport`]: the HTTP/1.1 exchange with the proxy.
- [`client`]: the session state machine (one Ready flight, renewal, grants, revoke, forget).

No key material, token or path is ever put in an error, log line or `Debug` output.

## Module chat-egress/lib.rs
_source: rs/crates/chat-egress/src/lib.rs_

One pure per-call tool egress gate and cloud hold for a chat turn (#844 PR-A): what noevia-core
`server/chat.cjs` decides for every tool call and every tool result of a turn that answers
through an external provider or a cloud route, so the native executor can run those turns.
chat-turn's executor runs it (PR-B: `chat_turn::egress`, behind noevia-server's `NOEVIA_RUST_CHAT_EGRESS`), with
[`TurnEgress::build`] classifying the runtime tool catalogue (#887 R1).

# The per-call gate ([`check_call`]), in Node's order

chat.cjs `egressToolRefusal(userId, name, rawArgs)` (`:1071-1075`), asked after the
tool-exchange checks and the oversized-call refusal and before the account's tool policy
(`:2534`), and on the pre-run path before anything runs (`:1934`):

| # | When | Verdict | Text |
|---|---|---|---|
| 1 | ungranted cloud route (`routeTarget.route === 'cloud' && hybridUngranted`) and the tool reads private data (`isPrivateTool`: `read_project_file`, or offered by a box off `CLOUD_SAFE_BOXES`: Diary, Nextcloud, Drive, MCP, project sources…) | refuse | P1 ([`private_data_refusal`]) |
| 1b | ungranted cloud route and the name is unknown to the turn's catalogue (not private, not offered by any box) | refuse | P1. **Named difference:** Node lets it through (unknown is not private); Rust refuses (Overseer decision 2, 2026-12-03) |
| 2 | the provider is not external (not `external:true`, not `chatgpt-oauth`, not a trial-terms host, and known to be none of these) and no cloud route | allow | |
| 3 | `diary_*` on an external provider or cloud route | refuse | E1 (provider-egress) |
| 4 | `nc_webdav_*` there, and the Diary folder cannot be worked out (no storage connection, no `corpusRoot`, a non-ASCII or non-inert connection) | refuse | E2 |
| 5 | `nc_webdav_*` there: unreadable arguments, a file by id, a search with no folder, no path, a path in the Diary folder, a folder containing it | refuse | E3-E7 |
| 6 | anything else | allow | |

Rows 2-6 are [`provider_egress::tool_refusal`], the crate core's `dav-parse.wasm` runs for
`provider-egress.cjs`, so Node and Rust share one source of truth. A cloud route's row is sent
as external (`{ ...routeTarget.row, external: true }`, chat.cjs `:1045`), an unknown answer is
external ([`provider_egress::external_strict`]), and the frame's own `external` verdict can only
add refusals. The audit on any refusal is `tool.denied` with reason [`AUDIT_REASON`]. The
stream-guard schema check `evaluateToolCall` runs first in Node is off in code with no schema
registered (#516) and is not ported (its hook point is before row 2). Node's fault text (the
wasm faulting) has no Rust counterpart: the crate cannot fault.

# The cloud hold ([`TurnEgress::hold`], [`CloudHold`])

chat.cjs `holdForCloud` (`:1032-1044`, #779 F2, #1592): on a clou

