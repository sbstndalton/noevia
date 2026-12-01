# chat-graph-writer

Writes one user's chats, projects and daily journals into their outliner graph folder, in the
plain-markdown page/journal file format only (no outliner code, server or sync service).
noevia#3488 slice 1. Off unless `NOEVIA_RUST_CHAT_GRAPH=1`; nothing calls it yet (slice 3).

- Pages `pages/<name>.md` (chats, projects) with page properties and `[[links]]`; journals
  `journals/YYYY_MM_DD.md` listing the day's chats.
- Blocks Noevia writes carry `noevia-owned:: <key>`; updates replace only those, in place, and
  keep every user-written block (and children nested under Noevia blocks) in order. Text edited
  inside a still-marked block is overwritten; its `id::`/`collapsed::` (any block property)
  and column-0 lines are kept. Delete the `noevia-owned::` line to make a block yours.
- Message blocks are keyed by the caller's stable message id (`ChatMessage::id`), so deleting
  or regenerating a message never moves notes to another message.
- A per-graph advisory lock (`.noevia-graph.lock`) serialises Noevia's writers; a
  compare-before-rename with retry protects edits made by other programs; new files are created
  exclusively. Pages are found by their `noevia-chat::`/`noevia-project::` property (head only,
  case-insensitive names), so renames need no previous title and big pages are never duplicated.
- Paths stay under the canonical per-user root (no `..`, symlinks or hard links); safe file
  names; atomic writes; bounded pages.

Rules are documented in `src/lib.rs`, `src/doc.rs`, `src/names.rs` and `src/text.rs`; tests in
`tests/writer.rs`.
