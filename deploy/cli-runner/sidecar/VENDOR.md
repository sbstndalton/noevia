# Vendored code (cli-runner sidecar)

| | |
|---|---|
| Upstream | the open-source T3 Code repository (github.com/pingdotgg/t3code), MIT |
| Pinned commit | `92ef2e37` ("fix(mobile): taps land and text fits in Android split screen on One UI (#45230)") |
| Copied | `packages/effect-acp` and `packages/effect-codex-app-server`, `src/` only (the generated schema files are untouched) |
| Not copied | tests, generator scripts, `provider-acp`, `provider-core`, `contracts`, `shared`, every `apps/server` provider and auth file |
| Licence | MIT, copyright line kept in `vendor/LICENSE`; see `THIRD-PARTY.md` |

This is an unofficial derivative; it is not affiliated with or endorsed by the upstream authors.

## Why only these two packages
They depend on nothing but `effect`: the ACP wire protocol (`effect-acp`, used for Antigravity) and the Codex
`app-server` JSON-RPC protocol (`effect-codex-app-server`). They read no files, no tokens and make no network calls
of their own; they speak over the child process's stdio. The Claude path uses the Claude Agent SDK directly, and the
sidecar glue is our own code (not vendored).

## Local changes (every one)
1. `package.json` of both packages: renamed to `noevia-vendor-*`, scripts and dev dependencies removed, `effect` pinned to `4.1.6` (the version upstream uses at that commit).
2. Two brand mentions in comments (`effect-codex-app-server/src/replay.ts`, `protocol.ts`) reworded.
3. `tsconfig.json`, `scripts/` and `test/` dropped.
4. Our own `package.json` + `package-lock.json` (only `effect` 4.1.6); the image installs with `npm ci --ignore-scripts`.

Nothing else differs from upstream; `VENDOR.sha256` lists the hash of every vendored file and `check-vendor.sh`
(CI) verifies it. To update: re-copy from a new pinned commit, redo the three changes above, regenerate the hashes,
and have the security reviewer read the diff.

## Rules the guard enforces (`check-vendor.sh`)
- the upstream copyright line is still in `vendor/LICENSE`, and `VENDOR.md` names the pinned commit;
- no file hash differs from `VENDOR.sha256` (so a change must be a deliberate, reviewed one);
- no upstream brand name, logo name, domain or scope anywhere under `sidecar/` except the attribution lines in
  `vendor/LICENSE`, `VENDOR.md` and `THIRD-PARTY.md`;
- no token, credential, usage or "reset credits" reader: no file named like `*Usage*`, `*Credential*`,
  `*TokenBroker*`, `*ChatGpt*`, and no use of `homedir`, `.credentials`, `auth.json`, `keychain`;
- only imports from relative paths, `effect`, `effect/*` and `node:util`; no `require`/dynamic `import`/`eval`/`new Function`, no `process.*`/`globalThis`, no fs/net/http/dns/os/tls/child_process modules; no `._*` or `.DS_Store` files;
- every `package.json` has no scripts and only `effect` 4.1.6, and `package-lock.json` exists;
- `.github/CODEOWNERS` makes a reviewer own `vendor/`, `VENDOR.sha256` and the guard;
- no telemetry or update check: no `fetch(`, `XMLHttpRequest`, `http.request`, `https.request`, `net.connect`,
  `dns.` or `checkForUpdate` in non-generated vendored code.
