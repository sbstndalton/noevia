topic: harness

# How a chat turn runs (outline)

A chat turn is one user message and everything the model does until it gives its final answer. The server prepares the turn, calls the model, runs any tools the model asks for, feeds the results back and repeats until the model answers without a tool call.

## What the server prepares before the model sees the turn

- The model that answers is chosen by the chat's routing: a pinned model, or Automatic, where a small decision (system-routing) model picks the role and model for the question. See the roles-routing topic.
- The tools offered are resolved for this chat: the built-in core tools, plus the toolboxes the user opted into for the project, trimmed to the model's tool-count cap and token budget (see "Tool limits"). A toolbox that does not fit is left out whole.
- Context is assembled: the system prompt, the project's instructions, a bounded index of enabled instruction skills (names, descriptions, versions only), retrieved project sources, and brain/memory context when that feature is on and the user's memory settings allow it.

## The tool round

1. The model replies with one or more tool calls (name plus JSON arguments that must match the tool's schema).
2. Each call is classified. A read tool runs at once. Any tool that is not listed as a read is a write: it stops at the approval card, with its arguments shown in full, until the person chooses Allow once, Decline or Allow for this chat. A declined write returns a refusal to the model; it must report that nothing was written.
3. The result goes back to the model as a `tool` message keyed by the call's id. Long results are cut to a fixed size; the model should ask for a narrower read (a page range, an offset, a search) instead of expecting more.
4. The model continues. The number of tool rounds per turn is small and bounded (three by default, fewer when the answer is already prefetched), so ask for what you need in as few calls as possible.

## Skills

An instruction skill is a Markdown file with a name and description in its frontmatter. Only the index is always in context. To use a skill, read its body with `read_project_file` (long skills page with `offset`). A skill never enables a toolbox and never grants approval: tools are chosen by the person in the + menu.

## Where the work happens

The Rust front (`rs/bins/noevia-server`) serves the routes and, for chat, hands the turn to a native executor when the executor switch is on; the Node core (`core/`) still runs what has not moved. Both are driven by the same switches and the same contracts; which side reads a switch is in the release-switches topic.
