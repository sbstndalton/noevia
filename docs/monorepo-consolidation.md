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

Commits from before the consolidation keep their own lock with the cross-repo pins. `deploy/tools/assemble-release.sh`
no longer downloads from GitHub: it exports pre-consolidation split-repo pins from local bare `.git` mirrors via
`NOEVIA_SPLIT_MIRROR_ROOT` (checking `<root>/<repo>/<repo>.git` or `<root>/<repo>.git` with
`git -C <mirror> archive --format=tar.gz --prefix=<repo>-<ref>/ <ref>` and verifying the exact SHA-256 against
`release/versions.lock`), failing closed if `NOEVIA_SPLIT_MIRROR_ROOT`, the mirror, or the commit is missing.
`build-web-release.sh` passes the `gh_read` BuildKit secret only to a tree whose Dockerfile mounts it.

## Image build contexts (phase 2)

Every image builds from this repo alone; no build reads a GitHub token or downloads from `codeload.github.com`.
The sidecars (`services/{diary,docling,laya,model-manager,ocr}`), `core/code-sandbox` and `deploy/egress-proxy`
still pin their noevia-rs snapshot by commit and checksum, but the snapshot is a commit of this repo's history:
`deploy/tools/stage-rs-pins.sh` (and `assemble-release.sh`, for every release tree) writes
`git -c tar.umask=0002 archive --format=tar --prefix=noevia-rs-<ref>/ <ref>` to `<context>/rs-pins/<ref>.tar`,
and the Dockerfile bind-mounts `rs-pins/` and checks that tar's sha256 before it builds anything. The pins and what
their checksum means:

| Context | Pin | Checksum |
|---|---|---|
| `services/*` (all five agree) | `ARG NOEVIA_RS_REF` | `ARG NOEVIA_RS_SHA256`: sha256 of the tar |
| `services/model-manager` (test-only oracles) | `ARG LEGACY_ORACLE_REF`; `qualification/python-oracle.json` `ref` (a noevia-services commit, prefix `noevia-services-<ref>/`) | `LEGACY_ORACLE_SHA256` / the manifest `sha256`: sha256 of the tar |
| `core/code-sandbox` | `sandbox-bridge.lock` `NOEVIA_RS_REF`; `ARG NATIVE_SUPERVISOR_RS_REF`; `ARG NATIVE_VERIFIER_RS_REF` | sha256 of the tar; the verifier keeps its content digest (`verify-native-source.py extract`) |
| `deploy/egress-proxy` | `ARG NOEVIA_RS_REF` | `ARG NOEVIA_RS_SHA256`: sha256 of the tar |

The stager refuses a pin that is not an ancestor of the commit, not a noevia-rs (or noevia-services) commit, or whose
tar does not have the declared checksum; the build checks the checksum again. To build one image from a checkout:
`bash deploy/tools/stage-rs-pins.sh services/ocr && docker build services/ocr` (the staged tars are git-ignored).
Compose files are unchanged: the build contexts are the same directories. In a release tree the tars are hard links
to one copy (`release-refs` lists them as `NOEVIA_CONTEXT_PINS`), and `deploy/examples/diary-overlay.sh` builds its
Rust stage from the release's `services/diary/rs-pins/<ref>.tar`. Moving a pin means updating its checksum in the same
change (`git archive ... | sha256sum`, or run the stager and read its refusal).

Rollback for pre-consolidation commits (locks with no `NOEVIA_LAYOUT`): `assemble-release.sh` makes zero network
calls and never contacts GitHub; set `NOEVIA_SPLIT_MIRROR_ROOT` to a local directory containing the bare mirrors
(`<root>/<repo>/<repo>.git` or `<root>/<repo>.git`) for `noevia-web`, `noevia-core`, `noevia-services`, and
`noevia-rs`. A monorepo commit from before phase 2 still builds its sidecars with the `gh_read` secret, so
`deploy/tools/lib/gh-read.sh` stays for those.

## Cutover housekeeping (phase 3)

- The Compose files (`compose.yaml`, `deploy/examples/code-egress-rust.override.yml`,
  `deploy/examples/unraid-compose-manager.yml`) no longer declare the `gh_read` build secret: no monorepo
  Dockerfile mounts it, so `docker compose build` needs no token file. A release tree assembled from an older commit
  carries that commit's own Compose files, secret included.
- `.github/workflows/assemble-mains.yml`, `deploy/tools/check-mains-assemble.sh` and its test are deleted: there are
  no split-repo mains to pair. A pre-consolidation rollback branch keeps its own copies.
- `rs/tools/service-oracles.sh` (the docling and laya oracle sources for the build hosts) exports its pinned former
  services commits from this repo's history with `git archive`, after checking that each is an ancestor of `HEAD` and
  that its subdirectory is the pinned git tree; it reads no token and downloads nothing.
  `rs/tools/test-service-oracles.sh` checks it against a full clone.

## Not yet moved

- The former repositories' workflows are kept, inactive, under `web/.github/`, `core/.github/`,
  `services/.github/` and `rs/.github/` (GitHub runs only the root `.github/workflows/`; they still check out or
  download the former repositories with `NOEVIA_READ_TOKEN`). They are ported to root workflows with path filters,
  then deleted. Until then the Rust workspace's suites run on the build hosts (`cargo test --locked` from `rs/`).
