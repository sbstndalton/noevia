# Haiku independent retest of v2-bugsweep (tip 65d8747)

Tester: independent test sub-agent (Haiku 5.5). No source edited, no commits, no branch switch, no stash.
Stubs: `node qa/v2-stub-server.cjs 31520` (stub mode, signed in as qa-v2) and `AGENTS_BACKEND=1` on 31521. Both stopped at the end.
Browser: headless Google Chrome via playwright-core from the untracked `scratch-v2-qa/bugsweep/pw`. Build: `npm run build:v2` ok.
Scripts (untracked, this folder): `lib.cjs`, `recheck.cjs`, `walk.cjs`, `genui*.cjs`, `sheet.cjs`, `b43.cjs`.
Raw output: `recheck-results-stub31520.json`, `recheck-results-backend31521.json`, `walk-run2.json`, `walk-run3-768.json`, `walk-backend-1280.json`.
Screenshots: `shots/` (per-check `B*.png`, walk `run2/`, `run3-768/`, `backend-1280/`), contact sheets `shots/sheet-*.png`.

Note on the sandbox: binding the local port and launching Chrome both needed the sandbox off (EPERM / Chrome singleton socket). Nothing was run against a remote host.

## 1. Re-check of every `fixed` row in BUGS.md

Verdicts: PASS = repro re-run and the fix holds. CANNOT-CHECK = the stub does not reach the path, or the check was not run. FAIL = none.

| ID | Where | Verdict | Evidence (stub 31520 unless noted) |
|---|---|---|---|
| B1 | Engine tabs 390 | PASS | Auto-tune tab 32px tall, not clipped |
| B2 | Chat finished-reply label | PASS | Labels now "Thoughts"; no "Thinking" left. "Thought for 2 seconds" is a separate timing label |
| B3 | Edit Cmd+Enter with empty draft | PASS | Editor stays open. Streaming case not checked (see section 4) |
| B4 | Model popover at 420px high | PASS | top=0, bottom=260, scrolls |
| B5 | Remote Browser tooltip | PASS | width 256 |
| B6 | Engine models table 390, Size column | PASS | No wrapped cells in Size column. Other multi-word cells (Name, Status) do wrap; normal, see section 2 |
| B7 | Engine table th scope | PASS | all th scope="col" |
| B8 | Engine row Space selects | PASS | Space on row 1 selects it (selected 0 -> 1) |
| B9 | Settings dialog height 1280 | PASS | 640px on all six panes |
| B10 | Settings nav aria-current | PASS | aria-current on "Engine" |
| B11 | Dialog close X | PASS | 32x32 |
| B12 | Cmd+K focus and Escape | PASS | search field focused, Escape closes it |
| B13 | New project goal textarea | PASS | border-top 1px |
| B14 | Run-tree meta text contrast | PASS | 8 samples light and dark, all >= 4.5 (sampled, not exhaustive) |
| B15 | Diff added-line contrast | PASS | same sampling, light and dark |
| B16 | Run-tree expand chevron | PASS | all aria-expanded buttons >= 24px. Run-tree chevron not isolated from others |
| B17 | Engine Memory "VRAM 17.9 GB · RAM 21.4 GB" | PASS | one line at 1280 with inspector in default state. Inspector-open state not forced |
| B18 | Dead buttons (Engine Download x3, Pause, Cancel, Revert) | PASS | all disabled with "Sample: ... not wired yet" title |
| B19 | (same row) Agents Reload page | CANNOT-CHECK | not reached in stub; source Agents.tsx:210 is disabled with Sample title |
| B20 | (same row) Agents Edit plan | CANNOT-CHECK | not reached in stub; source Agents.tsx:273 disabled with Sample title |
| B21 | (same row) Agents Connect (disconnected) | CANNOT-CHECK | disabled variant Agents.tsx:1088 not reached. Connected-variant "Connect" on Access is wired and works (Agents.tsx:1103) |
| B22-B24 | (same row) Engine Pause, Cancel, Revert | PASS | counted in B18 above |
| B25 | Settings X overlapping scrolled rows | PASS | no switch or radio under the X at top or bottom scroll |
| B26 | Collapsed rail icon names (768) | PASS | 11 rail buttons, 0 unnamed |
| B27 | Thoughts toggle tap target | PASS | 76x32 and 155x32 |
| B28 | Scheduled routines row tap target | PASS | 611x32 |
| B29 | Diary calendar month label | PASS | month name present |
| B30 | Diary day names and pressed state | PASS | first day "Sunday, November 1", one pressed day |
| B31 | Inspector toggle aria semantics | PASS | aria-pressed absent, aria-expanded="true" |
| B32 | 768 Expand sidebar | PASS | 56px -> 260px |
| B33 | Feed card titles 390 | PASS | no truncated h3 (stub and backend) |
| B34 | Diff block rows at card edge 390 | PASS | 0 of 4 rows narrower (stub). Backend: no diff fixture, CANNOT-CHECK |
| B35 | Counter grammar | PASS | "1 needs input" (correct), "2 need you" (backend) |
| B36 | Project page 390 header title | PASS | Home 228px, Vault 192px, not truncated |
| B37 | Vault [[link]] chips >= 24px | CANNOT-CHECK | no [[link]] fixture in the stub |
| B38 | Settings height 390 | PASS | 640px on all six panes |
| B39 | Open chat h1 | PASS | h1 = chat title |
| B40 | document.title per surface | PASS | five distinct titles; project page keeps base title |
| B41 | Agents filter tab stops and arrows | PASS | 1 tab stop, ArrowRight moves selection |
| B42 | Settings segmented arrows | PASS | density 10 -> 01 on ArrowRight |
| B43 | Sign-in username attributes | PASS | fresh stub: autocomplete=username, autocapitalize=none, autocorrect=off, spellcheck=false |

Totals for the 43 fixed items: **PASS 39, FAIL 0, CANNOT-CHECK 4** (B19, B20, B21, B37).
Partial coverage: B3 streaming case, B14/B15/B16 sampled not exhaustive, B17 inspector-open state.

Non-fixed rows (N1-N5 not reproduced, O1-O5 open) were not re-checked, except that the backend run showed the header "2 need you" counter (O1 area). Rail badge not checked.

## 2. Regression walk

Each combination (1280, 768, 390 x light, dark) did: send, Stop (Stop generating shown and clicked), Retry, Edit and re-run, `/ui choices`, `/ui form`, `/ui table`, every chat-adjacent surface (Agents feed/tasks/outputs/access/scheduled, Projects home and Vault, Diary, Engine with its tabs), all six Settings panes, Theme Studio section, close. Backend pass: 1280 light and dark.

- Console errors: none. Page errors: none. Horizontal page overflow: none in any combination.
- Stop, Retry, Edit and re-run: all clicked without error; Edit editor closed after re-run.
- `/ui choices`: options disabled after one click (locked). PASS.
- `/ui form`: empty required fields show "Required" and no submit (correct). Valid values then Start run: all inputs and the button disabled (locked). PASS.
- `/ui table`: renders, no interaction. PASS.
- Visual review: contact sheets at 1280 light/dark, 768 light/dark, 390 light/dark, and backend 1280 light. Thumbnails at 300px wide. Nothing visibly broken (no overlap, clipping, blank surface, unreadable text) at that resolution.

Test-harness problems (not product bugs):
- First 768 walk threw a timeout (my script clicked a Settings path that only exists at 390). Fixed and re-run; the 768 results above are from the fixed run.
- Stub chat history accumulates across runs (sidebar fills with "QA V2 generated title"). Expected from the stub, not a product bug.

## 3. New problems found

No new regressions or defects were confirmed in this pass. Observations, all low severity and unverified beyond the screenshots:

| # | Where | What | Severity | Screenshot |
|---|---|---|---|---|
| 1 | Engine table 390 | Name and Status cells wrap onto two lines ("Synthetic-27B", "suggested loaded"). Normal text wrapping, not a bug; mentioned because the B6 fix only covered the Size column | low / cosmetic | `shots/run2/390-light-engine.png` (in sheet `shots/sheet-run2-390-light.png`) |
| 2 | Finished chat reply | Two different labels in the same reply area: "Thoughts" toggle and "Thought for 2 seconds". Unclear if intended | low / copy | `shots/run2/1280-light-chat-after-send-stop.png` |
| 3 | Agents hub, backend mode | Header shows "2 need you", a rail badge shows 1 (O1, still open per BUGS.md; rail badge not re-verified here) | low / open item | `shots/backend-1280/1280-light-agents-tasks.png` |

Reviewed at thumbnail size only; no full-resolution inspection of every screen.

## 4. What I could not check

- B19, B20, B21: Agents Reload page, Edit plan and disabled Connect not reached in the stub. Source shows disabled with Sample titles.
- B37: no [[link]] vault note in the stub.
- B3 streaming case: Cmd+Enter during streaming not tested (no reliable streaming window in the stub).
- B16/B14/B15: sampled, not every run-tree element.
- B17 with inspector open.
- Live engine and live backend data: stub only. The AGENTS_BACKEND=1 run is the only backend check.
- Mobile Safari, Android, real touch devices, screen readers. Chrome headless only.
- Full-resolution visual review of every screenshot.
- O1-O5, N1-N5 (open or not reproduced by design).
