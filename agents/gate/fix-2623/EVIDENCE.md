# fix-2623 evidence: backup Drive slot with an unrecorded owner

Issue: sbstndalton/noevia#2623. Base: origin/main 27bc5f55a. Every build and test below ran on the N5 via `n5run` (MS02 holds the source only).

## The rule (Node and Rust, changed the same way)

Before: `connected`/`error` with no `owner` meant "any administrator" (`!backup.owner || backup.owner === userId`), and `pending` with no owner kept that old rule too.
After: `connected`, `error` and `pending` belong only to the administrator recorded as the owner (`!!owner && owner === userId`; Rust also rejects an empty owner). With no owner recorded, no account gets the slot in chat or Connectors. The off-site backup still uses it, because `offsite_mirror`/`offsite_routes` reach `Slot::Backup` directly and not through `owns_backup`. An administrator claims the slot by connecting again from the backup settings (`offsite_routes` `google/connect` → `connect_google(&user)`), and that records them as the owner. The empty-slot rule (`disconnected`/`not-configured` → `!personalFile`) is unchanged.

Files:
- `core/server/gdrive-broker.cjs` `ownsBackup`
- `rs/bins/noevia-server/src/gdrive.rs` `owns_backup`
- Shared cases: `core/server/gdrive-owns-backup.v1.json` = `rs/bins/noevia-server/tests/fixtures/gdrive-owns-backup.v1.json` (byte-identical). Three cases flipped to `owns: false` and one added (owner `""`).
- Tests: `core/server/rust-google-drive.test.cjs` (new test: an ownerless connected/error/pending slot gives `connected()=false`, `backup=false` and state `disconnected` for every admin); `rs/bins/noevia-server/tests/gdrive.rs` (the legacy-ownerless test now expects 409 `disconnected` for admins A and C, and the Connectors view `disconnected` with `backup: null`; two tests that need a reachable backup slot now seal it with `owner: A`).

## Failing before (tests changed, code not yet changed); log `before.log`

- Node `rust-google-drive.test.cjs`: `# pass 15 / # fail 2` (the shared-cases test and the new #2623 test), NODE_EXIT=1
- Rust `cargo test -p noevia-server --lib gdrive::tests`: `the_ownership_rule_matches_the_shared_cases ... FAILED` ("a connected slot without a recorded owner is no administrator's (#2623)": left true, right false), exit 101
- Rust `cargo test -p noevia-server --test gdrive`: `a_connection_saved_before_owners_were_recorded_is_no_administrators_drive ... FAILED` (admin session got 200 + accessToken, expected 409 disconnected); 22 passed, 1 failed, exit 101

## Passing after; log `after.log`

- `cargo fmt -p noevia-server -- --check`: exit 0
- `cargo test -p noevia-server --lib gdrive`: 4 passed, 0 failed
- `cargo test -p noevia-server --test gdrive --test gdrive_tools`: 23 passed + 11 passed (1 ignored), 0 failed
- `cargo clippy -p noevia-server --all-targets -- -D warnings`: exit 0
- Node `rust-google-drive.test.cjs`: no failures. The 6 Node failures in `after.log` are in `chat-grant-scope-917.test.cjs` (5) and `gdrive-tools.test.cjs` (1, `Cannot find module 'better-sqlite3'` on the N5 builder). They fail the same way on clean origin/main 27bc5f55a (checked in a throwaway detached worktree). They are unrelated to this change: both files mock the accounts layer.

(Note: the first after-run reused a stale cargo build, because the before-run compile finished after the source edit. The run in `after.log` touches the changed files first.)

## Every place the owner rule is implemented or consumed (checked)

Implementations (only two; both fixed): `core/server/gdrive-broker.cjs:53` `ownsBackup` and `rs/bins/noevia-server/src/gdrive.rs:270` `owns_backup`.
Consumers (all go through those two, no copy of the rule):
- Rust `Drive::slot_for` (gdrive.rs) ← `gdrive_tools.rs:811` (chat Drive tools), `toolbox_picker.rs:59` and `toolbox_routes.rs:164` (`/api/toolboxes/permitted` box state), `chat_prepare_native.rs:2716` (chat prepare), `connector_routes.rs:131/374/386/400/626/646/651` (Connectors view, connect, disconnect, backup-copy/policy, store session/disconnect).
- Node `createDriveAccounts` `owns`/`stateOf`/`forUser`/`connected` (gdrive-broker.cjs) ← `gdrive-tools.cjs`, `gdrive-files.cjs` (chat tools).
- Not owner-gated by design: `offsite_routes.rs` / `offsite_mirror.rs` use `Slot::Backup` directly (the backup job itself; admin-only routes; `foreign_pending` guards another admin's pending sign-in, #892).
- Grep: `git grep -nE "backup\.owner|ownsBackup|owns_backup|is_none_or"` found no other copy (web/ has only QA fixture emails).
- Mirror outside this repo: the fixture comment names `noevia-core server/gdrive-owns-backup.v1.json`; if that split repo is still built, it needs the same JSON.

No production access, no deploy, no Drive call, no secret read or printed.
