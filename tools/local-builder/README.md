# Local builder

The local builder sends one coding step at a time to pi in the code sandbox. Pi sends chat requests to the loopback shim, which calls a dedicated model gate through its Unix socket.

Run the shim in the sandbox with `node tools/local-builder/shim.cjs --port "$SHIM_PORT" --upstream "$GATE_SOCKET"`. An HTTP origin also works for an upstream. The equivalent environment variables are `BUILDER_SHIM_PORT` and `BUILDER_GATE`. Set a lower output limit with `--cap` or `BUILDER_TOKEN_CAP`. The ceiling is 2048 tokens. Thinking defaults to off. The shim corrects JSON arguments twice at most and replays SSE to streaming clients.

The gate routes to a held model. The shim forwards only chat completions, model listings and activity. It has no model switch or slot control. Logs contain timestamp, response status, token counts and correction count.

Context packs use a 6000-token default budget at 2.5 characters per token. Tree listings and then target files are dropped before the task. Protected paths are listed in `lib/deny.json`. T0 scope covers tests, pins, lint, documentation accompanying code and small non-security fixes.

Run the synthetic checks with `node --test tools/local-builder/shim.test.cjs`.

## Step loop

Use Node 22 or later. Run the loop with operator-owned inputs:

```sh
node tools/local-builder/loop.cjs --config "$CONFIG_JSON" --task "$TASK_JSON" --driver "$BUILDER_DRIVER"
```

- Config fields are `role`, `roles` (a map from role to held model ID), and `baseUrl` (the sandbox shim's loopback URL ending in `/v1`). Optional fields are `gateSocket` for direct model and activity checks from the host-side loop, `maxTokens` for the pack budget and `contextWindow` for pi's model metadata. The selected ID can be accompanied by the gate's built-in alias. Any second physical model is refused.
- Task fields are `kind` (`test`, `pin`, `lint`, `docs-with-code`, or `fix`), `text`, `paths`, `files` (up to three `{path, content}` entries), and optional `failingTest` and `tree`. A fix must stay below 150 changed lines. Use synthetic inputs only.
- The trusted driver is a CommonJS module exporting an async function that receives config and returns the sandbox transport and filesystem/test adapters. Its `setModels(models, signal)` writes the rendered template to the sandbox's private pi config. Its `open({args, signal, reserveCorrection})` starts a fresh pi 0.87 RPC process in the code sandbox with those arguments and returns writable `input`, readable `output`, and an async `close()` that stops the process. Use an isolated sandbox with the gate socket, no general network, and a credential-free environment. Wire the step's `reserveCorrection` callback to the shim's same-named option through the trusted transport so corrective requests count against the task's step limit. The shim and pi run on the sandbox side.
- The driver supplies `fs.read(name)` (missing returns null), atomic `fs.write(name, text)`, and `fs.diff()` returning `{paths, lines, text}` from a trusted baseline. Include deletions, both sides of renames, and untracked changes. Keep `STATE.json` private to the loop and exclude the scratchpads and handback from the diff. Use one loop per task workspace. The driver supplies `runTest({signal})` outside the agent sandbox, returning `{code, output}` with 75 for a retryable runner refusal. Abort ongoing work when signalled. Gate, pi and the clock can also be injected for fixtures.
- The loop checks activity before each step and polls every 30 seconds for up to 10 minutes. The default requires a reported idle time of at least 900 seconds. `--min-idle-seconds 0` disables the idle threshold for tests and still yields to active users.
- Each prompt starts fresh with the context pack, `PLAN.md` and `NOTES.md`. There are 12 step attempts including corrections, 40 minutes wall time, up to 20 minutes of model time per round, and a 420-second request ceiling. Busy, cut, rate-limit, and connection failures do not count as failed rounds. Resume the same task with the same inputs and preserved state while its budget remains.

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
