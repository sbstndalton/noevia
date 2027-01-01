# Phone notices

Off by default behind `NOEVIA_FEATURE_NOTICES=1`. When off, every route under `/api/notices` answers
`404` and `GET /api/features` omits `notices`.

## What leaves the server

A notice goes through the phone maker's push service. The push service learns that this server sent
something to that device and when. It cannot read the content, which is encrypted for that device
(RFC 8291 / RFC 8188 `aes128gcm`) and always padded to the same length (358 bytes on the wire).

The content is only a version and a kind:

- `{"v":1,"kind":"novie-wrote"}`
- `{"v":1,"kind":"new-device"}`, `{"v":1,"kind":"password-changed"}`, `{"v":1,"kind":"wrong-tries"}`: the alarms
- `{"v":1,"kind":"test"}`

Never words, names, titles, endpoints, or keys in a notice or in a log line. Logs record only the
kind, one outcome word, and the number of devices (or door state changes).

## Allowed push services

Checked in one place (`rs/bins/noevia-server/src/notices/endpoint.rs`), at save time and at send time:

- `*.push.apple.com`, any host under it but not the bare domain (Safari on macOS, and Home Screen web apps on iOS 16.4+)
- `fcm.googleapis.com` (Chrome)

Every endpoint must be `https` on port `443`, without userinfo, fragment, trailing dot, or IDN
labels. Before sending, the host is resolved once, every returned address must be public, and the
connection pins to those exact checked addresses with no proxy and zero redirects. Other hosts
(including Mozilla and Microsoft push services, and any other `googleapis.com` host) are refused
with `400 {"error":"not_a_push_service"}`.

The notices have a way out of their own (`egress::NoticePush`). It takes only a sealed notice, which is made
of one of the fixed kinds and the device's keys, throws the answer away but for its status, and does not ask
the Diary lock. Nothing else in the server may use it (`tests/egress_chokepoint.rs`). Saving a device goes
the way of everything else.

## Routes (`/api/notices`)

Browser session only (no device tokens, service tokens, or legacy bearer). Reads refuse cross-site
`Sec-Fetch-Site`. Writes require the same Origin and CSRF checks as the rest of the app.

| Call | Body | Answer |
|---|---|---|
| `GET /api/notices` | | `{"key":"<base64url>","kinds":["novie-wrote","new-device","password-changed","wrong-tries"],"devices":[...]}` |
| `POST /api/notices/devices` | `{"endpoint","p256dh","auth","name","kinds"}` | `201 {"id":"nd_…"}` (same endpoint renews), `400 not_a_push_service`, `409 too_many` (10 per account) |
| `DELETE /api/notices/devices/<id>` | | `204` (own device only, else `404`) |
| `POST /api/notices/devices/<id>/test` | | `202` (once per 30 s per device; else `429`) |
| `POST /api/notices/here` | `{"kind":"novie-wrote"}` | `204` (quiet for 60 s and resets the 10-minute cooldown) |

All kinds are offered only to the configured administrator account of the Novie tab.

## Keys and storage

Generate the P-256 VAPID key pair once at install (mode `0600`, raw 32 bytes, never printed):

```sh
noevia-server --ensure-vapid-key
```

| Setting | Value |
|---|---|
| `NOEVIA_FEATURE_NOTICES` | `1` to enable; unset, empty, or `0` is off |
| `NOEVIA_NOTICES_KEY_FILE` | Optional absolute path (default `UI_DATA_DIR/notices-vapid.key`) |
| `NOEVIA_NOTICES_SUBJECT` | Optional `mailto:` or `https:` VAPID subject (defaults to `PUBLIC_ORIGIN` if `https:`) |

Subscriptions live in `push_subscriptions` inside `UI_DATA_DIR/cowork.db`, without bumping
`schema_migrations` and without foreign keys targeting `sessions` or `users`, so rolling back to an
older server stays safe. No notice history is stored. Subscriptions are removed on sign-out, when a
session is ended elsewhere or expires, when an account is disabled or deleted, when the VAPID key
changes, and on `404`/`410` from the push service.

## Which page a press opens

The one the device was switched on from: `/next` for the new page, `/` for today's. It stands in the address of
the service worker in that browser (`/sw.js?lang=…&page=next`), and the language can change without changing it.
An open window of the same page is used, else a new one opens. The server and the notice know nothing of it.

## Delivery and door listener

`notices::tell(account, Kind, at_ms)` returns immediately using a bounded queue. It suppresses
notices for 60 s after `POST /api/notices/here` and sends no second notice until the page reports
`here` or 10 minutes pass. Every notice but the test has `TTL: 86400` (known: a phone that is off for longer than a day misses it) and a topic of its own, so a later
one never replaces an undelivered one of another kind, and `Urgency: high`, the same for all. There are at
most two tries per device before it is marked `failing`.

When notices are on, the Novie tab is configured, and at least one live device wants notices,
one sequential `news` line is kept open to her door. The first answer after start or resume only
records the mark and never sends a notice. Failures back off exponentially up to 5 minutes with one
log line per state change. A door that does not support `news` yet is harmless.

## Alarms about her password

Three kinds with fixed words: a new device has opened Novie, her password was changed or removed, and too
many wrong passwords. They say nothing about who, where or which device; pressing one opens her page, where
the rest stands. One switch turns on everything.

They come from the same `news` line of her door, as bare numbers: `signins` (a new device, in the format
since section 18), and `changed` and `shut`, which are proposed and no door says yet. Until then those two
alarms can't come, and Settings doesn't promise them. A number that is another one than before and above 0
is an alarm, also a lower one, because then her door counts anew. One that is left out says nothing.

**An alarm is owed until it has arrived.** The new number (`notice_counts`) and what is owed to each device
(`notice_owed`) are kept in one step. A line is crossed off only when the push service of that device has
taken the notice. A network that is gone, a restart or a device that fails only delays it: it is tried again
after 15 seconds, then with a pause that doubles up to 16 minutes. Several of the same kind while one is owed
are one notice. It can come twice only when the server stops between the push service's yes and the store.
What is owed goes with its device. With no device switched on the numbers are forgotten. A rise doesn't end
the wait of an open `news` line, so an alarm can be up to about a minute late, and more after errors at her door.

An alarm ignores `here`, the 10 minutes and a device's failure pause: whoever has the page open may not be
him. It is a second way beside the operator's own monitoring, never the only one.
