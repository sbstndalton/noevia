# noevia roadmap

High-level guide to where the codebase lives, what is current, and what is next.

## Where status is kept

- **Direction and priorities:** this file (high-level only).
- **Shipped changes:** [changelog.md](changelog.md) and git / pull request history.
- **Active work and bugs:** GitHub issues, pull requests, and
  [milestones](https://github.com/sbstndalton/noevia/milestones).
- **Archived earlier plans (through October 2026):** [roadmap-history.md](roadmap-history.md).
- **Private operational plans and records:** kept outside this public repository.

## Where the code lives

The October 2026 multi-repo split ended on **2026-11-28** when the web client, server,
sidecars, and Rust workspace were consolidated back into this monorepo with full history
([monorepo-consolidation.md](monorepo-consolidation.md), `NOEVIA_LAYOUT=monorepo` in
`release/versions.lock`):

| Path | Role |
| --- | --- |
| `web/` | React client |
| `core/` | Node server, shared `contracts/`, and `code-sandbox/` |
| `services/` | Python sidecars (`diary`, `docling`, `laya`, `model-manager`, `ocr`) |
| `rs/` | Rust server and workspace crates |
| `deploy/`, `build/`, `docs/` | Compose definitions, release/image tooling, documentation |

Only the macOS client remains in a separate repository (`sbstndalton/noevia-macos`).

## Current

- **Core self-hosted workspace:** Multi-user local-first chat, projects with file sources
  and retrieval, private Markdown Diary (including conversation mode), MCP plugins and
  skills with per-write approval gates, local model management and routing, and Rust server
  and service components.
- **Novie's section:** An opt-in dedicated section inside Noevia for Novie — a passkey-gated
  personal assistant chat with status visibility and proactive messages she can initiate
  first.
- **Owner's live and next instances:** The current app remains live for everyday use with
  targeted repairs and UI refinements designed to carry forward, while the next-generation
  workspace is being brought up as a self-hosted instance for the owner before any cutover.
- **Code mode:** Sandboxed coding tasks run in the current app, while the next-generation
  coding and workspace backbone is moving to a T3-based architecture.

## Next

1. **T3-based code mode and workspace backbone:** Fork and adapt T3 Code (with attribution)
   as the new backbone, keeping Noevia's core features and Rust components where they fit,
   and run it on a self-hosted instance for the owner ahead of cutover. Contribute upstream
   fixes back as pull requests where appropriate.
2. **Novie across modes:** Bring one continuous Novie experience across chat, code, general
   assistant, and the Diary — including proactive outreach, expanded searchable memory,
   optional mail reading (with human confirmation before sending), and integration into the
   T3-based chat and workspace.
3. **Current app repairs and polish:** Keep the live app reliable with focused bug fixes and
   UI polish that carries over cleanly to the new backbone.
4. **Monorepo cleanup and Rust progress:** Finish porting remaining inactive split-repo
   workflows under `web/.github/`, `core/.github/`, and `rs/.github/` into root workflows,
   and continue maturing Rust components where they simplify operations.

## Needs the owner

- Approving cutover from the current app to the new self-hosted instance for the owner.
- Enabling opt-in integrations (such as mail, external model providers, or Novie features)
  and choosing maintenance windows for live updates.
