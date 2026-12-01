# chat-graph-writer

Writes one user's chats, projects and daily journals into their outliner graph folder, in the
plain-markdown page/journal file format only (no outliner code, server or sync service).
noevia#3488 slices 1-2. Off unless `NOEVIA_RUST_CHAT_GRAPH=1`; nothing calls it yet (slice 3).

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

## Reader (slice 2)

`GraphReader::read_context(&Target, today_ms, &ReadLimits)` returns bounded chat context from
the same graph, read-only: the current page (a chat or project by id, or any page by name), its
direct links (`[[links]]`, `#tags`, `project::`/`tags::`, resolved by the writer's name rules,
case-insensitive), its backlinks (pages that link to it; journals only when a block the *user*
wrote links to it) and today's journal. Each page is its title, the user-written blocks first,
then Noevia's, truncated. Order: current, links, backlinks, journal, each sorted by file name
(journal backlinks newest first).

Defaults (`ReadLimits`, all configurable, clamped to hard ceilings): 12 pages, 8 KiB per page,
32 KiB in all (the journal's share is reserved before links and backlinks fill the rest);
page files over 1 MiB or not UTF-8 are skipped. **Scan cost**: backlinks (and finding a chat page
by id) read the first 8 KiB of at most 1000 pages and 1000 journals, so a read costs at most
about 16 MiB of reads however big the graph is; `GraphContext::scan_truncated` says when the cap
was hit. No server wiring (slice 3); the text is untrusted and must be framed by the caller.

The reader never writes or creates a folder, refuses a symlinked root, and skips symlinks, hard
links, unreadable and oversized files (counted in `GraphContext::skipped`).

Rules are documented in `src/lib.rs`, `src/reader.rs`, `src/doc.rs`, `src/names.rs` and
`src/text.rs`; tests in `tests/writer.rs` and `tests/reader.rs`.
