# n8n-nodes-noevia

A small n8n node for Noevia. Plain CommonJS, no build step, no runtime dependencies (built-in `fetch` only).

## Operations (only these three)

| Resource | Operation | Request |
| --- | --- | --- |
| Chat | Send Message | `POST {baseUrl}/api/chat` (SSE reply). Returns `{ text, events }`. |
| Agent | Run Task | `POST {baseUrl}/api/agents/runs` with `{"kind":"brief"}`. Returns the server answer, e.g. `{ "runId": "..." }`. |
| Brain | Read Page | `GET {baseUrl}/api/brain/pages/:name`. Returns `{ name, page }`. |

Every operation sends `Authorization: Bearer <token>`. Chat send and agent run are writes; the Noevia answer is returned as-is (after redaction). The node has no shell and no file access.

Safety limits in `lib/client.js`:

- Only `http` or `https` to the host in the credential. A base URL with a user name or password, a query or a fragment is refused.
- Redirects are never followed (any 3xx is an error), so a request cannot move to another origin.
- Response size cap 1 MiB; the read is aborted past it.
- Timeout 60 s by default, configurable 1 to 300 s.
- The token, any `Bearer ...` value and cookie values are removed from error messages and from returned items.
- `Dry Run` returns the request that would be made, with the token shown as `[redacted]`, and sends nothing.

## How it is mounted

The compose file mounts this folder read-only at `/opt/noevia-n8n-nodes` in the n8n container and sets `N8N_CUSTOM_EXTENSIONS=/opt/noevia-n8n-nodes`. n8n 2.x loads the plain `.js` node and credential listed under `"n8n"` in `package.json`. Restart n8n after changing the folder. Run the tests with `node --test` in this folder (offline; they use a local stand-in server on loopback).

## Credential

Create a "Noevia API" credential in n8n:

- Base URL: `http://web:8021` (the in-compose web service). Use the app server address if n8n runs elsewhere.
- Token: a Noevia device token.

### Creating the token

Use the existing device token in Noevia Settings. Be aware that it is account-scoped, not a narrow scoped token: anyone holding it can do whatever that account can do in Noevia, not only the three operations this node allows. The node's limits stop this node from doing more, but they do not limit the token itself. Treat it like a password and keep it only in the n8n credential store. A narrower token has to wait until the server supports scoped tokens.

## Not covered

- Scoped or short-lived tokens (not available on the server yet).
- Chat history, attachments, file upload, tool approvals, stopping a turn, and streaming partial text into n8n (the node waits for the whole reply).
- Agent kinds other than the daily brief, polling a run, cancelling or archiving a run.
- Writing brain pages, searching the brain, listing pages.
- Redirects, proxies, custom CA settings and client certificates.
- A credential "Test" button.
- Webhook triggers (Noevia calling n8n).

## Requirements and known gaps (read before enabling)

- The bearer token only works while the server switch **nativeClientAuth** is on (it is OFF by default) and the server trusts the proxy header. Until the owner turns it on, chat and agent calls return 401. The token is an account-wide device token, not a narrow scoped one. Revoke it in Settings to cut the node off.
- **Brain → Read page** targets a route the server does not have yet (it returns 404 until one is added); it is isolated in one constant.
- Agent → Run task supports only the daily brief, the one kind the server accepts.
