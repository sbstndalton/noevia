---
name: noevia-self-architecture-6
description: Services, crates and how data flows between them (part 6 of 7)
version: bd95d8b8
---

# Services, crates and how data flows between them

## Backend portability investigation — 2026-09-13
_source: docs/spec-backend-portability.md_

# Backend portability investigation — 2026-09-13

**2026-09-14 decision update:** the user authorized direct llama.cpp implementation.
The native router adapter and application integration are now implemented; see
[direct native integration](spec-direct-llamacpp.md). The investigation and
alternative recommendations below retain their historical scope. Production
Lemonade is retained for rollback and until GPU cutover qualification.

Decision: retain production Lemonade while qualifying an isolated pinned backend.
The user's request was to investigate a replacement, not migrate immediately.
Existing direct llama.cpp staging proved larger context is feasible, but its
roughly 13.75 versus 13.71 token/s comparison did not show a useful speed gain.
See [the measured configuration and limits](../experiments/model-loader/README.md).

## Backend portability investigation — 2026-09-13 > What a swap changes
_source: docs/spec-backend-portability.md_

## What a swap changes

noevia already separates its OpenAI-compatible inference endpoint from model
management. `apps/web/server/model-manager.cjs` supports Lemonade or disabled
management; merely changing inference URLs does not port load/unload/download,
health, metrics or configured-context discovery. A new manager must explicitly
report supported operations and per-slot allocation. Missing capacity must remain
unknown/conservative, never silently become the model's architecture maximum.

| Option | Existing evidence | Remaining qualification |
| --- | --- | --- |
| Pinned llama.cpp under Lemonade | Official custom binary configuration exists; preserves current manager API | Exact installed-version support, library compatibility, model load/unload, vision, tools, context and rollback |
| Direct llama.cpp router | Existing isolated Vulkan preset test and near-capacity Gemma validation | noevia lifecycle adapter, download policy, actual context/slot reporting, health/metrics translation and cold model swaps |
| vLLM ROCm | Official requirements include Ryzen AI 300 gfx1150 with ROCm 7.0.2+ | Actual host/container/PyTorch/ROCm/model/quantization support, memory use and equal-workload comparison |

Current upstream documentation describes custom backend paths; it is not proof
that every setting works unchanged in installed Lemonade 10.8.0. Pin both manager
and backend image/binary versions for the experiment; avoid the mutable latest tag
in any new qualified configuration. Existing production currently uses that tag,
but this investigation has not pulled or restarted it.
[Lemonade custom backends](https://lemonade-server.ai/docs/embeddable/backends/),
[configuration](https://lemonade-server.ai/docs/guide/configuration/),
[llama.cpp server](https://github.com/ggml-org/llama.cpp/blob/master/tools/server/README.md),
[vLLM GPU requirements](https://docs.vllm.ai/en/latest/getting_started/installation/gpu/).

Host read-only check: kernel6.18.38-Unraid; /dev/kfd and the configured AMD
/dev/dri/renderD129 exist. Device existence is not ROCm runtime qualification.
The integrated GPU shares host memory; capacity results must preserve a reserve
for other services. No vLLM image, additional model weights or host driver was
installed as part of this review.

## Backend portability investigation — 2026-09-13 > Qualification contract
_source: docs/spec-backend-portability.md_

## Qualification contract

Record model artifact/revision/hash and quantization; engine/version; GPU and
driver; KV types; context per slot; slot count; offload; projector/MTP settings;
free-memory starting point and reserve. Distinguish model maximum, configured
allocation, longest successful input and safe reusable workload profile.

Exercise cold load, short response, near-capacity prompt plus output reserve,
tools/structured arguments, all write approvals with synthetic tools, vision when
claimed, cancellation, unload/reload and rollback. Record actual provider input,
output, latency, memory peak, failures and configuration fingerprints. A successful
allocation or short smoke test alone cannot qualify a maximum-context profile.
Test one inference configuration at a time; do not compete with production on the
shared GPU or change saved production options to obtain a benchmark.

MTP presence, backend support and enabled acceleration are separate observations.
Existing HF artifact inspection answers presence only. Do not advertise a speedup
from an MTP head without a compatible execution test and measured improvement.

Adopt a replacement only after it meets the current behavior contract and delivers
measured reliability, capacity or latency benefits that justify its maintenance.
The initial architecture/source review is complete; runtime qualification of the
custom-Lemonade and vLLM alternatives remains open.

## Backend portability investigation — 2026-09-13 > Qualification contract > Installed manager evidence — 2026-09-13
_source: docs/spec-backend-portability.md_

### Installed manager evidence — 2026-09-13

Installed `lemond --help` and `lemonade config --help` were read without changes.
The existing image resolves to
`ghcr.io/lemonade-sdk/lemonade-server@sha256:<hash>`.
Tagged v10.8.0 runtime_config.cpp accepts backend binary paths and version tags;
llamacpp_server.cpp resolves its executable via BackendUtils. A custom/pinned
backend is therefore a supported configuration path in the installed source
version, though binary/model execution compatibility is still untested.
[Tagged configuration source](https://github.com/lemonade-sdk/lemonade/blob/v10.8.0/src/cpp/server/runtime_config.cpp),
[tagged llama.cpp wrapper](https://github.com/lemonade-sdk/lemonade/blob/v10.8.0/src/cpp/server/backends/llamacpp_server.cpp).

Read-only `/v1/system-info` reports Vulkan b9632 installed, llama.cpp ROCm b9631
installable, and **vLLM ROCm installable** for this detected AMD GPU. The advertised
vLLM artifact is `vllm0.20.1-rocm7.12.0-gfx1150-x64.tar.gz`. This identifies a concrete
candidate under Lemonade itself; it is not an inference test or guarantee of GGUF,
model architecture, vision or MTP compatibility. No install action was called.

The advertised vLLM version's own [GGUF documentation](https://docs.vllm.ai/en/v0.20.1/features/quantization/gguf/)
labels GGUF support experimental and under-optimized. Existing GGUF files should
therefore not be treated as a proven drop-in vLLM migration. Qualify the exact
artifact/tokenizer/architecture combination before downloading alternate weights
or comparing speed. The next useful test is a pinned llama.cpp inside the current
manager, with a separate private cache and the original manager/backend retained.

## Backend portability investigation — 2026-09-13 > Qualification contract > Why fitting and remembered profiles are separate
_source: docs/spec-backend-portability.md_

### Why fitting and remembered profiles are separate

The installed source already has context auto-tuning: a ctx_size of -1 uses a
memory/metadata calculation. Its KV formula assumes F16 keys and values; when
metadata is missing it estimates from model size. Explicit values bypass that
calculation. It does not account for the configured quantized KV types in this
formula. This is a concrete reason to measure per-model profiles rather than
assume that an automatic estimate maximizes the tested workload.
[Tagged auto-tune implementation](https://github.com/lemonade-sdk/lemonade/blob/v10.8.0/src/cpp/include/lemon/auto_tune.h).

Lemonade's wrapper passes a resolved --ctx-size. In llama.cpp b10920 the fitting
code treats n_ctx==0 as automatic; a nonzero context is not the automatic-context
case. Explicit --ctx-size 0 also sets a no-reduction sentinel unless separately
overridden. Therefore adding --fit alone is not a demonstrated maximum-context
fix, and blindly setting zero is not the safe-memory policy tested here.
[Tagged fitting code](https://github.com/ggml-org/llama.cpp/blob/b10920/common/fit.cpp),
[tagged argument handling](https://github.com/ggml-org/llama.cpp/blob/b10920/common/arg.cpp).

These are source observations, not a reproduced explanation of the user's exact
historic 8k load. noevia's generic 8k fallback and backend allocation are distinct;
the deployed cold-load correction addresses the former. Native fitting, an
operator recommendation and a completed near-capacity trial remain different
levels of evidence. Preserve the exact backend, KV, concurrency and workload
identity when remembering or applying a limit.

noevia allocation-observation records now name the health version correctly as
managerVersion, leave engineVersion unknown and label qualification as
allocation-observation-only. Earlier backendVersion fields were manager versions,
not engine build proof. Live allocation is always rechecked; a stress-test profile
still requires the separate exact artifact/backend/workload fingerprint.

## Deployment and release operations
_source: docs/deployment.md_

# Deployment and release operations

This public guide describes the release process. It is not an inventory of any running
installation. Keep host addresses, accounts, filesystem layouts, Compose Manager copies,
backup locations, credentials, and deployment receipts in an operator-owned local runbook.
`deploy/private/` is ignored by this repository; verify that local records remain untracked
before committing. Do not place them in a cloud-synced folder or attach them to an issue.

## Deployment and release operations > Releasing after the repo split (#952)
_source: docs/deployment.md_

## Releasing after the repo split (#952)

The integration repository contains Compose definitions, deployment helpers, documentation,
and `release/versions.lock`. The client, core, services, and Rust workspace live in separate
repositories. An archive of this repository alone is not a complete application release.

1. Select reviewed commits with green CI. Record the exact integration commit and component
   refs. Preserve the current release and rollback configuration locally.
2. Assemble the pinned source with `deploy/tools/assemble-release.sh <commit> <output-dir>`.
   Verify the archive and recorded checksums. Use the supported build flow described by
   [DEPLOY.md](../DEPLOY.md), the helper usage, and the selected release's contracts.
3. Build and qualify the candidate before changing the active release. Keep disposable test
   state separate from production mounts. No test may read or modify a real Diary corpus.
4. Validate the installation's effective Compose configuration and writable mounts. Generic
   repository Compose files do not automatically synchronize with an operator's saved copies.
5. Back up configuration and application state with the installation's approved procedure;
   verify the backup and recovery inputs before cutover.
6. Check idle jobs, model activity, and the installation's backup/maintenance windows. Recreate
   only the services covered by the approved release, through the required preflight wrapper.
7. Verify readiness, selected image identities, native capabilities, scoped state integrity,
   and logs. Record what passed, what was skipped, and the rollback decision locally.

Keep `cowork`-prefixed environment variables, image names, container identities, cookies,
state paths, and storage keys compatible. Documentation cleanup does not migrate them.
Preserve configured remote inference endpoints and intentionally stopped model containers.
Do not start a model, benchmark, or deployment simply to check this guide.

## Deployment and release operations > Settings and native-service compatibility
_source: docs/deployment.md_

## Settings and native-service compatibility

Model execution may use a self-hosted inference service, external providers, or an optional
local runtime. Retain the service-role boundaries, authentication, tenant isolation, write
approvals, and endpoint validation whichever execution path is configured.

At a native-image boundary, review the exact release contract before removing retired selector
keys. Keep the old image, its configuration, and its selector values together for rollback.
Do not copy historical selector lists into a newer release without checking current support.
`NOEVIA_RUST_PROJECT_WRITES` is retired: chat-context routes are always native, so do not set it for
a current image; the supervisor warns and ignores it. Set it only to roll back to an older image that
still reads it.

Native model-manager startup requires its configured roots and publisher lists to validate.
For an image transition requiring a publisher-data seed, use
`deploy/tools/seed-search-trusted.sh` against a verified compatible predecessor image. Preserve
an existing administrator-owned file and validate it; a missing or malformed publisher set
must refuse startup. The source image, output path, and release boundary are local runbook
inputs. The production image is not a source for data it no longer ships.

Filesystem ownership guards remain enforced. Inspect the actual candidate mounts rather
than recursively changing permissions or weakening validation. Retain the exact timezone,
trusted-set, startup, writer-lease, shutdown, and process-ownership requirements of the release.

## Deployment and release operations > Native egress is a release prerequisite (#2226)
_source: docs/deployment.md_

## Native egress is a release prerequisite (#2226)

A current Core has no in-process egress proxy. With `CODE_EGRESS_PORT` set, the native egress profile must be deployed
beside it. Preflight refuses an installation without the profile, so a release from an older image must add it in the same cutover:

- Build `deploy/egress-proxy`, target `native-control`, from the release tree and tag it through `EGRESS_RS_VERSION`.
- Prepare a new control key directory as `deploy/examples/code-egress-rust.override.yml` describes.
- Add the `egress-rs` service and the web settings to the operator's Compose files. Publish no ports. Keep web's
  `egress` alias on the code network: the model relay and the code-network refusal still use it.
- Qualify with `CANDIDATE_EGRESS_IMAGE=<image> deploy/tools/candidate-boot.sh <sha>`. Also boot with the installation's
  effective configuration, using synthetic state and secrets.

Every later release checks whether the egress image is still current: `deploy/tools/check-egress-ref.sh
<EGRESS_RS_VERSION> <candidate sha>` exits 3 when the running image (its tag: the noevia commit it was built from, or
the Rust commit as today) does not match the candidate's `deploy/egress-proxy` (#2597). Then build and tag the egress
image in the same release, or record in the release gate why it stays.

The installed preflight refuses `CODE_EGRESS_PORT` without this profile. `CODE_EGRESS_PORT` unset or `0` boots but
removes network access for Code and Browser tasks, so it is a decision, not a fix.

Behaviour to plan for. Web and `egress-rs` can start in either order and either can restart. While `egress-rs` is away,
new Code and Browser network grants are refused, the Code and Browser panels report no network and web logs
`egress.control_unavailable`. Web retries with a backoff of at most 15 s, then logs `egress.control_ready` with
`recovered: true`. A task that was running keeps its old token, which no new session accepts: it stays without network
until it ends. If `egress-rs` holds a session web cannot name (a Ready whose reply was lost), web logs
`egress.control_conflict`, and after 25 s of signed refusals it writes a new key over its own and logs
`egress.control_rekeyed`. `egress.control_rekey_refused` means that write did not happen, for example a bad file mode
or a failed write: web stays without network grants and tries again, so fix the cause and it recovers.
`egress.key_superseded` means the key file holds another web's key: this web never writes the file again and stays
without network grants until it is restarted.

Web itself stops at startup only for bad syntax (port, host, ids, implementation) or a key directory or file that fails
the ownership checks. A valid but wrong port or host, or a missing service, boots into the outage above, so read the log
after a change. Rolling back to an image older than this requirement
must restore that image's Compose files, environment file and preflight `check.php`, and remove `egress-rs`.

## Deployment and release operations > Diary model settings gate (#2105)
_source: docs/deployment.md_

## Diary model settings gate (#2105)

A Diary that runs the strict model selection refuses every answer when its configured chat or aux id is not
served by the chat router and no explicit fallback is set. Set the Diary's model settings (or
`LLM_CHAT_FALLBACK_MODEL` / `LLM_AUX_FALLBACK_MODEL`, which the deployed Compose files must map into the
Diary service) to served ids in the operator-owned environment file before the cutover. Both overlay scripts
run `diary-models-check.sh` from the installed preflight directory before anything changes. It resolves the
deployed Compose project with that environment file, reads the Diary service's effective environment, and
compares it with the router's model list using one read-only request. It never wakes a model, and it refuses
on an unserved id, a fallback that the Diary service does not receive, a missing key, an unreachable router or
a Compose configuration that does not resolve. It is stricter than the Diary itself. See
[deploy/preflight/README.md](../deploy/preflight/README.md).

## Deployment and release operations > Release idle gate: Coding jobs (#1391)
_source: docs/deployment.md_

## Release idle gate: Coding jobs (#1391)

Use `deploy/tools/release-idle-jobs.sh` and its companion against the selected application
image. A malformed, unreadable, or symlinked job store, a missing strict-mode implementation,
a timeout, or a failed container command refuses cutover. An absent job directory alone may
count as no jobs. The gate must not mutate job state or print account identifiers.

## Deployment and release operations > Overlay releases
_source: docs/deployment.md_

## Overlay releases

An overlay is appropriate only when the existing image and the candidate's dependency and
runtime contracts permit it. Read `deploy/examples/overlay-release.sh` and
`deploy/examples/diary-overlay.sh` before selecting this flow; inspect their actual service
scope. An overlay is not automatically web-only. Qualify the resulting image before activating
it, and do not use an overlay to bypass required native binaries or changed dependencies.

## Deployment and release operations > Overlay releases > Diary overlay (1/3)
_source: docs/deployment.md_

### Diary overlay

`deploy/examples/diary-overlay.sh` starts from the Diary image that is currently running and replaces
only the `agent/` code (the companion-overlay rule: a Diary companion ships `agent/` from the running image).
The system prompt, `config.yaml` and the helper scripts are never replaced:

Diary overlay directories replaced: `agent/`

Diary overlay directories preserved: `config/`, `scripts/`

Before anything is built, stopped or changed the script reads the release's own Diary `Dockerfile` and
refuses when its `COPY <dir>/ ./<dir>/` lines name a set of directories other than those two lists together (it
names the one it would leave out). Every `COPY` and `ADD` of the final stage counts: besides `COPY requirements.txt .` (or
`COPY requirements.txt constraints.txt ./`, noevia#2523) and the
binaries taken from the Rust stage, any other copying line (a file, `--chown`, a hyphenated directory, `ADD`,
JSON form) stops the overlay, because it would put content in the image that the overlay does not ship. It also
refuses when the release's `requirements.txt`, `constraints.txt` (when the release has one or its `Dockerfile` copies one), `config/` or `scripts/` differ from the ones in the running image
(read without network access): a changed prompt, config or script needs an image rebuild, not this overlay, so new
agent code never runs silently against the old files. The comparison is an inventory of every entry (directories,
regular files with their sha256, and symbolic links by their target, never followed). Every variable field is written as
the hex of its bytes (`D <hex path>`, `F <hex path> <sha256>`, `L <hex path> <hex target>`), so no name or target can imitate a
separator, and a link target is read exactly, trailing newlines included (`readlink -n` with a sentinel). The scan that rejects
paths containing a newline skips `__pycache__` exactly as the inventory does. a link repointed at another
identical file, a link added or removed, or a file replaced by a link is a difference. An inventory that cannot be
completed on either side (an unreadable directory or file, a failing `find`, `sort`, `sha256sum` or `readlink`, a
FIFO or other special file, a name with a newline, or output without its end marker) refuses the overlay; it is never
treated as equal. An empty directory on both sides is a valid, equal inventory. The same inventory proves the
candidate's `agent/` equals the release's and its `config/` and `scripts/` equal the running image's. The one exception is
`scripts/smoke_diary_leaves.py`, the release's smoke for the native leaves: it is run from the release tree by a
read-only bind mount over `/app/scripts/smoke_diary_leaves.py` in the smoke container only, and is never copied into the
image. After the build the script compares `agent/` in the candidate with the release tree (file names and sha256) and
refuses on any difference, so a file the release dropped does not survive, and it proves that the candidate's `config/`
and `scripts/` are still exactly the running image's. A change to
`requirements.txt` or to any other part of the `Dockerfile` (apart from the noevia-rs pin, whose binaries the
script builds) needs a rebuild, not this overlay. A test
(`OverlayDirsInSync` in `deploy/tests/test_overlay_scripts.py`) keeps these lines, the script's lists and the
fixture `Dockerfile` the same; with `NOEVIA_SERVICES_DIR` set to a noevia-services checkout it compares the
real `diary/Dockerfile` too.

## Deployment and release operations > Overlay releases > Diary overlay (2/3)
_source: docs/deployment.md_

Native Diary binaries. When the release's Diary `Dockerfile` pins noevia-rs and the release ships
`scripts/smoke_diary_leaves.py`, the overlay also builds the Diary Rust leaves and the Rust Diary server
`noevia-diary` (D4–D5) from that pin into `/usr/local/bin/` and runs the smoke in the candidate. A release
that ships the server forwarder (`agent/rust_forward.py`) must have `noevia-diary`, `tenant-assertion` and
`diary-workspace-export` executable in the candidate (the paths `DIARY_RUST_SERVER_BIN`, `TENANT_ASSERTION_BIN`
and `DIARY_WORKSPACE_EXPORT_BIN` default to); otherwise the overlay stops before anything is stopped. The
assembler refuses the same pairing earlier: a services Diary with the forwarder over a noevia-rs pin without
`bins/noevia-diary`, `bins/tenant-assertion` or `crates/diary-workspace-export`, or a Diary `Dockerfile` that
does not build and bundle `noevia-diary`. Shipping the binary changes no behaviour: the server is started only
when `DIARY_RUST_ROUTES` names a route or `DIARY_RUST_WRITES` a tenant, both empty by default and set by the
owner in the Diary `.env`, never by the overlay. When the release pins noevia-rs, the overlay first removes every native Diary binary the running image already has (`tenant-assertion`, `workspace-restore-verify`, every leaf and `noevia-diary`) and then installs the bundle built from that pin, so a binary from an earlier release is never kept: a pin that lacks a crate leaves its binary absent, and its selector must stay `python`. The assembler also holds the services Diary `Dockerfile` to an allow-list: its Rust build stage, final `FROM` and install line must equal `deploy/tools/diary-dockerfile.template` instruction for instruction (only comments, line continuations and whitespace are normalized; `@NOEVIA_RS_REF@` and `@NOEVIA_RS_SHA256@` are the only placeholders and must equal `release/versions.lock`). The final stage's `USER`, `WORKDIR`, `HEALTHCHECK`, `CMD` and `ENTRYPOINT` instructions must be the template's, in order, and no others; its `ENV` may never set the pin, a `*_IMPL` selector, `DIARY_RUST_ROUTES`, `DIARY_RUST_WRITES`, `PATH`, `LD_*`, `PYTHONPATH`, a `PIP_*` setting, `HOME`, `XDG_CONFIG_*`, a proxy or CA setting or a `*_BIN` other than the three fixed values (names are compared unquoted); only `LABEL`, `EXPOSE` and the template's exact `RUN`/`COPY` lines are otherwise allowed; `ONBUILD`, `ADD`, an extra `COPY`, `rm`, `ARG`, `SHELL`, heredocs, any leading `# key=value` parser directive (in any case) and a third stage fail closed; a line continues only when it ends in an odd number of backslashes (an even number of two or more is refused), and the backslash-newline is removed with nothing inserted, as Docker does, in the template and the `Dockerfile` alike. The `Dockerfile` may contain only printable ASCII, tab and LF/CRLF line endings, comments included: a lone CR, VT, FF, NUL, DEL, NBSP or any other non-ASCII byte is refused; `ENV` names may contain no quote or backslash. Changing the Diary `Dockerfile` therefore means changing the template in the same release. The real assurance is on the built image: the overlay runs `deploy/tools/check-diary-image-native.sh` on the candidate (`--network none`, no data), which requires every native binary present and executable, `noevia-diary --version` to print exactly one line, `noevia-diary <version> noevia-rs <pinned ref>`, and the self-tests to answer `ok` (each container has a unique name and a `noevia.diary-prov=<run-id>` label

## Deployment and release operations > Overlay releases > Diary overlay (3/3)
_source: docs/deployment.md_

and a 120 s deadline `CHECK_DIARY_TIMEOUT`; every docker call has its own 10 s deadline; on exit, a deadline or a signal the script sweeps the run label with `docker ps -aq --filter label=…` and `docker rm -f`, repeating over about 10 s after an abnormal end so a pending create is caught, and exits non-zero naming any container that remains); run the same script by hand on an image built from the `Dockerfile`.
`NOEVIA_RS_REF` and `NOEVIA_RS_SHA256` together in `release/versions.lock`, `deploy/egress-proxy/Dockerfile` and
every noevia-services Dockerfile (`bin/repin-services.sh` does the services side); CI fails if one differs.

## Deployment and release operations > Overlay releases > Document extraction app-only overlay
_source: docs/deployment.md_

### Document extraction app-only overlay

Use this flow only when the document extraction service's Python app files changed and its native binary, dependency locks and downloaded models did not. The overlay starts from the document extraction image that is currently running and replaces exactly the app files that the production image copies into `/app/`. The whole overlay is these two lines:

```Dockerfile
FROM <running-document-extraction-image>
COPY engine.py isolated_worker.py /app/
```

The file list must match the final `COPY <files> ./` in the production stage of the document extraction service's `Dockerfile` in the noevia-services repository. Since #1071 the Python HTTP server (`server.py`) and its supervisor (`isolation.py`) are no longer in that list: the native server in the image is the only owner. Since the extraction policy moved to the native server, `engine.py` (the engine calls only) replaced `extract.py`, and `selftest.py` and `synthetic_pdfs.py` became `noevia-docling selftest` and `noevia-docling synthetic-pdfs`: the new binary asks for `engine:raw`, so it needs `engine.py`, which arrives with the image rebuild that brings that binary. Overlaying the new list onto an image with an older binary is harmless: that binary still asks for `extract.py`, which the overlay does not delete. An overlay does not delete files, so an image overlaid from one that still carries them keeps two unused files; nothing starts them. The native binary itself changes only with a rebuild, not with this overlay. A services test, `test_overlay_docs_list_exactly_the_files_the_dockerfile_copies_to_app` in `docling/test_requirements_pinned.py`, enforces that this line lists the same files, so a change to that Dockerfile line must update this one in the same change. Qualify the resulting image before activating it, as for any overlay.

