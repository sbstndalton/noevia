# n8n inside Noevia (`/app/n8n/`)

n8n is a self-hosted workflow tool. Here it runs as an optional, owner-only workspace inside Noevia: it
shares the Noevia sign-in, lives on the same origin under `/app/n8n/`, and has no other way in.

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

## Turn it on

1. In the release `.env` (never in git, never in a ticket): `N8N_ENCRYPTION_KEY=$(openssl rand -hex 32)` and
   `PUBLIC_ORIGIN=https://<this Noevia>`. Keep a copy of the key somewhere safe: without it n8n cannot read
   the credentials it stored.
2. Unpack the node package (`n8n-nodes-noevia`) to `N8N_NODES_DIR` (default `./integrations/n8n`, where the repo already ships it).
3. `docker compose -f compose.yaml -f compose.n8n.yaml up -d`.
4. Open `/app/n8n/` signed in as the administrator. Create n8n's owner account.

## Turn it off / roll back

`docker compose -f compose.yaml up -d` (without the overlay) removes the `n8n` container and unsets
`NOEVIA_WORKSPACE_N8N_UPSTREAM`; `/app/n8n/` stops being proxied at once. The `n8n-data` and `n8n-files`
volumes are kept; delete them only on purpose.

## Upgrade

The image is pinned to a digest. To move: pull the new tag, read n8n's release notes, back up `n8n-data`,
change `N8N_VERSION` and `N8N_IMAGE_DIGEST` in the release `.env`, `up -d`, check `/app/n8n/healthz` and open
a workflow. Roll back by restoring the old pin.

## What this does not cover

- A workflow that needs an inbound call from the internet (a public webhook): none is exposed on purpose.
- Hermes (`/app/hermes/`): the Hermes gateway is not deployed yet; the proxy module takes it with its own
  upstream variable when it is.
- The old `n8n-spike` container is untouched.
