// The sidecar's local API over a unix socket, with a fake turn: input checks, one turn at a time, the token file is
// gone after the turn, and a client that leaves cancels the turn.
import test from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, writeFileSync, existsSync, statSync } from "node:fs";
import { request } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { makeServer } from "../src/server.mjs";

function setup(run) {
  const root = mkdtempSync(join(tmpdir(), "sidecar-srv-"));
  const home = join(root, "home"), tmp = join(root, "tmp");
  for (const d of [home, tmp]) mkdirSync(d, { recursive: true, mode: 0o700 });
  const socket = join(root, "s.sock");
  const server = makeServer({ home, tmp, cwd: home, binary: undefined, run });
  return new Promise((resolve) => server.listen(socket, () => resolve({ server, socket, home, tmp })));
}
function call(socket, method, path, body) {
  return new Promise((resolve, reject) => {
    const req = request({ socketPath: socket, method, path, headers: { "content-type": "application/json" } }, (res) => {
      let text = ""; res.on("data", (c) => (text += c)); res.on("end", () => resolve({ status: res.statusCode, text }));
    });
    req.on("error", reject);
    if (body !== undefined) req.write(JSON.stringify(body));
    req.end();
  });
}

test("health, status without a binary, and unknown paths", async () => {
  const s = await setup(async function* () {});
  assert.equal((await call(s.socket, "GET", "/health")).status, 200);
  const st = JSON.parse((await call(s.socket, "GET", "/login/status")).text);
  assert.deepEqual(st, { cli: "claude", installed: false, loggedIn: false });
  assert.equal((await call(s.socket, "GET", "/nope")).status, 404);
  s.server.close();
});

test("a turn streams NDJSON and the per-turn token file is deleted afterwards", async () => {
  const seen = [];
  const s = await setup(async function* (args) { seen.push(args); yield { type: "text", text: "a" }; yield { type: "result", ok: true, usage: {} }; });
  const cfg = join(s.tmp, "mcp.json"); writeFileSync(cfg, "{}", { mode: 0o600 });
  const r = await call(s.socket, "POST", "/turn", { prompt: "hi", model: "m1", effort: "low", mcpConfigFile: cfg });
  assert.equal(r.status, 200);
  assert.deepEqual(r.text.trim().split("\n").map((l) => JSON.parse(l).type), ["text", "result"]);
  assert.equal(seen[0].mcpConfigFile, cfg);
  assert.equal(existsSync(cfg), false, "the token file must be gone after the turn");
  s.server.close();
});

test("bad input is refused before anything runs", async () => {
  let ran = false;
  const s = await setup(async function* () { ran = true; });
  for (const body of [{}, { prompt: "" }, { prompt: "x", model: "a b;c" }, { prompt: "x", effort: "turbo" }, { prompt: "x", mcpConfigFile: "/etc/passwd" }]) {
    assert.equal((await call(s.socket, "POST", "/turn", body)).status, 400, JSON.stringify(body));
  }
  assert.equal(ran, false);
  s.server.close();
});

test("a second turn while one runs is refused (busy), and cancel ends the first", async () => {
  let release;
  const gate = new Promise((r) => (release = r));
  const s = await setup(async function* ({ abort }) { yield { type: "text", text: "go" }; await Promise.race([gate, new Promise((r) => abort.signal.addEventListener("abort", r))]); yield { type: "error", kind: "failed", message: "x" }; });
  const first = call(s.socket, "POST", "/turn", { prompt: "one" });
  await new Promise((r) => setTimeout(r, 100));
  assert.equal((await call(s.socket, "POST", "/turn", { prompt: "two" })).status, 409);
  assert.equal((await call(s.socket, "POST", "/turn/cancel")).status, 200);
  const r = await first;
  assert.equal(r.status, 200);
  release();
  s.server.close();
});
