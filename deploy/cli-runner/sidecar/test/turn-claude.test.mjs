// The wire-level canary (L8): a stub CLI records its argv, its whole environment, the MCP config it was given and every
// stdin line; the tests assert what may and may not reach a vendor CLI.
import test from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, readFileSync, writeFileSync, existsSync, chmodSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { runTurn, classify, FIXED_ENV } from "../src/turn-claude.mjs";
import { checkedConfigFile } from "../src/server.mjs";

// The CLI gets a fixed PATH, so the stub is run through the absolute path of this node, not `env node`.
const stubSource = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "stub-claude.mjs"), "utf8").replace(/^#!.*\n/, `#!${process.execPath}\n`);
const stubDir = mkdtempSync(join(tmpdir(), "stub-"));
const stub = join(stubDir, "claude");
writeFileSync(stub, stubSource, { mode: 0o755 });
const SECRET = "tok_CANARY_9f3a7c1e5d2b";   // a stand-in for the per-turn MCP token
const BRAIN = "BRAIN_PAGE_CANARY_71b2";      // a stand-in for brain/Diary text that must never be in the prompt

function account() {
  const root = mkdtempSync(join(tmpdir(), "sidecar-"));
  const home = join(root, "home"), tmp = join(root, "tmp"), cwd = join(home, "work");
  for (const d of [home, tmp, cwd]) mkdirSync(d, { recursive: true, mode: 0o700 });
  return { root, home, tmp, cwd };
}
async function collect(it) { const out = []; for await (const e of it) out.push(e); return out; }
const record = (a) => JSON.parse(readFileSync(join(a["home"], "stub-record.json"), "utf8"));

test("a turn streams text, ends with counts, and the CLI sees a fixed environment only", async () => {
  const a = account();
  process.env.AMBIENT_SECRET_CANARY = "ambient_" + SECRET; // in OUR environment: it must not reach the CLI
  process.env.ANTHROPIC_API_KEY = "sk-ant-canary-never";
  const cfg = join(a.tmp, "mcp.json");
  writeFileSync(cfg, JSON.stringify({ mcpServers: { noevia: { type: "http", url: "http://127.0.0.1:1/mcp", headers: { authorization: `Bearer ${SECRET}` } } } }), { mode: 0o600 });
  const events = await collect(runTurn({ prompt: "hi", ...a, executable: stub, model: "stub-model", effort: "low", mcpConfigFile: cfg }));
  assert.deepEqual(events.filter((e) => e.type === "text").map((e) => e.text), ["hello ", "world"]);
  const last = events.at(-1);
  assert.equal(last.type, "result");
  assert.deepEqual(last.usage, { input: 3, output: 2, cacheRead: 1, cacheCreate: 0 });

  const r = record(a);
  // environment: exactly the fixed list plus the account's own directories; nothing inherited, no key
  const allowed = new Set([...Object.keys(FIXED_ENV), "HOME", "CLAUDE_CONFIG_DIR", "TMPDIR", "PWD", "SHLVL", "_", "OLDPWD",
    // set by the SDK itself, not by us
    "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_AGENT_SDK_VERSION", "CLAUDE_CODE_SDK_READS_SESSION_STATE"]);
  const stray = Object.keys(r.env).filter((k) => !allowed.has(k));
  assert.deepEqual(stray, [], `unexpected environment variables reached the CLI: ${stray}`);
  assert.equal(r.env["HOME"], a["home"]);
  assert.ok(!JSON.stringify(r.env).includes("canary"), "an ambient secret reached the CLI environment");
  // argv: built-ins off, no settings, only our MCP config, no token anywhere in argv/env/stdin
  const argv = r.argv.join(" ");
  assert.match(argv, /--strict-mcp-config/);
  assert.match(argv, /--mcp-config/);
  assert.match(argv, /--setting-sources/);
  assert.match(argv, /--tools/);
  for (const [name, text] of [["argv", argv], ["env", JSON.stringify(r.env)], ["stdin", JSON.stringify(r.stdin)]]) {
    assert.ok(!text.includes(SECRET), `the MCP token is in the CLI's ${name}`);
  }
  // the token is only in the 0600 file we handed over
  assert.ok(r.mcpConfig.includes(SECRET));
});

test("brain or Diary text that is not in the prompt is not on the wire; the prompt is exactly what was given", async () => {
  const a = account();
  await collect(runTurn({ prompt: "plain question", ...a, executable: stub }));
  const wire = JSON.stringify(record(a));
  assert.ok(!wire.includes(BRAIN));
  assert.ok(wire.includes("plain question"));
});

test("a usage limit is a fixed sentence with the reset time; the CLI's own text is not passed on", async () => {
  const a = account();
  writeFileSync(join(a["home"], "stub-mode"), "limit");
  const events = await collect(runTurn({ prompt: "hi", ...a, executable: stub }));
  const err = events.at(-1);
  assert.equal(err.type, "error");
  assert.equal(err.kind, "usage_limit");
  assert.equal(err.resetsAt, 1900000000);
  assert.ok(!JSON.stringify(err).includes("Claude AI usage limit reached"));
});

test("classify: sign-in problems and other failures get fixed sentences", () => {
  assert.equal(classify("Please run claude login").kind, "not_signed_in");
  assert.equal(classify("boom").kind, "failed");
  assert.equal(classify("429 too many requests").kind, "usage_limit");
});

test("the MCP config file is accepted only inside the account's tmp, private, and a regular file", () => {
  const a = account();
  const ok = join(a.tmp, "c.json"); writeFileSync(ok, "{}", { mode: 0o600 });
  assert.equal(checkedConfigFile(ok, a.tmp), ok);
  const open = join(a.tmp, "o.json"); writeFileSync(open, "{}", { mode: 0o644 }); chmodSync(open, 0o644);
  assert.equal(checkedConfigFile(open, a.tmp), null, "group/world readable");
  const outside = join(a.root, "x.json"); writeFileSync(outside, "{}", { mode: 0o600 });
  assert.equal(checkedConfigFile(outside, a.tmp), null, "outside tmp");
  assert.equal(checkedConfigFile(join(a.tmp, "../home/../x.json"), a.tmp), null);
  assert.equal(checkedConfigFile(join(a.tmp, "missing.json"), a.tmp), null);
});
