# chat-graph-writer

Writes one user's chats, projects and daily journals into their outliner graph folder, in the
plain-markdown page/journal file format only (no outliner code, server or sync service).
noevia#3488 slice 1. Off unless `NOEVIA_RUST_CHAT_GRAPH=1`; nothing calls it yet (slice 3).

- Pages `pages/<name>.md` (chats, projects) with page properties and `[[links]]`; journals
  `journals/YYYY_MM_DD.md` listing the day's chats.
- Blocks Noevia writes carry `noevia-owned:: <key>`; updates replace only those, in place, and
  keep every user-written block (and children nested under Noevia blocks) in order.
- Paths stay under the canonical per-user root (no `..`, symlinks or hard links); safe file
  names; atomic writes; bounded pages.

Rules are documented in `src/lib.rs`, `src/doc.rs`, `src/names.rs` and `src/text.rs`; tests in
`tests/writer.rs`.
