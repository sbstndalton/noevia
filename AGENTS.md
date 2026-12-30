# noevia agent entry point

Read [docs/roadmap.md](docs/roadmap.md) for current direction and next priorities, and
[docs/agent-brief.md](docs/agent-brief.md) for architecture notes and hard "do not" rules
(older docs may still refer to pre-consolidation paths). For shipped changes and active
work, check [docs/changelog.md](docs/changelog.md), git/PR history, and GitHub issues;
private operator plans and deployment records live outside this public repository.

## Where the code lives

Since the monorepo consolidation on 2026-11-28 ([docs/monorepo-consolidation.md](docs/monorepo-consolidation.md)),
the five web and platform repositories are one repository again (`NOEVIA_LAYOUT=monorepo`
in `release/versions.lock`, with no cross-repo component pins; every release and image
builds from this repo alone):

- `web/` — React client (formerly `noevia-web` / `apps/web/`)
- `core/` — Node server, shared `contracts/`, and `code-sandbox/` (formerly `noevia-core`)
- `services/` — Python sidecars: `diary`, `docling`, `laya`, `model-manager`, `ocr` (formerly `noevia-services`)
- `rs/` — Rust workspace (`bins/`, `crates/`, `contracts/`; formerly `noevia-rs`, see [rs/AGENTS.md](rs/AGENTS.md))
- `deploy/`, `build/`, `docs/` — Compose definitions, image/release tooling, and documentation

Only the macOS client remains in a separate repository (`sbstndalton/noevia-macos`). CI
refuses re-adding retired paths (`apps/web/`, `services/code-sandbox/`, `clients/macos/`).

## Operations and compatibility

- [DEPLOY.md](DEPLOY.md) and [cowork.setup.json](cowork.setup.json) describe generic fresh
  installs. For existing installations, combine [docs/deployment.md](docs/deployment.md)
  with the operator-owned local runbook. Saved Compose Manager configuration may differ
  from fresh-install examples; keep its private paths and state outside version control.
- Cowork-prefixed identifiers are intentional compatibility contracts. Do not rename env
  vars, images, containers, cookies, state paths, or storage keys.
- Preserve tenant isolation and all three write-approval actions. Never send prompts to the
  real diary or modify its corpus for testing; use synthetic fixtures and mocked tools.

## Public repository privacy

Keep personal names and associations, private hostnames/IPs, personal filesystem paths,
real account/project/source examples, and deployment inventories out of new public code,
documentation, examples, issues, comments, and PR text. Use synthetic examples, generic
placeholders, or configurable values. Preserve required third-party attribution.

Keep actual installation details only in private local configuration or documentation that
is verified ignored and untracked. Preserve runtime functionality and compatibility contracts;
this rule does not authorize a blanket rewrite, deployment, access change, or history rewrite.

## UI gates

Binding for every web UI change. Changes to wording or translations only are exempt.

1. **Polish loop.** At least three rounds of screenshot, critique and fix (four or more for a new or reworked surface) at 1280x720, 1440x900, 390x844, 568x320 and 820x1180 with touch. The pull request shows before, round 1 and final.
2. **Walkthrough.** A model drives a real browser toward plain-English goals on a synthetic account, with no selectors and no deep links (`web/qa/cu/`). Run the goals the change touches.
3. **UX blocker.** A core action two or more submenus deep, split across places a person would not connect, a dead end, or more than two clicks of hunting. File it with the `ux-blocker` label; passing layout or contrast checks does not waive it.
4. **Picking a model or provider** takes one or two clicks, in one flat list, in any chat.
