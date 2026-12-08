# Hermes Phase 1: what is built and what is not

Started as the gap list for rs#1000 (10e8a1cf), a decision layer with no I/O. This branch adds the listener.

**Built here**
- HTTP listener under `/hermes`, Noevia's own sign-in (`server_auth`, `cowork.db` read-only), streaming answers.
- Upstreams from `upstreams.tsv`, limited to `NOEVIA_HERMES_UPSTREAM_ADDRS`; one derived key per account.
- Saved session, run and response ownership (`ownership.db`), recorded from create and listing answers, checked in
  paths, `X-Hermes-Session-Id` and body fields.
- Secrets from files with owner and mode checks. Request bodies limited to listed fields, 1 MiB.
- 8 requests in flight per account, 30 minute stream cap, pause file, one log line per request, `always` approvals
  only from a browser session.

**Blocks staging**
1. Security review of this code.
2. Nothing sends `/hermes/*` to the gateway: a path rule in the tunnel, or a mount in `noevia-server`. No web UI.
3. No DaServer packaging (image or binary, compose entry, user id, mounts). The `cowork.db` mount must let SQLite
   read `-wal` and `-shm`.
4. The deploy itself: secrets, exclusions, `upstreams.tsv`, both firewalls, two synthetic accounts.

**Left out (optional for Phase 1)**
5. Phone-app `nvh_` keys: table, issue/rotate/revoke, re-authentication, rate limits, per-key audit.
6. The Tailscale-only second listener. `app-key-pepper` and the tailnet ACL are prepared but unused.

**Needed before turning anything past staging on**
7. Per-account run cap (only requests in flight are capped), `/v1/capabilities` rewrite, startup instance self-check.
8. Web chip enforcement: the decision store and the `noevia-egress-policy` plugin do not exist. Web stays off by
   toolset and firewall.
9. Encryption on the link before real user data (see README).
10. Cutting open streams when an account is disabled; extending session idle time on `/hermes` use.
