"use strict";
// live-member.cjs against a made-up app on loopback that, like the real one, refuses a signed-in /api/ request without an origin.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const http = require("node:http");
const os = require("node:os");
const path = require("node:path");
const { spawn } = require("node:child_process");

test("every signed-in request says where it comes from, the refused route too", async () => {
  const seen = [];
  let base = "";
  const server = http.createServer((req, res) => {
    seen.push([req.method, req.url, req.headers.origin]);
    const answer = (status, body, headers = {}) => { res.writeHead(status, { "content-type": "application/json", ...headers }); res.end(JSON.stringify(body)); };
    if (req.url === "/api/auth/login/password") return answer(200, {}, { "set-cookie": "__Host-noevia_session=synthetic" });
    if (req.headers.origin !== base) return answer(403, { error: "origin not allowed" });
    if (req.url === "/api/features") return answer(200, { flags: { cliSignIn: true } });
    answer(403, { error: "admin only" });
  });
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  base = `http://127.0.0.1:${server.address().port}`;
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "qa-member-"));
  const env = path.join(dir, "a.env");
  fs.writeFileSync(env, "QA_MEMBER_USER=qa\nQA_MEMBER_PASSWORD=synthetic\n");
  const child = spawn(process.execPath, [path.join(__dirname, "../live-member.cjs"), "--shots-dir", path.join(dir, "shots"),
    "--base-url", base, "--accounts-env", env, "--playwright-path", path.join(__dirname, "fake-playwright.cjs")]);
  let log = "";
  for (const s of [child.stdout, child.stderr]) s.on("data", (d) => { log += d; });
  const code = await new Promise((r) => child.once("close", r));
  fs.rmSync(dir, { recursive: true, force: true });
  server.closeAllConnections();
  server.close();

  assert.equal(code, 0, log);
  assert.ok(log.includes("LIVE_MEMBER_PASS"), log);
  const one = [["POST", "/api/auth/login/password", base], ["GET", "/api/features", base], ["GET", "/api/flows", base]];
  assert.deepEqual(seen, [...one, ...one], "once at each of the two sizes");
});
