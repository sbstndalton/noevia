# Monorepo consolidation (2026-11-28)

The five Noevia web/platform repositories are one repository again. This repo (`sbstndalton/noevia`) keeps its
own history and root layout, and carries the other four as directories, each imported with `git subtree add`
(full history, no squash, no rewrite of `main`):

| Directory | Former repository | Imported at (that repo's `main`) |
|---|---|---|
| `web/` | `sbstndalton/noevia-web` | `7abaef9919842d808bdefd55083af3acf0290004` |
| `core/` | `sbstndalton/noevia-core` | `3730afa5fe4e8e953492554fb1be8702e5bc8e3d` |
| `services/` | `sbstndalton/noevia-services` | `44d6c4df85d0f3f25a987d85804d25d6106aa1a8` |
| `rs/` | `sbstndalton/noevia-rs` | `bc62994780072d442d59413844fb9b52000640fd` |

Changes that land in a former repository before the cutover are brought over with
`git subtree pull --prefix=<dir> <repo> main` (no squash), so their history stays whole.

## Releases

`release/versions.lock` says `NOEVIA_LAYOUT=monorepo` and pins no component. `deploy/tools/assemble-release.sh`
exports `web/`, `core/`, `services/` and `rs/` from the released commit and writes the same tree shape as before
(`noevia/`, `web/`, `core/`, `services/`, `rs/`, `release-refs`), so `build-web-release.sh`, the server's
`releases/<sha>/` layout and every pairing guard are unchanged. Nothing is downloaded and no read token is used.

Rust snapshots that are pinned for byte reproducibility stay pinned where they are declared, but to a noevia-rs
commit inside this repo's history (an ancestor of the release): `core/server/dav-parse.lock` (the web image's
`dav-parse.wasm`) and the Diary Dockerfile's `ARG NOEVIA_RS_REF`. The assembler exports each into
`rs-pins/<ref>/`; `build/web.Dockerfile` copies the dav-parse snapshot instead of downloading it. Moving such a pin
to the current `rs/` means rebuilding the module and updating its `*_WASM_SHA256` in the same change.

Commits from before the consolidation keep their own lock with the cross-repo pins and assemble exactly as before
(rollback). `build-web-release.sh` passes the `gh_read` BuildKit secret only to a tree whose Dockerfile mounts it.

## Not yet moved (cutover work)

- The sidecar, code-sandbox and egress Dockerfiles (`services/*/Dockerfile`, `core/code-sandbox/Dockerfile`,
  `deploy/egress-proxy/Dockerfile`) and `deploy/examples/diary-overlay.sh` still fetch their pinned noevia-rs
  snapshot from codeload. They move to a named build context fed from `rs-pins/` after the in-flight Diary S5 work
  is synced with `git subtree pull`, so that work does not conflict; `deploy/tools/diary-dockerfile.template`
  changes with the Diary Dockerfile. The model-manager Dockerfile also downloads an old noevia-services commit
  as an oracle: that commit is in this repo's history now and must be served from it before the old repo goes.
- The former repositories' workflows are kept, inactive, under `web/.github/`, `core/.github/`,
  `services/.github/` and `rs/.github/` (GitHub runs only the root `.github/workflows/`). They are ported to root
  workflows with path filters, then deleted.
- `.github/workflows/assemble-mains.yml` (four mains) is retired once no change lands in the former repositories.
- The native egress qualification in CI is skipped until it reads the egress Dockerfile pin and this commit's
  `core/` instead of the lock's rs/core pair.
