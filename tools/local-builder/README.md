# Local builder

The local builder sends one coding step at a time to pi in the code sandbox. Pi sends chat requests to the loopback shim, which calls a dedicated model gate through its Unix socket.

Run the shim in the sandbox with `node tools/local-builder/shim.cjs --port "$SHIM_PORT" --upstream "$GATE_SOCKET"`. An HTTP origin also works for an upstream. The equivalent environment variables are `BUILDER_SHIM_PORT` and `BUILDER_GATE`. Set a lower output limit with `--cap` or `BUILDER_TOKEN_CAP`. The ceiling is 2048 tokens. Thinking defaults to off. The shim replays complete responses as SSE. With a step budget attached it can request two JSON corrections per completion.

The gate routes to a held model. The shim forwards only chat completions, model listings and activity. It has no model switch or slot control. Logs contain timestamp, response status, token counts and correction count.

Context packs use a 6000-token default budget at 2.5 characters per token. Tree listings and then target files are dropped before the task. Protected paths are listed in `lib/deny.json`. T0 scope covers tests, pins, lint, documentation accompanying code and small non-security fixes.

Run the synthetic checks with `node --test tools/local-builder/shim.test.cjs`.

## Step loop

Use Node 22 or later. Run the loop with operator-owned inputs:

```sh
node tools/local-builder/loop.cjs --config "$CONFIG_JSON" --task "$TASK_JSON" --driver "$BUILDER_DRIVER"
```

- Config fields are `role`, `roles` (a map from role to held model ID), and `baseUrl` (the sandbox shim's loopback URL ending in `/v1`). Optional fields are `gateSocket` for direct model and activity checks from the host-side loop, `maxTokens` for the pack budget and `contextWindow` for pi's model metadata. The listed IDs must include the selected ID and may include the configured modelAlias (default home).
- Task fields are `kind` (`test`, `pin`, `lint`, `docs-with-code`, or `fix`), `text`, `paths`, `files` (up to three `{path, content}` entries), and optional `failingTest` and `tree`. A fix must stay below 150 changed lines. Use synthetic inputs only.
- The trusted driver is a CommonJS module exporting an async function that receives config. It returns the sandbox pi client, filesystem adapter, and test runner. Every operation receives options with the task deadline (clock milliseconds), remaining timeout, and abort signal. On abort, finish cleaning up before settling the operation.
- The pi client configures the selected ID and runs one sandboxed prompt per step. Connect its reserveCorrection callback to the shim and collect the x-local-builder-retries response headers for that step. Report their sum as retries on its result or error. The shim accepts corrections only against a reserved step and reports the count on successes and refusals.
- The driver supplies fs.read(name, options), atomic fs.write(name, text, options), and fs.diff(options). The diff contains nameStatus and rawMode from NUL-delimited Git diff with rename detection, plus lines and text. Include untracked additions in both streams with their actual modes. The loop checks both rename paths and refuses symlinks from either raw mode. Provide symlinks in the task input for paths flagged during pack collection. Keep state private and omit scratch files from the diff. The driver supplies runTest(options) outside the agent sandbox, returning code and output with 75 for a retryable runner refusal.
- Before each step the loop polls activity every 30 seconds and waits up to 10 minutes while blocked by activity. A fresh gate with no activity timestamp requires 900 seconds of continuous quiet polling. Recent or unknown activity resets the quiet clock. Use --min-idle-seconds 0 only for tests. It still yields to active users.
- Each prompt starts fresh with the context pack, `PLAN.md` and `NOTES.md`. There are 12 step attempts including corrections, 40 minutes wall time, up to 20 minutes of model time per round, and a 420-second request ceiling. A timed-out prompt can retry after cancellation joins. Cleanup gets a bounded two-second grace period. Busy, cut, rate-limit, and connection failures do not count as failed rounds. Resume the same task with the same inputs and preserved state while its budget remains.

| Exit | Meaning |
| --- | --- |
| 0 | Targeted test passed on an allowed diff. |
| 1 | Held-model mismatch, invalid inputs, or adapter error. |
| 2 | Activity wait or a task limit elapsed, or the gate is temporarily unavailable. State is saved. |
| 3 | Three red edit rounds. See `HANDBACK.md`. |
| 4 | Protected path or oversized fix. |

## Dedicated gate installer

Preview the owner-run install with the reviewed source hash, router origin, and the pause files used by the existing gate. Pass `--pause-file` once per file, including the existing quiet-window flag. If the existing gate uses a heartbeat, pass its path with `--heartbeat-file`. An upstream that requires a credential uses `--upstream-key` with the existing root-only file.

```sh
bash tools/local-builder/install-builder-gate.sh check \
  --gate-src "$GATE_SRC" --gate-sha256 "$GATE_SHA256" \
  --socket "$GATE_SOCKET" --upstream "$ROUTER_ORIGIN" --daily-cap "$DAILY_REQUESTS" \
  --pause-file "$PAUSE_FILE" --pause-file "$WINDOW_PAUSE_FILE"
```

The socket path must be directly inside the service's dedicated runtime directory `/run/local-builder-gate`. Paths must be absolute and free of whitespace. The preview lists the files and commands. With owner approval, run the same command with `sudo bash` and mode `apply`. The service account and its group own the socket. Give the sandbox transport that group and mount the socket. The installer generates a root-only client key file. Unix-socket access uses filesystem permissions.

The installer refuses an existing account, unit, or runtime directory. It checks the service and socket after startup and uses the same rollback if startup fails. To remove this installation, run `sudo bash tools/local-builder/install-builder-gate.sh rollback`. A receipt identifies the installer-owned files and account. The shared pause files and upstream credential remain in place.

Run the synthetic suite with `node --test tools/local-builder/*.test.cjs`. The installer test uses a disposable root and fake system commands.
