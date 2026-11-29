# Noevia UI v2: Phase 1 shell

The five-surface shell from the UI council (OPUS-DESIGN-SPEC, NEON-ARCHITECTURE-PLAN Phase 1):
Chat, Agents, Projects, Diary and Engine. It uses static preview data from `data/mock.ts` and
makes no API calls.

- `npm run dev:v2` serves it at http://localhost:5174/ui-v2.html (there is a hash route per surface: `#/agents`, `#/engine`…).
- `npm run build:v2` writes `dist-v2/`, and `npm run preview:v2` serves that build.
- `npm run lint:v2` enforces the spec's ⚙ rules: one token file, no literals, arbitrary values,
  z-index, hand-rolled overlays, blur/glass, `transition: all` or `100vh`.

**Isolation from the legacy build:** the shell has its own Vite config (`vite.v2.config.ts`), so `npm run build`
and the shipped image do not change. Tailwind reaches only `src/v2` (`tokens.css` imports it with
`source("./")`).

**Layout:** `tokens.css` holds every value. `components/ui/` holds the shadcn-style primitives (Radix and
Vaul). `shell/` holds the rail, the topbar and inspector layout, the mobile tab bar and the settings
dialog. `surfaces/` holds one file per surface.

## Unfinished features (2026-11-29)

Nothing that looks real but does nothing is shown to a normal user. Settings > Advanced (administrators only) has
**Show unfinished features**, stored as `noevia.v2.showUnfinished`, **off by default**. One hook, `useShowUnfinished()`
(`lib/unfinished.tsx`), reads it; the rules for which surfaces and quick actions exist live in
`lib/unfinished-model.ts` (pure, unit-tested). With it off: Agents shows only the live code tasks, the tools list and,
when `/api/agents/*` answers, the feed and runs; the sample composer, run, access rules, connectors, routines, outputs,
remote browser, Vault, the Diary preview and the Chat | Agent segment are hidden. With it on, today's labelled `Sample` and
`Preview` screens come back. Audit and plan: `docs/qa/v2-placeholder-audit-2026-11-29.md`, `docs/qa/v2-ia-proposal-2026-11-29.md`.
Tests: `tests/client/v2-unfinished.test.cjs`.
