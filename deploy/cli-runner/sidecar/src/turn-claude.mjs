// One Claude turn through the official Claude Agent SDK, which starts the UNMODIFIED Claude Code binary under the
// account's own sign-in (its files in the account's home; this code never opens them and never sees a token).
//
// Rules (owner + L8, see agents/plans/2026-12-11-subscription-signin-delta.md):
//  - the CLI's environment is built here from a fixed list: nothing is inherited, no API key is ever set;
//  - every built-in tool is off, settings files are not read, only the one per-turn MCP config file is used
//    (read-only Noevia tools, a token in a 0600 file the caller revokes after the turn; it is never in argv or env);
//  - telemetry, update checks and non-essential traffic are off; no session is written to disk;
//  - the events handed back are counts and text only; CLI error text is never passed on (fixed sentences).

import { query } from "@anthropic-ai/claude-agent-sdk";
import { join } from "node:path";

/** The only variables the CLI gets (plus the ones built from the account's own directories below). */
export const FIXED_ENV = Object.freeze({
  PATH: "/usr/local/bin:/usr/bin:/bin",
  LANG: "C.UTF-8",
  DISABLE_AUTOUPDATER: "1",
  DISABLE_TELEMETRY: "1",
  DISABLE_ERROR_REPORTING: "1",
  DISABLE_BUG_COMMAND: "1",
  CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: "1",
  CLAUDE_AGENT_SDK_CLIENT_APP: "noevia-cli-runner/1",
});

/** Only Noevia's own read-only MCP server may be called; the name is fixed by the config the caller writes. */
export const MCP_TOOL_PREFIX = "mcp__noevia__";

export function turnEnv({ home, tmp, proxy }) {
  const env = { ...FIXED_ENV, HOME: home, CLAUDE_CONFIG_DIR: join(home, ".claude"), TMPDIR: tmp };
  if (proxy) {
    env.HTTPS_PROXY = proxy;
    env.HTTP_PROXY = proxy;
  }
  return env;
}

export function buildOptions({ cwd, home, tmp, proxy, executable, model, effort, mcpConfigFile, abort, stderr }) {
  const options = {
    cwd,
    env: turnEnv({ home, tmp, proxy }),
    tools: [], // every built-in tool off
    settingSources: [], // no user, project or local settings file
    strictMcpConfig: true,
    persistSession: false,
    includePartialMessages: true,
    permissionMode: "default",
    // Anything that is not one of Noevia's read-only tools is refused, whatever the CLI asks.
    canUseTool: async (name) =>
      name.startsWith(MCP_TOOL_PREFIX)
        ? { behavior: "allow" }
        : { behavior: "deny", message: "This tool is not available here." },
    abortController: abort,
    // The SDK would otherwise print the CLI's stderr somewhere we do not control; it is dropped (counted only).
    stderr,
  };
  if (executable) options.pathToClaudeCodeExecutable = executable;
  if (model) options.model = model;
  if (effort) options.effort = effort;
  // The config file is passed by path: the token inside it is in no argv and no environment of ours.
  if (mcpConfigFile) options.extraArgs = { "mcp-config": mcpConfigFile };
  return options;
}

const USAGE = /usage limit|rate.?limit|too many requests|\b429\b|quota|overloaded_error|rejected/i;
const AUTH = /not (logged|signed) in|\blogin\b|\b401\b|unauthori[sz]ed|invalid.*(credential|token)|authentication/i;

/** A fixed sentence for an error; the CLI's own text is looked at, never passed on. */
export function classify(text, limit) {
  const t = String(text ?? "");
  if (USAGE.test(t) || limit?.status === "rejected") {
    return {
      kind: "usage_limit",
      message: "The subscription's usage limit is reached. Pick another provider until it resets.",
      ...(limit?.resetsAt ? { resetsAt: limit.resetsAt } : {}),
    };
  }
  if (AUTH.test(t)) return { kind: "not_signed_in", message: "Claude is not signed in. Sign in again from Settings." };
  return { kind: "failed", message: "The Claude turn failed." };
}

const num = (v) => (Number.isFinite(v) ? v : 0);

/** Turns one SDK message into zero or more events: text, tool names, counts, rate-limit facts, the end. */
export function* events(message, state) {
  switch (message.type) {
    case "system":
      if (message.subtype === "init") yield { type: "init", model: message.model };
      return;
    case "stream_event": {
      const d = message.event?.delta;
      if (message.event?.type === "content_block_delta" && d?.type === "text_delta" && d.text) {
        yield { type: "text", text: d.text };
      }
      return;
    }
    case "assistant":
      for (const block of message.message?.content ?? []) {
        if (block.type === "tool_use") yield { type: "tool_use", id: block.id, name: block.name };
      }
      return;
    case "rate_limit_event": {
      const i = message.rate_limit_info ?? {};
      state.limit = i;
      yield {
        type: "rate_limit",
        status: i.status,
        rateLimitType: i.rateLimitType,
        resetsAt: i.resetsAt,
        utilization: i.utilization,
      };
      return;
    }
    case "result": {
      if (message.subtype === "success" && !message.is_error) {
        const u = message.usage ?? {};
        yield {
          type: "result",
          ok: true,
          usage: {
            input: num(u.input_tokens),
            output: num(u.output_tokens),
            cacheRead: num(u.cache_read_input_tokens),
            cacheCreate: num(u.cache_creation_input_tokens),
          },
        };
      } else {
        yield { type: "error", ...classify(message.result ?? message.subtype, state.limit) };
      }
      return;
    }
    default:
      return;
  }
}

// The permission callback needs the SDK's streaming-input mode: the prompt goes in as one user message.
async function* oneMessage(text) {
  yield { type: "user", message: { role: "user", content: text }, parent_tool_use_id: null };
}

/** Runs one turn; yields events; always ends with a `result` or an `error` event. */
export async function* runTurn({ prompt, ...settings }) {
  const state = { limit: undefined, stderr: 0 };
  const abort = settings.abort ?? new AbortController();
  const options = buildOptions({ ...settings, abort, stderr: () => { state.stderr += 1; } });
  let ended = false;
  try {
    for await (const message of query({ prompt: oneMessage(prompt), options })) {
      for (const event of events(message, state)) {
        if (event.type === "result" || event.type === "error") ended = true;
        yield event;
      }
    }
  } catch (error) {
    if (!abort.signal.aborted && !ended) {
      ended = true;
      yield { type: "error", ...classify(error?.message, state.limit) };
    }
  }
  if (!ended && !abort.signal.aborted) yield { type: "error", ...classify("", state.limit) };
}
