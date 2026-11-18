# chat-graph-pages

Renders one user's chats and projects as an outliner graph in the plain-markdown page/journal
file format (file format only: no outliner code, no server, no sync service). Pure and
deterministic; the only I/O is through the `GraphStore` trait the caller passes to `write_graph`.
No inference: topic tags arrive already chosen.

Output paths are exactly `pages/<file>.md` or `journals/<file>.md`, placed by the caller under
the per-user graph root. Naming, escaping and size rules are documented in `src/names.rs`,
`src/text.rs` and the crate docs in `src/lib.rs`; golden tests in `tests/golden.rs`.

Wiring into the vault mirror pass is a separate change (port-queue row 48w).
