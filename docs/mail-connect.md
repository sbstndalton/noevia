# Connect Gmail

Connect Gmail lets the one account that has Novie's page connect its own mailbox (`his`) and
Novie's mailbox (`novie`) through Google OAuth without placing any long-lived key or client secret
on Noevia's web server. It is off by default.

## Setting

| Variable | Value |
|---|---|
| `NOEVIA_MAIL_SOCKET` | Absolute path of the mail service's Unix socket (`/run/mail-server/control.sock`). Unset or empty = off. |

The socket directory is `2750` owned by `10101:10201`, the socket itself is `0660`, and the web app
joins supplementary group `10201`. Before sending any bytes, `noevia-server` walks the parent
directories with `O_NOFOLLOW`, verifies the target is a non-symlink Unix socket, and checks
`SO_PEERCRED` matches UID `10101` (`MAIL_SERVICE_UID`).

The allowed account is the same account id configured for Novie's page
(`NOEVIA_NOVIE_TAB_ACCOUNT`). It must be an administrator in a browser session. When
`NOEVIA_MAIL_SOCKET` is unset, `/api/mail/*` behaves identically to today and `GET /api/features`
does not include `mail`. When set, everybody except that account gets `404` and no `mail` flag.

## Routes (`rs/bins/noevia-server/src/mail_connect.rs`)

| Route | Purpose |
|---|---|
| `GET /api/mail/accounts` | Lists mailbox status (`id`, `state`, `address`, `since`, `lastRead`, `endedAt`, `reason`, `rights`, `checkedAt`, `last`, `lastTry`). `novie` appears only when the mail service has a `client` for it. `client` is never sent to the page. |
| `POST /api/mail/accounts/<id>/connect` | No body. Returns `{"url","until"}` for Google's consent page. Replaces any prior pending start for that mailbox. `409` `connected` if already connected, `503` `service` if the mail service does not answer. |
| `DELETE /api/mail/accounts/<id>` | Calls `disconnect` on the mail service. Returns `{"disconnected":true,"revokedAtGoogle":...}` only after confirmation, else `503` `service` with nothing changed. |
| `GET /api/mail/google/back` | Return address opened by Google (`GET`, top-level `navigate` + `document` only). Redirects `303` to `/#/settings/accounts-ai?mail=<id>&result=<closed list>` (without `mail` for `not_here` or unknown `too_old`). |

All answers carry `Cache-Control: no-store` and `Referrer-Policy: no-referrer`. Writes require the
same `Origin` and CSRF checks as other browser-session writes.

## Security properties

- `state` (32 random bytes, stored only as SHA-256) and PKCE S256 verifier live in memory only,
  bound to session, account, mailbox, and the redirect URI built from the server's configured public
  origin (never from `Host` or forwarded headers). They expire after 10 minutes, are one-use, and
  are removed before any check or socket call runs.
- Google's authorization URL is built from fixed parts in code with `access_type=offline`,
  `prompt=consent`, no `include_granted_scopes`, and fixed per-mailbox scopes (`his`:
  `gmail.readonly`; `novie`: `gmail.modify`).
- `GET /api/mail/google/back` accepts cross-site `GET` only as a top-level document navigation
  (`Sec-Fetch-Mode: navigate`, `Sec-Fetch-Dest: document`). Embedded frames and `fetch`/XHR calls
  are rejected with `403` without consuming pending state. `HEAD` is never converted to `GET`.
  A `not_here` return still removes any matching pending try at once without using `code` or
  revealing whether the try was known.
- The mail service socket exchanges one `\n`-terminated JSON line per fresh connection, with a
  64 KiB content limit on both read and parse, a 20 s maximum timeout, and at most 2 concurrent
  exchanges (1 poll slot for `GET /api/mail/accounts` and 1 action slot for connect/disconnect/back;
  extra calls return immediately as unavailable/busy without waiting, so a poll never blocks Connect
  or Disconnect). Unterminated EOF, unknown words, duplicate keys, wrong shapes, extra fields,
  symlinks, non-sockets, or wrong peer UIDs drop the exchange and log only a fixed code.
- `code`, `state`, `verifier`, `client`, and error descriptions are never logged, stored, or placed
  in redirect URLs. Any reverse proxy in front of `noevia-server` must likewise omit query strings
  from access logs for `/api/mail/google/back`.
