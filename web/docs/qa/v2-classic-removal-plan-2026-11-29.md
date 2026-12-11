# Removing the classic UI: staged plan, 2026-11-29

Branch `v2-novice`, first written at tip `b29e5b2`. **Re-synced 2026-11-30 to code tip `fde7f68`** after two independent reviews; the section "Removal-day checklist: what is still open" near the end of B3 lists what remains. Nothing in the classic UI was deleted. Companion: `v2-parity-matrix-2026-11-29.md` (what v2 still lacks; row ids such as C7 refer to it).

## Removal done on branch `v2-remove-classic` (2026-11-30)

The classic UI is deleted in one commit (subject "Remove the classic UI: v2 is the only web client"), made on top of `v2-novice` `8cb8890`. Nothing outside this repo was touched: no server route, no data.

**What was removed.** `src/App.tsx`, `src/main.tsx`, all of `src/components/**`, `src/styles/**`, `src/motion/**`, and every helper left at the `src/` root that only classic imported (a reachability check from `src/v2/main.tsx` through `src/v2` and `src/shared` found no other user; 251 files under `src/`, about 36 000 lines). Also `index.html`, `vite.config.ts`, `public/theme.js`, the `motion` dependency, `scripts/logo-geometry.cjs`, `scripts/icon-tone-audit.cjs`, about 180 classic-only tests in `tests/client`, and all classic browser scripts in `qa/` (about 480 files with the screenshots). `src/` now holds `v2/`, `shared/` and `global.d.ts`.

**What stayed.** `src/v2/**`, `src/shared/**`, `contracts/`, `public/` (manifest, icons, `v2-boot.js`, `layout-mode.js`, `viewport.js`), `ui-v2.html`, `vite.v2.config.ts`, `scripts/lint-design.cjs` (clean; its tests stay), `scripts/lint-v2.cjs`, `qa/v2-stub-server.cjs`, `qa/live-proxy.cjs`, `qa/ci-buildhost.sh`, `qa/diary-graph-prototype.cjs` (a test helper).

**Build.** `npm run build` (`scripts/build.cjs`) runs only `vite.v2.config.ts`, which empties `dist/`, then copies `dist/ui-v2.html` to `dist/index.html` (same bytes, assets under `/v2-assets/`), then stamps both (`scripts/stamp-icons.cjs`) and writes `dist/version.json`. `__NOEVIA_BUILD__` comes from `vite.v2.config.ts`. Scripts: `dev` and `preview` serve v2 (`/` is the v2 page); `build:v2` is an alias of `build`; `dev:v2` and `preview:v2` are gone.

**Tests.** Client tests went from 2 539 to 1 460 (all pass). Deleted whole: classic component, screen and style tests, tests of classic-only helpers, classic i18n render checks, `logo-geometry`, `icon-tones`. Rewritten (shared half kept, classic half cut): about 70 mixed files by removing their classic cases, and by hand `approval-card-*`, `chat-export-1471`, `memory-edit`, `transcript-fold-1515`, `logo-calendar`, `search-limits-2399`, `chat-text-search-1450`, `workspace-request-dedup`, `model-kind-and-summary`, `spaces-logic`, `ui-v2-shell`, `v2-fonts`, `lint-design`. New: `qa/v2-smoke.cjs` (real Chrome against the stub: `/` and `/ui-v2.html`, sign-in, chat home, Settings, hard reload, manifest, fonts), the only script `scripts/qa-ci/run.cjs` runs; `skip.txt` lists the two dev tools.

**Rollback (one command).** `git revert <removal sha>` on `main` (restores classic, its tests, `index.html`, `vite.config.ts`, the old build). Or build from `v2-novice` / the `classic-final` tag. The last build with classic can also be put back by moving the release symlink (section "Rollback: keep a tagged release").

**Left for the server and release side (not in this repo).**
1. Serve `ui-v2.html` (or `dist/index.html`, identical) at `/` and for the old classic paths (keep old paths redirecting); `/v2-assets/*` immutable; the old `/assets/*` no longer exists (an old cached page asking for it gets the stale-shell reload).
2. `/version.json` and `/api/ready` stay `no-store`; keep `/viewport.js`, `/layout-mode.js`, `/v2-boot.js` and the manifest served.
3. `/device` only when native client sign-in is on.
4. noevia's `build/web.Dockerfile` already runs `npm run build` and reads `dist/version.json`; nothing to change there. `tests/workflow/web-image-context.test.cjs` still needs the noevia-shaped workspace to pass (it did not pass in a bare checkout before this change either).
5. The classic i18n catalogue segments under `src/shared/i18n/` (assistants, customise, diary, models, projects, settings) are now loaded by no classic screen; trimming them is the separate catalogue clean-up (row I10), left out of this commit to keep it a pure deletion.

## In plain words

The owner has ordered that the old (classic) screen be **removed** once the new (v2) screen does everything it did. This plan says how to do that without breaking anyone's day, in small steps, each with a test that must pass and a way back.

The short version:

1. First close the gaps listed in the matrix (46 of the 131 rows block removal; 7 more are the owner's decision). This plan does not do that work; it only says when it counts as done.
2. Then make v2 the page people get at the normal address, while classic stays reachable by a switch for one release. This is the smallest safe first step, and it can be done to the owner's own browser first, before anyone else sees it.
3. Wait and watch for a release. If nothing breaks and nobody uses the switch, ask the owner for a written yes.
4. Only after the owner's yes: stop serving classic, then delete its code, then clean the server.

Nothing is deleted until step 4, and the last release that still has classic stays on the server so it can be put back by moving one link.

**Decisions the owner must make (nothing is assumed):**

1. Ten languages or English only for v2 (matrix A11). **Done on 2026-11-29 (G15a, G15b, G15c):** every v2 screen that shows text is in all ten languages, and the test `v2-i18n.test.cjs` fails if any file under `src/v2` gains an English sentence (outside the listed admin-only sample screens). What is left is not a language decision but the classic catalogue (row I10).
2. Which of these does he use: Spaces, Assistants, Customise (skills and tool servers), Code tasks, Research, the browser tool, chat organising (suggested projects and tags). Each "no" removes a large piece from the blocker list.
3. How long the "classic switch" stays after v2 becomes the default (proposed: one release, at least 14 days).
4. The final yes to delete (stage 3). Agents must not infer it.

---

## (a) Preconditions

All must hold before stage 1b (v2 becomes the default for everyone). Stage 1a (opt-in for the owner only) needs only P1 items A1, A3, A4 and a green CI, so the owner can start testing early.

| # | Precondition | How it is checked |
|---|---|---|
| P1 | Every parity blocker in the matrix is DONE, or waived by the owner in writing (the waiver list is copied into the removal PR). Today: 34 firm and 12 conditional blockers, 7 owner decisions | Recount the matrix: zero rows with "YES" that are not DONE. The conditional ones (A6, B10, B11, C11, C13, C27, D6, D9, E6, E7, G12, H3) are checked against the live server first (section C, check 9) |
| P2 | The 16 places where v2 sends people to classic are rewired (matrix section K) | `grep -rniE "classic" src/v2 --include='*.ts' --include='*.tsx'` returns only comments. Delete the four untracked `src/v2/*.conflict1` files first (Nextcloud sync leftovers; they would fail this grep) |
| P3 | v2 has its own safety net. Today: 4 unit-test files and no browser tests for v2 in CI (the 2 `qa/` files named v2 are dev tools). Classic has 352 unit-test files and 385 browser scripts (163 of them run in CI; 222 are skipped there, `scripts/qa-ci/skip.txt`) | See "What replaces the tests" below. Gate: `qa/ci-buildhost.sh <branch> --browser` green with the new v2 browser suite in it |
| P4 | Old links keep working (see "Old addresses" below) | Unit test of the path map; browser test that opens each old path signed in and signed out |
| P5 | The owner has used v2 for real work on his phone and on his computer, including every area he uses, for the soak period, and has said it is good enough | Written message from the owner. A QA-member click-through (the PB27 style, `scratch-v2-qa/live-pb27/REPORT.md`) is also done after each deploy, but it does not replace the owner |
| P6 | Rollback is ready: tags and the last classic release kept (below) | Overseer confirms the folder and image exist |
| P7 | The overseer's server checks in section C are done and their answers recorded | A short note in the handoff folder |
| P8 | The owner's explicit yes to delete, in his own words, in the thread. Required only for stage 4 onward | Quote the message in the removal PR |

### How v2 becomes the page at `/`

Today the server answers `/` with the classic `index.html`, and v2 lives at `/ui-v2.html` with its own hash routes (`#/chat/<id>`, `#/projects/<id>`, `#/engine/<tab>`, `#/agents/<tab>`; `src/v2/shell/routes.ts`). Both builds already sit in the same `dist/` (`scripts/build.cjs:44`; classic assets in `/assets/`, v2 assets in `/v2-assets/`, so they never collide).

Proposed mechanism, no change to classic code at all:

- The server decides which HTML file to answer with, for `/`, `/index.html` and every path it already treats as "the app" (the list in `server/spa-routes.cjs`, per `src/routes.ts:6` and `docs/changelog.md:2786`): a per-browser **cookie** `noevia-ui` (`v2` or `classic`) wins; otherwise a server setting `UI_DEFAULT` (`classic` now, `v2` at stage 1b) decides.
- `GET /ui/v2` and `GET /ui/classic` set the cookie and redirect to `/`. These are the "classic at `/classic`" switch asked for in the brief. It cannot be a true sub-path, because classic reads its place from the real address (`src/routes.ts` `parsePath`), so `/classic/c/<id>` would read as junk and open a new chat.
- v2's account menu item "Classic Noevia" (`src/v2/shell/Rail.tsx:382`, today `window.location.href = '/'`, which becomes a loop when v2 owns `/`) is changed to `/ui/classic` for the soak period, then removed at stage 4.

### Old addresses and bookmarks

**Built 2026-11-29 (G10).** The server answers every old path with the v2 page (so nothing 404s). `src/v2/lib/entry-routes.ts` `entryAction(location)` is the pure function the plan asked for (named `entryAction`, not `legacyPathToHash`: it also decides `/device`, the preview address and the notice). `src/v2/main.tsx` runs it once before anything renders and rewrites the address with `history.replaceState`; it is a module, not an inline script, because the server's content-security policy is not known (section C, check 4). It keeps `?invite=` and `?recovery=` (matrix B5, B6) and drops every other query item. Because the address is rewritten before the sign-in screen, a signed-out visitor signs in and then lands where the link pointed (no separate return-path code is needed). Tested in `tests/client/v2-entry-routes.test.cjs` (11: the whole table row by row, junk and hostile paths, the query rules, parity with classic's own `matchPath` while it still exists, and through the shell). Real Chrome (`scratch-v2-qa/sonnet-g10/entry.cjs`, QA stub, which answers old addresses with the page): every row below at 1280 px.

| Old address | New address | Note |
|---|---|---|
| `/`, `/index.html`, `/chat` | `/` (v2 chat home) | `/` itself is kept as it is |
| `/c/<id>` | `/#/chat/<id>` | |
| `/p/<id>`, `/p/<id>/chats`, `/p/<id>/new`, `/p/<id>/sources` | `/#/projects/<id>` | project page: its chat box starts a chat there, the Context card holds the sources |
| `/p/<id>/research`, `/p/<id>/browser` | `/#/projects/<id>` | until D8, D10 exist |
| `/p/<id>/code`, `/code` | `/#/agents/tasks` | until D9, H3 exist |
| `/projects` | `/#/projects` | |
| `/models`, `/models/<model>` | `/#/engine` | the per-model deep link is lost (A1) |
| `/diary` | `/#/diary` | |
| `/archived` | `/#/archived` | a one-shot command: opens chat home with the archived list, then the address becomes `/#/chat` |
| `/settings`, `/settings/<section>` | `/#/settings/<page>` | a one-shot command: opens that Settings page (`appearance, keyboard, notifications, profile, security` go to Appearance or Account as listed in `entry-routes.ts` `SETTINGS`; `personalization` to Assistant; `memory`; `data` to Your data; `diary, connectors, providers` to Integrations; `users` to Members; `address` to Web address; `features, experimental`; `backups`), then the address becomes `/#/chat`. `usage` goes to `/#/engine/usage`, `machines` to `/#/engine/machines`, `models, status, capabilities` to `/#/engine`. Classic's own aliases (`general, language, shortcuts, instructions, account, archived`) apply first. A page an account is not offered (an administrator page for a member) opens the first page |
| `/customise`, `/customise/<tab>`, `/customize`, `/plugins` | `/#/settings/integrations` | |
| `/spaces`, `/spaces/<space>`, `/spaces/<space>/<page>` | `/#/spaces`, `/#/spaces/<space>`, `/#/spaces/<space>/<page>` | built 2026-11-29 (matrix H1, group G11); a server without the Spaces routes lands on chat home with a one-line notice |
| classic's address under the old name (see `src/shared/legacy-assistant-names.ts`): the list and `<id>` | `/#/assistants`, `/#/assistants/<id>` | built 2026-11-29 (matrix H2, G11); the old segment is renamed in place and replaces the history entry, also when it is pasted into an open tab; same notice where the server has no assistant routes |
| `/device?code=...` | stays a real page: v2 renders the approval page (matrix A6) | only while native sign-in is on |
| `/ui-v2.html[#...]` | kept as it is today; `/` with the same hash once the server serves this page at `/` (`servedAtRoot`, off until stage 1b; keep one release) | the preview link testers use today |
| any other path | `/` | classic reads any junk path as a new chat |

Not done: Settings pages have no address of their own after they are opened (matrix G18); the `#/settings/<page>` and `#/archived` addresses are commands that put the address back to chat home.

### Rollback: keep a tagged release

- Tag `classic-final` on the `noevia-web` commit and on the `noevia` integration commit of the **last release that still contains classic and v2 together**, before stage 1b.
- Releases are folders `/mnt/docker/appdata/cowork/releases/<sha>/` with a `current` symlink (`noevia-application/docs/deployment.md:356,470,484`): putting classic back is `ln -sfn releases/<that sha> current` plus the guarded web recreate in that file. Keep that folder and its web image for at least two releases after stage 4. Never `docker prune` (the 2026-10-15 incident).
- Cheaper, instant rollback during stages 1 to 3: set `UI_DEFAULT=classic` (or the browser's cookie) and restart web. No deploy.
- After stage 5 (code deleted) the only rollback is the tagged release. That is why stage 4 (stop serving) comes a release before stage 5 (delete).

---

## (b) Inventory: what is classic-only and what stays

Method: I followed every relative import from `src/v2/main.tsx` through the whole source tree (script, run at `b29e5b2`). Everything reached is shared; everything else under `src/` is classic-only. The server (`server/`) is not in this checkout.

### B1. Delete after parity (classic-only)

| What | Files | Size | Notes |
|---|---|---|---|
| `src/App.tsx` (router and shell), `src/main.tsx` (entry), `index.html`, `vite.config.ts` | 4 | 140 KB, 2 282 lines for App | `main.tsx` also renders `/device`; `vite.config.ts` has the build stamp `__NOEVIA_BUILD__` v2 does not yet have (matrix A3). `tsconfig.json` lists `vite.config.ts` |
| `src/components/**` classic-only | 167 of 179 files | 1.60 MB | Whole folders: `models/` (26 files, 349 KB), `code/` (11), `spaces/`, `assistants/` (v2 now has its own Spaces and Assistants screens, G11; the pure modules they share with classic must be moved to `src/shared` first: `spaces-api`, `specialists-api`, `spaces-limits`, `spaces-format`, `page-autosave`, `page-drafts`, `assistant-form`, `area-gate`, `space-page-search`, and `components/DiaryModal`'s `MarkdownPreview`), `plugins/`, `research/`, `browser/`, `connectors/`, `machines/` (except `api.ts`), `offsite-backup/`, `personalization/`, `features/`, `data/`, `shortcuts/`, `device/`, `web-address/`, `notifications/` (except `notify.ts`), `diary-graph/`, plus 76 top-level components (`ChatView`, `Sidebar`, `ProjectView`, `DiaryView`, `SetupWizard`, ...) |
| Top-level helper modules | 114 files | 475 KB | Named in the matrix, section I (`chat-frame`, `folder-import`, `diary-*`, `context-meter`, `open-approvals`, `sidebar-*`, `spaces-*`, ...) |
| `src/styles/**` | 20 files | 891 KB, about 8 000 lines | v2 imports none of it (`src/v2/main.tsx`). **Keep** `src/styles/system/fonts/*.woff2` (3 files, 255 KB) and `fonts.css`: see B3 |
| `src/motion/` | 2 files | 16 KB | Only user of the `motion` package |
| `public/theme.js`, `layout-mode.js`, `viewport.js` | 3 | 8.5 KB | Loaded only by `index.html`. v2 would need an equivalent of `theme.js` (matrix A4) |
| `scripts/lint-design.cjs`, `icon-tone-audit.cjs`, `logo-geometry.cjs` | 3 | 38 KB | Classic design lint and logo audits; their tests `lint-design.test.cjs`, `logo-geometry.test.cjs`, `icon-tones.test.cjs` go with them. `npm run lint:design` goes |
| Tests `tests/client/*` | about 172 delete, about 45 keep, about 135 need a per-test look (of 352) | 2.2 MB in total | See "What replaces the tests" |
| Browser scripts `qa/*.cjs` | 383 of 385 retire (2 dev tools stay) | 13 MB with `qa/shots` (97 tracked screenshots, 9 MB) | Keep `qa/ci-buildhost.sh`, `qa/v2-stub-server.cjs`, `qa/live-proxy.cjs`, and whichever scripts are ported |
| `scripts/qa-ci/skip.txt` | 1 | 222 entries | Rewritten for the new suite; its own rule fails any entry whose script is gone |
| Dependency `motion` in `package.json` | | | Remove with `src/motion/`. Keep `@simplewebauthn/browser` (needed by matrix B2, B8) and `katex` (math in chat, via `MathSpan`) |
| `package.json` scripts `dev`, `build`, `lint:design` | | | `build` becomes the v2 build; `dev:v2`, `build:v2`, `preview:v2` are renamed. `scripts/build.cjs` is rewritten (its `NOEVIA_SKIP_V2` switch goes) |
| `src/i18n/**` | 88 files | 3.19 MB, 42 553 lines | Not deletable yet: `src/api.ts:28` and `user-preferences.ts` import `t`. After removal v2 references 5 keys (`Chat.tsx:191-193,345`, `use-chat.ts:227`). Decision A11: v2 now has its own catalogues in `src/v2/i18n/` (about 2 840 strings in ten languages, G15a to G15c), so the shared set only needs to cover what shared helpers still read. **Why v2 still loads the classic catalogue (about 29 kB for German, after first paint) and what blocks stopping it:** `startLanguage()` calls `startInterfaceLanguage()` because these shared modules call classic `t()` and are used by classic and by v2: `shared/api.ts` (1 key, `chat.failure.stillFinishing`), `shared/source-status.ts` (13 keys, the upload stages and extraction notes; also used by `useRefreshNote.ts`), `shared/toolbox-copy.ts` (`toolbox.*` and `tools.reason.*`), `shared/chat-labels.ts` (about 18 keys: the effort line, paused reasons, route names, wait lines), `shared/failure-copy.ts` (the failed-reply sentences), `shared/markdown-preview.tsx` (9 `diary.markdown.*` keys), `v2/data/use-chat.ts` and `v2/components/ToolsMenu.tsx` (call `sharedT`) and `v2/shell/AdminPanes.tsx` (`classicT`). Moving them means giving each shared function a translator argument (or a v2 copy) and keeping the classic tests (`*-copy-*`, `status-line-*`, `wait-line-*`, `failure-*`) green; it is mechanical but touches about ten shared files that classic still compiles, so it is left for the removal itself (when classic goes, `shared/i18n` is cut down to these keys and `startInterfaceLanguage()` is dropped) |
| Docs | | | `README.md` (classic dev instructions), `docs/design/*` where it describes classic; the v2 docs in `docs/qa/` stay |

Total classic-only code: **323 files, 3.08 MB, about 41 000 lines** of TypeScript, TSX and CSS (167 components, 114 helpers, 20 stylesheets, `App.tsx`, `main.tsx`, 20 i18n files), plus the test and QA files above and up to 3 MB more of translations.

### B2. Shared: must stay (or move) because v2 imports it

v2 imports 29 modules from outside `src/v2` directly (116 files once their own imports are followed: 3.4 MB, of which 3.1 MB is translations pulled in by `i18n`). A grep gate for the move: `grep -rn "from '\.\./\.\./" src/v2` shows them.

| Shared module | Used by (v2 file) | Plan |
|---|---|---|
| `api.ts` (59 KB), `types.ts` | most of v2 | Stay. Move to `src/shared/` in stage 5a. `api.ts` also holds the classic-only functions listed under (c); delete those with their last caller |
| `request-cache.ts`, `model-reads.ts`, `settings-data.ts`, `account-session.ts`, `account-device-state.ts`, `api-contract.ts`, `last-view.ts`, `chat-drafts.ts`, `page-drafts.ts`, `model-system.ts`, `toolbox-copy.ts`, `variant-cap.ts` | pulled in by `api.ts` | Stay with it. `last-view.ts`, `chat-drafts.ts`, `page-drafts.ts` are pulled only through `api.ts`/`account-device-state.ts` clean-up; v2 does not use them yet (matrix A2, C23 would) |
| `user-preferences.ts` | `Composer.tsx`, `SettingsPanes.tsx` | Stay (account preferences: send key, notifications, locale) |
| `chat-archive.ts`, `chat-export.ts`, `chat-move.ts` | `Rail.tsx` | Stay |
| `response-style.ts`, `memory-edit.ts`, `components/data/readExport.ts` | `shell/AssistantPane.tsx`, `MemoryPane.tsx`, `DataPane.tsx` (added 2026-11-29 with G2, G3, G5) | Stay. `response-style.ts` builds the text the model is told (a server test pins it to `server/account-instructions.cjs`); `readExport.ts` is a pure ZIP/JSON reader. `readExport.ts` sits under `components/` so it must move out (for example to `src/shared/`) before `components/**` is deleted |
| `chat-save.ts`, `list-save.ts`, `request-cache.ts` | `data/workspace.tsx` | Stay |
| `applied-writes.ts`, `chat-labels.ts`, `chat-title.ts`, `failure-copy.ts`, `regenerate.ts`, `tool-call-state.ts`, `tool-catalogue.ts`, `transcript-merge.ts`, `transcript-variants.ts`, `interrupted-reply.ts` (via `api.ts`) | `data/use-chat.ts` | Stay (the chat engine v2 is built on) |
| `source-chips.ts` | `Chat.tsx` | Stay |
| `model-display-name.ts`, `model-kind.ts` | `ModelPicker.tsx`, `SettingsPanes.tsx` | Stay |
| `diary-data.ts`, `diary-markdown.ts` | `Diary.tsx` (and `DiaryModal`) | Stay |
| `diary-workspace.ts` (`readFile`, `writeFile`, `listFiles`, `diaryRequest`, `invalidateFileListings`, `randomSessionId`, `DiaryRequestError`), `diary-storage-poll.ts`, `diary-local-graph.ts`, `diary-file-search.ts`, `diary-markdown.ts` (added 2026-11-29, G12) | `data/diary-api.ts`, `lib/diary-files-model.ts`, `surfaces/DiaryEditor.tsx`, `DiaryFiles.tsx`, `DiaryFileEditor.tsx`, `DiaryLinks.tsx`, `DiaryStorage.tsx` | Stay; move to `src/shared/`. `diary-workspace.ts` also holds classic's browser-folder half (`scanLocal`, `saveLocal`, `syncFileChange`, `directoryPicker`); split that out and delete it with classic unless the owner wants the browser-folder Diary in v2 (matrix E11). `request-cache.ts` (already listed) is pulled in by `listFiles` |
| `project-files.ts` (`filesAfterRemoval`), `components/features/*`, `sources.ts` (`fileToBase64`, via `project-uploads`), `types.ts` | `surfaces/DiaryExtras.tsx` (via the project upload helpers, G12) | Stay with the rest of the project helpers |
| `markdown-image.ts` | via `DiaryModal` | Stay |
| `i18n/**` | `api.ts`, `failure-copy`, `toolbox-copy`, `use-chat.ts` (the continue prompt), `AdminPanes.tsx`, `main.tsx` (`startInterfaceLanguage`) | Stay until the shared helpers above take a translator or get v2 copies (A11 phases A to C moved every v2 screen's own strings into `src/v2/i18n/`); `src/v2/i18n/` itself imports only `core.ts` (locale rules, `interpolate`) and `user-preferences.ts` |
| `components/DiaryModal.tsx` (24 KB) | `Chat.tsx:23`, `Diary.tsx` for `MarkdownPreview` | **Move** `MarkdownPreview` (and its helpers) to `src/shared/markdown.tsx`. The rest of `DiaryModal` is classic-only |
| `components/MathSpan.tsx`, `CloseButton.tsx`, `ShellIcon.tsx`, `icons/Icon.tsx`, `icons/accents.ts`, `icons/lucide.ts` | via `DiaryModal` | `MathSpan` moves with the markdown. The other four exist only because `DiaryModal` imports them; they can go once it is split |
| `components/RouteControls.tsx` | via `transcript-variants.ts:16` (`isRouteTarget`) | **Move** `isRouteTarget` into `transcript-variants.ts` or a shared file; the rest of `RouteControls` (classic buttons) goes. A shared helper must not import a classic component |
| `components/code/api.ts`, `components/code/active-tasks.ts` | `Agents.tsx:43`, `data/active-tasks.tsx` | Move to `src/shared/code/` |
| `components/machines/api.ts` | `Engine.tsx:21` | Move to `src/shared/machines-api.ts` |
| `chat-organise.ts`, `chat-frame.ts`, `sidebar-search.ts` (added 2026-11-29, G9) | `shell/Rail.tsx`, `components/ChatLinks.tsx`, `components/FrameChips.tsx`, `data/chat-frame.ts` | Stay (pure; the tag tree, `#tag` filter, frame draft and links) |
| `chat-mode.ts`, `context-meter.ts`, `skill-pin-store.ts` (added 2026-11-29, G9) | `surfaces/Chat.tsx`, `data/use-chat.ts`, `data/context-meter.ts`, `lib/context-model.ts`, `components/ModeSwitch.tsx` | Stay (pure) |
| `components/features/api.ts`, `components/features/useFeatureFlags.ts` (added 2026-11-29, G9) | `data/features.ts`, `data/task-access.ts` | Move to `src/shared/` (the server's feature switches; classic's `App.tsx` reads them too) |
| `components/SkillPinPicker.tsx` (added 2026-11-29, G9) | `surfaces/Chat.tsx` (`useSkillPinOptions`), `components/SkillPin.tsx` (`SkillPinOption`), `components/Composer.tsx` | **Move** the hook, `skillPinOptions` and the option type to `src/shared/`; classic's `SkillPinSelect` is classic-only |
| `components/code/decision-guard.ts` (added 2026-11-29, G9) | `components/TaskCard.tsx`, `surfaces/ProjectCode.tsx`, `surfaces/ProjectBrowser.tsx` | Moves with `components/code/api.ts` |
| `components/research/api.ts`, `components/browser/api.ts` (added 2026-11-29, G13; types and the fetch and post helpers only) | `surfaces/ProjectResearch.tsx`, `surfaces/ProjectBrowser.tsx`, `surfaces/ProjectTabs.tsx`, `lib/research-model.ts`, `lib/browser-model.ts` | Move to `src/shared/research-api.ts` and `src/shared/browser-api.ts`; the panels (`ResearchPanel.tsx`, `BrowserPanel.tsx`), `useResearchAccess.ts`, `useBrowserAccess.ts`, `research.css` and the rest of `components/code/**` (`CodePanel.tsx`, `pipeline.tsx`, `ActiveCodeTasks.tsx`, `useActiveCodeTasks.ts`, `useCodeAccess.ts`, `code-access-state.ts`) are classic-only. v2 re-wrote each screen (`ProjectCode.tsx`, `components/PipelineCards.tsx`, `components/TaskApproval.tsx`, `components/ActiveTasksBanner.tsx`) and imports none of them |
| `code-panel-copy.ts` (added 2026-11-29, G13; pure: `offeredPreparations`, `effectivePreparationId`) | `surfaces/ProjectCode.tsx` | Stay (pure) |
| `components/code/api.ts` also now feeds `lib/pipeline-model.ts`, `lib/code-tab-model.ts`, `components/PipelineCards.tsx` and `components/TaskApproval.tsx` (types and `PLANNER_PREPARATION`) (added 2026-11-29, G13) | as listed | Moves with it |
| `components/code/active-tasks.ts` (`ActiveTask`, `parseActiveTasks`) (added 2026-11-29, G13) | `lib/code-tab-model.ts`, `components/ActiveTasksBanner.tsx` (and `data/active-tasks.tsx`) | Moves with `components/code/api.ts` |
| `components/DiaryModal.tsx` (`MarkdownPreview`) (added 2026-11-29, G13) | `surfaces/ProjectResearch.tsx` (the report), as `Chat.tsx` and `Diary.tsx` | Already on the move list above |
| `components/models/assignments.ts`, `delete-model-sequence.ts`, `mm.ts` (listed here 2026-11-29, G9; used by `data/engine-admin.ts` since the F3/F4 builds) | `data/engine-admin.ts` | Move to `src/shared/models/`; the rest of `components/models/**` is classic-only |
| `components/notifications/notify.ts` | `use-chat.ts`, `SettingsPanes.tsx` | Move to `src/shared/` |
| `contracts/*.json` (`folder-import`, `project-icons`, `project-limits`, `egress-grant`) | read by the server and by classic helpers | Stay (the server reads them). Not classic-only |

### B2a. Shared modules relocated: DONE 2026-11-29 (branch `v2-novice`, group G14)

Stage 5a is finished ahead of time. Every module under `src/` that v2 reaches now lives in `src/shared/`, moved with `git mv` (history kept), with **no re-export shims**: each import in `src/v2`, in the classic code and in the tests names the new path. The old paths in the B2 table above are the "from" side; the "to" side is:

| From | To |
|---|---|
| `src/*.ts` and `src/*.tsx` that v2 reaches (82 files: `api`, `types`, `api-contract`, `request-cache`, `model-reads`, `settings-data`, `account-session`, `account-device-state`, `last-view`, `chat-drafts`, `page-drafts`, `user-preferences`, `chat-*`, `diary-*`, `spaces-*`, `specialists-api`, `assistant-form`, `area-gate`, `page-autosave`, `space-page-search`, `project-files`, `sources`, `folder-import`, `source-*`, `tool-*`, `transcript-*`, `response-style`, `memory-edit`, `stale-shell-guard`, `logo-calendar`, `hemisphere`, `passkey-later`, `code-panel-copy`, ...) | `src/shared/<same name>` |
| `src/i18n/**` (88 files) | `src/shared/i18n/**` |
| `components/DiaryModal.tsx` (`MarkdownPreview`, `splitUrlTail`, `tableEdges`) | `src/shared/markdown-preview.tsx` (the modal itself stays classic) |
| `components/MathSpan.tsx`, `components/icons/**` | `src/shared/MathSpan.tsx`, `src/shared/icons/**` |
| `components/RouteControls.tsx` (`isRouteTarget`, the reason keys) | `src/shared/route-target.ts` |
| `components/SkillPinPicker.tsx` (`skillPinOptions`, `useSkillPinOptions`, `SkillPinOption`) | `src/shared/skill-pin-options.ts` (`SkillPinSelect` stays classic) |
| `components/offsite-backup/GoogleDriveSetup.tsx` (`GoogleState`) | `src/shared/offsite-backup-types.ts` |
| `components/code/api.ts`, `active-tasks.ts`, `decision-guard.ts` | `src/shared/code/api.ts`, `active-tasks.ts`, `decision-guard.ts` |
| `components/research/api.ts`, `components/browser/api.ts` | `src/shared/research-api.ts`, `src/shared/browser-api.ts` |
| `components/machines/api.ts` | `src/shared/machines-api.ts` |
| `components/features/api.ts`, `useFeatureFlags.ts` | `src/shared/features/api.ts`, `useFeatureFlags.ts` |
| `components/models/assignments.ts`, `delete-model-sequence.ts`, `mm.ts`, `orphan-files.ts` | `src/shared/models/` |
| `components/notifications/notify.ts` | `src/shared/notify.ts` |
| `components/data/readExport.ts`, `components/device/device-api.ts`, `components/useRefreshNote.ts` | `src/shared/readExport.ts`, `device-api.ts`, `useRefreshNote.ts` |
| (new) | `src/shared/safe-storage.ts`: every `localStorage` and `sessionStorage` access in `src/v2` and `src/shared` goes through it (blocked storage no longer breaks v2) |

`layout-mode` is not a module: v2 reads `public/layout-mode.js` through its own `src/v2/lib/layout-mode.ts`. `tests/client/src-path.cjs` is how the older source-reading tests find a file that moved.

**Grep gate: run all of these before deleting classic (each must print nothing, and the tests pass):**

```
# 1. v2 and shared import nothing classic (src/v2 files sit one or two folders down, so "../../x" is src/x; "../components" is v2's own)
grep -rnE "from '(\.\./){2}(components|App|main|styles|motion|i18n|api|types)\b" src/v2/surfaces src/v2/shell src/v2/lib src/v2/data src/v2/genui src/v2/components/*.tsx --include='*.ts' --include='*.tsx'
grep -rnE "from '(\.\./){3}[a-zA-Z]" src/v2/components/ui --include='*.tsx' | grep -v "'\.\./\.\./\.\./shared/"
grep -rnE "from '(\.\./)+(components|App|main|styles|motion|v2)\b" src/shared --include='*.ts' --include='*.tsx'
# 2. v2 points nowhere classic (addresses, text, the switch)
grep -rniE "href=.\{?[\"'\`]/(models|settings|\?ui)|ui=classic|\bclassic\b" src/v2 --include='*.tsx' --include='*.ts' | grep -vE "^[^:]+:[0-9]+:\s*(//|/?\*)" | grep -vE "(//|/\*).*classic"
# 3. no raw storage access left in the code that survives
grep -rnE "\b(localStorage|sessionStorage)\b" src/v2 src/shared --include='*.ts' --include='*.tsx' | grep -v "safe-storage.ts" | grep -vE ":[0-9]+:\s*(//|\*|/\*)"
# 4. the tests that hold the same rules
node --test tests/client/v2-no-classic-imports.test.cjs tests/client/v2-no-classic-links.test.cjs tests/client/v2-blocked-storage.test.cjs
```

The searches can print a comment that mentions an old name; the tests are the authority (they read the import paths and strip comments). Delete the stale `*.conflict1` and `*.conflict2` files first: they are copies of old sources and match the searches. After the classic code is deleted, `src/shared` and `src/v2` must still typecheck and build (`npx tsc --noEmit`, `npm run build:v2`): that is the proof nothing else was needed.

### B3. Things v2 needs that live in classic-only places

- **Fonts.** DONE 2026-11-30 (review B1, matrix M6): the three `.woff2` files and their `@font-face` rules are copied into `src/v2/fonts/` and `src/v2/fonts.css`, imported by `src/v2/main.tsx`; the build emits them with hashed names, `font-display: swap`, and `ui-v2.html` preloads only `inter-latin-wght`. `tests/client/v2-fonts.test.cjs` checks the source and the built CSS. **At removal, delete the originals** (`src/styles/system/fonts/` and `src/styles/system/fonts.css`); v2 no longer needs them. The display face stack now names `Source Serif 4 Variable` after Fraunces (which nothing ships), so the Appearance choice "Fraunces" falls back to the same serif classic uses.
- **Icons, manifest, theme colour.** `public/icon*.png/svg`, `apple-touch-icon.png`, `manifest.webmanifest` are shared by design. DONE 2026-11-29 (G10, matrix A4): `ui-v2.html` links them, `vite.v2.config.ts` copies `public/`, `public/v2-boot.js` paints the saved theme first, and `public/layout-mode.js` serves the layout choice. Still classic-only and loaded by nothing in v2: `public/theme.js` (delete with classic). **`public/viewport.js` is no longer classic-only**: since 2026-11-30 (review B5, matrix M7) `ui-v2.html` loads it too, so it stays, along with `v2-boot.js`, `layout-mode.js`, the manifest and the icons.
- **Build stamp and stale guard.** DONE 2026-11-29 (G10, matrix A3): `vite.v2.config.ts` defines `__NOEVIA_BUILD__` like `vite.config.ts`, `src/v2/main.tsx` runs the shared `checkStaleShell`, and `scripts/stamp-icons.cjs` stamps `ui-v2.html` as well as `index.html` and writes `dist/version.json`. Move `stale-shell-guard.ts` to `src/shared/` with the other shared modules.

### Removal-day checklist: what is still open (2026-11-30, from review B)

Done in the review round and no longer on this list: the fonts (B1), the stream events and the automatic source sync (matrix M1, M2), the appearance import (M3), the viewport script (M7), the `/models?section=` mapping (M5) and a top-level error page (M14). What remains, none of it started:

1. **Server (Rust repo):** `/` answers with `ui-v2.html` (and `/v2-assets/*` immutable) once stage 1b flips; `/version.json` and `/api/ready` stay `no-store` for the stale guard on the v2 page; keep `/viewport.js`, `/layout-mode.js`, `/v2-boot.js` and the manifest served (v2 uses all four). Real-iPhone check of the keyboard behaviour before the flip (matrix M7).
2. **`scripts/build.cjs` and CI / `qa/` rewiring:** the build writes classic first and v2 beside it; at removal the v2 build becomes the only build (`index.html` is replaced by `ui-v2.html`), `STAMP_VERSION` and `scripts/stamp-icons.cjs` follow, and `qa/ci-buildhost.sh` stops running the classic browser scripts.
3. **Tests to delete or rewrite:** about 180 files in `tests/client` and 383 scripts in `qa/` describe classic screens (counts at this tip; the split by kind is in "What replaces the tests"). Replace them with the v2 browser suite first, delete after.
4. **Ten `*.conflict*` leftovers** from the file-sync folder sit untracked under `src/v2/` (8) and `tests/client/` (2); delete them, never commit them. Check `git status` for silently reverted files before each commit (the sync once reverted one).
5. **`scripts/lint-design.cjs` token mirror:** its type-scale table mirrors `src/styles/tokens.css` (classic's `--text-*`). When classic's styles go, point it at v2's `src/v2/tokens.css` or retire the rule; `lint:v2` is separate and stays.
6. **Three docs** describe classic and should be archived or deleted at the end: `v2-placeholder-audit-2026-11-29.md`, `v2-ia-proposal-2026-11-29.md`, and the parity matrix once its last blocker is closed. `AGENTS.md` and the README are updated in stage 7.
7. **Originals of what v2 copied:** `src/styles/system/fonts/` and `fonts.css`; delete with the classic styles (stage 5b step 4).
8. **Classic strings still in shared helpers:** `shared/source-status.ts` words one suffix in English ("Previous readable text retained.") and `sourceRefreshFailure` is English; v2 words its own failure line, but the suffix still reaches the skipped-files note in v2 (row M1). Translate the suffix when the classic catalogue is retired.

### What replaces the tests

| Today | Count | After |
|---|---|---|
| `tests/client` that load only files v2 also uses (chat engine, preferences, request cache, tool calls, transcript merge, i18n catalogue, v2 tests) | about 45 (including the 3 v2 files; method: each test's `src/...` references are checked against the shared list) | **Keep.** They test code that survives |
| `tests/client` that load only classic-only files (components, styles, classic helpers) | about 172 | **Delete** with the code. Each deleted one is recorded in the removal PR with the area it covered |
| `tests/client` that touch both | about 46 (list in the working notes: `chat-export-1471`, `source-chips`, `regenerate`, `transcript-fold-1515`, `folder-import-1805`, ...) | Per-test look: keep the half that tests shared code, delete the rest |
| `tests/client` that load code through the Vite helper `tests/client/vite-ssr-server.cjs`, so the file reference is hidden | about 89 | Per-test look (same rule). Many are copy and language checks for classic screens (`*-copy-*`, `locale-*`) and go |
| `tests/client/ui-v2-shell.test.cjs` | 1 | Update: it asserts "the legacy client build is isolated from the v2 shell" (line 83), which stops being true by design |
| `qa/*.cjs` browser scripts, 163 run in CI | 163 | Retire. Replace with a **v2 browser suite** (new, before any deletion): sign in; send, stop, retry, regenerate, edit; project create, edit, file upload; diary write and save; settings round trips; passkey (virtual authenticator); mobile 390 px and desktop 1280 px; old-address redirects. Built on `qa/v2-stub-server.cjs` (374 lines, serves a v2 build with synthetic data) plus one live pass through `qa/live-proxy.cjs` |
| `qa/*.cjs` browser scripts, 222 skipped in CI (they need the real server, a model or an account) | 222 | Retire. Anything the owner still cares about is rewritten as a live click-through item for the QA member (the `noevia-ui-review` skill) |
| `tests/workflow/*`, `scripts/check-boundaries.cjs`, `lint:v2` | | Keep |

### Size of the delete

About 4 files in the root, 167 components, 114 helpers, 20 styles, 2 motion files, 3 scripts, 3 public scripts, about 172 test files (plus about 135 to triage) and 383 browser scripts: roughly 900 files, 41 000 lines of code and CSS, and up to 3 MB of translations. Almost all of it is deletion; the risky part is the moves in B2 (about 12 files).

---

## (c) Server-side bits for the overseer to verify (Rust repo, not in this checkout)

I could not read the server, so every line below is a check, not a finding. The evidence that the thing exists is from the web repo; where I rely on older docs I say so.

| # | Check | Why / evidence |
|---|---|---|
| 1 | The list of paths the server answers with the web page (historically `server/spa-routes.cjs`: `docs/changelog.md:2786,2926`; named in `src/routes.ts:6`). Which HTML file it serves (`index.html`), how it is cached (the stale-page guard says `no-cache` plus ETag for the page and immutable hashed `/assets/*`: `src/stale-shell-guard.ts:1-12`), and whether `/ui-v2.html` and `/v2-assets/*` get the same headers | v2 must be answered at all those paths at stage 1 |
| 2 | A test in the server repo that "keeps the two in step" with `src/routes.ts` (`src/routes.ts:6-7` names `tests/server/routes.test.cjs`) | Deleting `routes.ts` (stage 5) would break that test; it needs updating in the same cycle |
| 3 | `/version.json` served `no-store`; `/api/ready` reads `dist/version.json` (`build/web.Dockerfile` comment `#337`) | v2 needs the same stale guard (matrix A3) |
| 4 | Content-Security-Policy and other headers: `script-src` (classic loads `/theme.js`, `/layout-mode.js`, `/viewport.js?v=3` from `index.html:15-18`), `style-src`, `font-src`, `img-src`, `connect-src`. Live QA already saw the policy block a third-party analytics beacon on every load (`scratch-v2-qa/live-pb27/REPORT.md`, B1) | Decides whether a legacy-address script may be inline (proposal: no, use a module) and whether the manifest and fonts load under v2 |
| 5 | Service worker: none exists in this checkout (`grep -rn "serviceWorker\|sw\.js" src public index.html` = 0). Confirm none is injected by the server or the tunnel/CDN | If one exists it caches the old page and defeats stage 1 |
| 6 | `manifest.webmanifest` (`start_url "/"`, icons) and icon files keep their URLs and MIME types | Installed home-screen apps keep working |
| 7 | `/device` (native app sign-in approval page): served only when `nativeClientAuth` is on, else 404 (`src/main.tsx:35-40`) | Matrix A6, B10 |
| 8 | Endpoints only the classic UI calls. A static scan found **108 of 147** `/api/...` paths in classic that v2 does not reference yet; **47 of 92** exports of `src/api.ts` are classic-only (list below). Do **not** remove any yet: almost all are needed by the parity blockers. Other clients (native apps, WebDAV and Obsidian, MCP clients) may use them too, so a route is only removable when the owner has dropped its feature and the server's own logs show no other caller | See "Endpoints" below |
| 9 | Feature switches on the live server and per account: `nativeClientAuth`, `codeHarness`, `chatFraming`, `routingModes`, `previews` (`src/App.tsx:257-264,1038,2018`; `src/components/features/api.ts`), whether `/api/spaces` and `/api/specialists` answer for the owner's account (`App.tsx:857`), research and browser access (`ProjectView.tsx:132`), `diaryEnabled` | Decides which conditional blockers (matrix) are real |
| 10 | Redirect behaviour for `?invite=` and `?recovery=` (the query must survive the page change) and cookies: any existing cookie named `noevia-ui` | Stage 1 design |
| 11 | A counter or log line for how often the classic page and the old paths are served | The soak gate (stage 2) needs a number, not a guess |
| 12 | After stage 5, the static files the server still mentions for classic (`theme.js`, `layout-mode.js`, `viewport.js`) and any header rules tied to them | Cleanup (stage 6) |

**Endpoints only classic calls** (static scan; the first group is what v2 will need for the blockers, so these stay):

- Sign-in and accounts: `/api/setup/status`, `/api/setup/complete`, `/api/auth/login/passkey/{options,verify}`, `/api/auth/passkeys/register/{options,verify}`, `/api/auth/invitations/accept`, `/api/auth/recovery/complete`, `/api/auth/devices*`, `/api/auth/device/{approve,lookup}`, `/api/profile/{app-passwords,sharing,onboarding,appearance}`, `/api/admin/{users,invitations}`.
- Your data: `/api/account/{instructions,memory,retention,preferences}`, `/api/export/conversations`, `/api/import/conversations`.
- Diary: `/api/diary/{context,exchanges,storage-status,storage-import,workspace-export,workspace-import}`, `/api/diary-connector`, `/api/profile/diary-connectors`.
- Storage and connections: `/api/integrations/storage/{test,file,files,folder,nextcloud/*}`, `/api/connectors/{gdrive/*,nextcloud/policy}`, `/api/providers/*`, `/api/providers/chatgpt/*`, `/api/toolboxes`, `/api/tool-approvals`.
- Admin and models: `/api/admin/{features,decision-settings,offsite-backup/*,web-address*}`, `/api/models/{assignments,autotune/{cancel,resume,settings,untuned},calibration*,capabilities,delete,estimate,evidence*,hardware,idle-unload,inference-budget,presets/reload,prune-missing,reranker}`, `/api/embedding`, `/api/model-manager/*`, `/api/routing-mode/allowed`, `/api/health`, `/api/features`.
- Candidates that disappear only if the owner drops the feature: `/api/spaces*`, `/api/specialists*`, `/api/chat-framing/suggest`, `/api/mcp-keys*`, `/api/mcp-oauth*`, `/api/admin/mcp-directory*`, `/api/plugins/directory`, `/api/projects/:id/{research,browser}` (and `/code` if code is dropped), `/api/auth/device*`, `/api/diary-connector`, `/api/models/{calibration*,evidence*}`.

`src/api.ts` functions only classic calls today (they go with their last caller): `setupStatus completeSetup fetchSession passkeyLoginOptions passkeyLoginVerify passkeyRegistrationOptions passkeyRegistrationVerify acceptInvitation fetchUsers createInvitation setUserDisabled createRecovery deleteUser saveStorage testStorage startNextcloud cancelNextcloud pollNextcloud browseStorage deleteProjectImage projectImageUrl planFolderImport uploadProjectFile deleteProjectFile syncProjectSources createStorageFolder readStorageFile completeRecovery createProvider updateProvider testProvider startChatGptLogin pollChatGptLogin cancelChatGptLogin fetchChatGptModels refreshChatGptModels deleteProvider fetchProviderModels saveAllowedRoutingModes fetchToolboxes setAutoRoles fetchHealth suggestChatFrame startCodeTask`. Note that nearly every one is also a blocker row, so v2 will start calling them; this list shrinks as the matrix closes.

---

## (d) Flags and environment that gate classic versus v2

| Where | Name | What it does today | In this plan |
|---|---|---|---|
| build | `NOEVIA_SKIP_V2=1` (`scripts/build.cjs:44`) | Skips the v2 build; classic only | Deleted at stage 5 (nothing left to skip). Before that, never set it in a release |
| build | `STAMP_VERSION` (`scripts/build.cjs:29`, `vite.config.ts` `define`, `scripts/stamp-icons.cjs`, `build/web.Dockerfile`) | Build id baked into the page and `dist/version.json` | v2 must use it (matrix A3) |
| build | `UI_PROXY_TARGET` (`vite.config.ts`, `vite.v2.config.ts`) | Dev server proxy to a deployed instance | Keep |
| v2, per browser | `noevia.v2.showUnfinished` (localStorage; administrators only; `src/v2/lib/unfinished-model.ts`) | Shows the sample screens | Removed with the sample code (matrix section L) |
| classic, per browser | the layout key (now `noevia-layout-mode`, moved from the old-brand key), `noevia:feature-flags`, the old palette key | Layout override, cached flags, palette | Die with classic |
| server, feature switches | `nativeClientAuth`, `codeHarness`, `chatFraming`, `routingModes`, `previews`, and route presence for Spaces and Assistants | Classic shows or hides pages by these | v2 must read the same flags (`GET /api/features`) where it builds the page; the live state is check 9 |
| server, Agents | `NOEVIA_AGENTS_FEED` (noevia#3423, #3424) | v2-only Agents backend | Unchanged |
| **new, server** | `UI_DEFAULT` = `classic` or `v2` | Which page `/` answers with | Added at stage 1b. Removed at stage 5 |
| **new, browser** | cookie `noevia-ui` = `classic` or `v2`, set by `GET /ui/classic` and `GET /ui/v2` | Per-browser override of `UI_DEFAULT` | Added at stage 1a. Removed at stage 5 |

---

## (e) Stages, gates, sizes

Every stage ends with the same three checks, plus its own: **CI green on the build host** (`qa/ci-buildhost.sh <branch>` and `qa/ci-buildhost.sh <branch> --browser`; the typecheck, `check:boundaries`, `test:client`, `lint:v2` and the build all pass), **browser QA** (the new v2 suite on the stub server), and a **live click-through as the QA member** (sign in, send a message, stop one, create and delete a project, open the Diary, Settings, Engine; at 1280 px and 390 px), as in `scratch-v2-qa/live-pb27/REPORT.md`. Builds and runs go through CI or `n5run`, never the Mac.

| Stage | What happens | Gate (in addition to the three) | Rollback | Size |
|---|---|---|---|---|
| 0 Prepare | Close the matrix blockers by area (several PRs). Add the v2 browser suite. Rewire the 16 hand-offs (matrix K). Extract the shared modules (B2) into `src/shared/` as a pure refactor: both UIs still build. Delete the four `*.conflict1` files. Move the fonts. Add A1, A3, A4 to v2 | Matrix recount: no firm blocker open (or each waived by the owner in writing). `grep -rniE classic src/v2` clean. Tag `classic-final` set on the build you intend to keep rolling back to | Nothing shipped yet | About 30 agent-days of blockers (matrix), 5 more for the v2 browser suite, 1 for the shared-module refactor |
| 1a Opt-in | Server: cookie and the two `/ui/*` switches; `UI_DEFAULT` stays `classic`. v2 serves at `/` for browsers with `noevia-ui=v2` | The owner opens `/ui/v2` on his phone and computer and uses it for his real work. QA-member click-through passes at `/` (not only `/ui-v2.html`) | Delete the cookie (or `GET /ui/classic`) | M (server about half a day, v2 small) |
| 1b Default flip | `UI_DEFAULT=v2`. "Classic Noevia" menu item points at `/ui/classic`. Classic is unchanged and still shipped | Owner says go (message). Old-address test passes for every row of the map. Overseer checks 1 to 12 recorded | `UI_DEFAULT=classic` and restart web (minutes, no deploy) | S |
| 2 Soak | One release, at least 14 days. Watch the classic-page counter (check 11), the old-path counter, errors, the owner's and members' complaints (file as labelled issues) | Classic counter zero for 7 days (or the owner says continue), no open "blocker" issue against v2. Then ask the owner | Same as 1b | Calendar time; S of work |
| 3 Owner's yes | The owner writes that classic may be deleted | The message, quoted in the removal PR. Agents may not infer this from silence | n/a | S |
| 4 Stop serving classic | Server: remove `/ui/classic` and `UI_DEFAULT`; `/` always v2; remove the "Classic Noevia" menu item and the switch. Classic files still in the image for one more release | Live click-through. Old-address test. `classic-final` release folder and image confirmed present | Point `current` at the `classic-final` release (`deployment.md:470`) | S client, S server |
| 5a Move shared | **DONE 2026-11-29 (G14, see B2a):** the B2 modules are in `src/shared/`, `DiaryModal`, `RouteControls`, `SkillPinPicker` and `GoogleDriveSetup` are split | CI green; no behaviour change | Revert the PR | M |
| 5b Delete classic code | One branch per area, merged in order (the owner wants areas, not tiny PRs): (1) tests and qa for classic areas, (2) `src/App.tsx` and `components/**`, (3) classic helpers and `api.ts` functions with no caller, (4) `src/styles/**` (after the fonts move), `src/motion`, `public/*.js`, classic scripts and the `lint:design` script, (5) `vite.config.ts`, `index.html`, `src/main.tsx`; `scripts/build.cjs` and `package.json` (drop `motion`, the `dev` and `build` scripts, `NOEVIA_SKIP_V2`); `tsconfig.json`; `README.md`; (6) `ui-v2.html` becomes `index.html` with `/ui-v2.html` kept as an alias for one release | At each branch: CI client job and browser suite, `check:boundaries`, `lint:v2`, the build output has no `index-*.js` classic chunk. At the end: `grep -rn "src/components" src` and the cross-import check show no dangling import. Dist size recorded | Revert the branch; or the tagged release | L (about 3 days; mostly deletion and test triage of the 135 mixed tests) |
| 6 Server clean-up | In the Rust repo: remove classic-only static files and header rules, update or remove the route test tied to `src/routes.ts` (check 2), trim the SPA path list, remove routes whose features the owner dropped and whose logs show no caller (check 8) | Server tests green; QA-member click-through; owner is told what was removed | Previous server release | M |
| 7 Record | Changelog entry, delete merged branches (only main stays), remove the `classic-final` image after two clean releases, update `AGENTS.md` and the README | | n/a | S |

### Smallest safe first step

Stage 1a: add the cookie and the `/ui/v2` and `/ui/classic` switches on the server, and make v2 able to live at `/` (matrix A1, A3, A4). Nothing changes for anyone who does not open `/ui/v2`. It gives the owner the real test he must do anyway, on his own devices, at the real address, with classic one click away. The brief's example ("make v2 the default while classic stays reachable at `/classic` for one release") is stage 1b; 1a only adds a safe step in front of it.

### Total effort (rough, agent time)

- Blockers (matrix): about 30 agent-days firm, up to about 60 with every conditional and owner item.
- Stage 0 extras (v2 browser suite, shared-module refactor, hand-off rewiring): about 6 agent-days.
- Stages 1a to 4 (client and server plumbing, soak work): about 2 agent-days plus the soak calendar time.
- Stage 5 (delete) and 6 (server): about 4 agent-days.
- Calendar: the soak (14 days or more) and the owner's testing dominate.

---

## `ui-backend:` asks for the overseer (exact routes and files, all in the Rust repo)

1. `ui-backend:` Serve `ui-v2.html` (and `/v2-assets/*` with immutable caching, as `/assets/*` is served today) for `/`, `/index.html` and every path in the SPA-path list (`spa-routes`), when the browser has cookie `noevia-ui=v2` or the setting `UI_DEFAULT=v2` is on and the cookie is not `classic`. Same `no-cache` plus ETag headers as `index.html`. (Stage 1a and 1b.)
2. `ui-backend:` `GET /ui/v2` and `GET /ui/classic`: set cookie `noevia-ui` (`Path=/`, one year, `SameSite=Lax`, `Secure` on https) and answer `302 /`. (Stage 1a.)
3. `ui-backend:` Keep `GET /ui-v2.html` working for one release after stage 1b (testers and QA scripts use it), redirecting to `/` with the hash kept. (Stage 1b.)
4. `ui-backend:` Report the content-security policy and every other response header on `/` and `/ui-v2.html`; allow v2's page (no inline script, the Tailwind CSS file, the three font files, manifest and icons). (Checks 4 and 6.)
5. `ui-backend:` Confirm `/version.json` is `no-store` and that `/api/ready` follows the v2 build stamp too. (Check 3.)
6. `ui-backend:` Add a counter or log line for "classic page served" and "old path served", readable by the overseer. (Check 11; stage 2 gate.)
7. `ui-backend:` Serve `/device` with the v2 page when `nativeClientAuth` is on, 404 otherwise. (Matrix A6.)
8. `ui-backend:` Answer: are `nativeClientAuth`, `codeHarness`, `chatFraming`, `routingModes`, `previews` on; do `/api/spaces`, `/api/specialists`, `/api/projects/:id/research` and `/api/projects/:id/browser` answer for the owner's account? (Check 9; turns the conditional blockers into yes or no.)
9. `ui-backend:` Confirm there is no service worker and that nothing else (tunnel, CDN) caches `/` for longer than the page headers say. (Check 5.)
10. `ui-backend:` Stage 5 coordination: update or remove the server test tied to `src/routes.ts` (`tests/server/routes.test.cjs`) in the same cycle as deleting `routes.ts`. (Check 2.)
11. `ui-backend:` Stage 6: remove `UI_DEFAULT`, the `/ui/*` switches, `/ui-v2.html` alias, the classic static files, and (only with the owner's dropped-feature list and log evidence) the routes in check 8.
12. `ui-backend:` Keep the rollback target: do not delete the `classic-final` release folder or its `cowork-web:<sha>` image, and do not run `docker prune`.

## Risks to watch

- **A rushed language decision.** Ten languages cost the most of any single item; the framework and every screen are done (G15a to G15c), the rest is only the classic catalogue (`scripts/v2-i18n-add.cjs` writes a new string into all ten languages and checks placeholders; the test `v2-i18n.test.cjs` fails if any key is missing in any language or a converted file gains an English sentence). Deciding "English only" now would waste that work.
- **Classic dependence hidden in shared code.** Two found: `transcript-variants.ts` imports `isRouteTarget` from a classic component, and `Chat.tsx` and `Diary.tsx` import `MarkdownPreview` from `DiaryModal.tsx`. A deleted classic file that a shared file imports breaks the v2 build; the cross-import check in stage 5b exists for that.
- **Passkeys are tied to the host name, not the path.** They keep working when v2 is served at the same address; they will not if v2 is ever put on another host name.
- **Home-screen apps cache the old page.** Without the stale-page guard in v2 (matrix A3) a phone can keep showing an old v2 for days. This is why A3 is in stage 0.
- **A deleted test is a deleted promise.** Each retired classic test is a behaviour someone once found broken. The removal PR lists them by area so the owner can say which still matter.
- **The sandbox and builds.** Heavy builds and test runs go to the build host through `qa/ci-buildhost.sh` or to N5, never the Mac (owner rule); this plan does not run any.
