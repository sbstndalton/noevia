# Local builder

The local builder sends one coding step at a time to pi in the code sandbox. Pi sends chat requests to the loopback shim, which calls a dedicated model gate through its Unix socket.

Run the shim in the sandbox with `node tools/local-builder/shim.cjs --port "$SHIM_PORT" --upstream "$GATE_SOCKET"`. An HTTP origin also works for an upstream. The equivalent environment variables are `BUILDER_SHIM_PORT` and `BUILDER_GATE`. Set a lower output limit with `--cap` or `BUILDER_TOKEN_CAP`. The ceiling is 2048 tokens. Thinking defaults to off. The shim corrects JSON arguments twice at most and replays SSE to streaming clients.

The gate routes to a held model. The shim forwards only chat completions, model listings and activity. It has no model switch or slot control. Logs contain timestamp, response status, token counts and correction count.

Context packs use a 6000-token default budget at 2.5 characters per token. Tree listings and then target files are dropped before the task. Protected paths are listed in `lib/deny.json`. They include the builder's own folder, the host-hygiene kit, `.githooks/`, `.husky/` and hook install scripts: the model never edits its own guard or the security tooling. A hook-install name match is deliberately broad; a false refusal hands the task back, it never lets one through. T0 scope covers tests, pins, lint, documentation accompanying code and small non-security fixes.

Run the synthetic checks with `node --test tools/local-builder/shim.test.cjs`.
