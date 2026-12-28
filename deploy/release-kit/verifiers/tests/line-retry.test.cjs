"use strict";
// Local TLS server tests for line-retry.cjs and app-canary-lib.cjs (rules 1-4, cases a-f).
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const net = require("node:net");
const os = require("node:os");
const path = require("node:path");
const tls = require("node:tls");
const { execFileSync } = require("node:child_process");

const lineRetry = require("../line-retry.cjs");

function makeSelfSignedCert(dir) {
  const cert = path.join(dir, "cert.pem");
  const key = path.join(dir, "key.pem");
  execFileSync(
    "openssl",
    [
      "req", "-x509", "-newkey", "rsa:2048", "-nodes",
      "-keyout", key,
      "-out", cert,
      "-days", "1",
      "-subj", "/CN=127.0.0.1",
      "-addext", "subjectAltName=IP:127.0.0.1,DNS:localhost",
    ],
    { stdio: "ignore" }
  );
  return { cert: fs.readFileSync(cert), key: fs.readFileSync(key), certPath: cert };
}

async function createScriptedTlsServer({ cert, key }, { stallHandshakes = 0, handler } = {}) {
  let accepted = 0;
  const requestsSeen = [];
  const held = [];
  const ctx = tls.createSecureContext({ cert, key });

  const server = net.createServer((raw) => {
    accepted += 1;
    const idx = accepted;
    if (idx <= stallHandshakes) {
      // Accept TCP and never answer the TLS handshake.
      held.push(raw);
      raw.on("error", () => {});
      return;
    }
    const sock = new tls.TLSSocket(raw, { isServer: true, secureContext: ctx });
    sock.on("error", () => {});
    raw.on("error", () => {});

    let buf = Buffer.alloc(0);
    let handled = false;
    sock.on("data", (chunk) => {
      if (handled) return;
      buf = Buffer.concat([buf, chunk]);
      const sep = buf.indexOf("\r\n\r\n");
      if (sep < 0) return;
      const head = buf.slice(0, sep).toString("utf8");
      const lines = head.split("\r\n");
      const [method, target = "/"] = lines[0].split(" ");
      const headers = {};
      for (const l of lines.slice(1)) {
        const i = l.indexOf(":");
        if (i > 0) headers[l.slice(0, i).trim().toLowerCase()] = l.slice(i + 1).trim();
      }
      const need = Number(headers["content-length"] || "0");
      const bodyStart = sep + 4;
      if (buf.length - bodyStart < need) return;
      handled = true;
      const body = buf.slice(bodyStart, bodyStart + need);
      requestsSeen.push({ method, target, headers, body: body.toString("utf8") });
      const action = handler ? handler(requestsSeen.length, method, target, headers, body) : { status: 200, body: "ok" };
      if (action.drop) {
        sock.destroy();
        raw.destroy();
        return;
      }
      const respBody = Buffer.from(action.body || "");
      const hdrs = [
        `HTTP/1.1 ${action.status || 200} Test`,
        `Content-Length: ${respBody.length}`,
        "Connection: close",
        ...Object.entries(action.headers || {}).map(([k, v]) => `${k}: ${v}`),
      ];
      sock.write(hdrs.join("\r\n") + "\r\n\r\n");
      if (method !== "HEAD") sock.write(respBody);
      sock.end();
    });
  });

  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  const { port } = server.address();
  return {
    url: `https://127.0.0.1:${port}`,
    get accepted() { return accepted; },
    requestsSeen,
    close: async () => {
      for (const s of held) s.destroy();
      await new Promise((r) => server.close(r));
    },
  };
}

let tmpDir;
let certData;

test.before(() => {
  tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "qa-line-retry-js-"));
  certData = makeSelfSignedCert(tmpDir);
});

test.after(() => {
  fs.rmSync(tmpDir, { recursive: true, force: true });
});

function runSubprocessWithCa(scriptBody, extraEnv = {}) {
  const { spawnSync } = require("node:child_process");
  const scriptFile = path.join(tmpDir, `run-${Date.now()}-${Math.random().toString(36).slice(2)}.cjs`);
  fs.writeFileSync(scriptFile, scriptBody);
  const res = spawnSync(process.execPath, [scriptFile], {
    env: { ...process.env, NODE_EXTRA_CA_CERTS: certData.certPath, ...extraEnv },
    encoding: "utf8",
  });
  return res;
}

test("defaults match spec", () => {
  assert.equal(lineRetry.DEFAULT_MAX_TRIES, 3);
  assert.equal(lineRetry.DEFAULT_CONNECT_TIMEOUT_MS, 10_000);
  assert.deepEqual(lineRetry.DEFAULT_BACKOFFS_MS, [1000, 3000]);
});

test("(a)-(f) and stream rules against local TLS server with NODE_EXTRA_CA_CERTS", async () => {
  const libPath = path.join(__dirname, "../line-retry.cjs");
  const canaryLibPath = path.join(__dirname, "../app-canary-lib.cjs");
  const srvA = await createScriptedTlsServer(certData, { stallHandshakes: 1 });
  const srvB = await createScriptedTlsServer(certData, { stallHandshakes: 10 });
  const srvC = await createScriptedTlsServer(certData, {
    handler: (n) => ({ status: n === 1 ? 500 : 200, body: n === 1 ? "boom" : "ok" }),
  });
  const srvC502 = await createScriptedTlsServer(certData, {
    handler: (n) => ({ status: n === 1 ? 502 : 200, body: "badgw" }),
  });
  const srvD = await createScriptedTlsServer(certData, {
    handler: (n) => (n === 1 ? { drop: true } : { status: 200, body: "ok" }),
  });
  const srvE = await createScriptedTlsServer(certData, {
    handler: (n) => (n === 1 ? { drop: true } : { status: 200, body: "recovered" }),
  });
  const srvF = await createScriptedTlsServer(certData, { stallHandshakes: 1 });
  const srvStreamOk = await createScriptedTlsServer(certData, {
    stallHandshakes: 1,
    handler: () => ({
      status: 200,
      headers: { "content-type": "text/event-stream" },
      body: 'data: {"type":"delta","text":"hi"}\n\ndata: {"type":"done"}\n\n',
    }),
  });
  const srvStreamDrop = await createScriptedTlsServer(certData, {
    handler: (n) => (n === 1 ? { drop: true } : { status: 200, body: "data: {\"type\":\"done\"}\n\n" }),
  });

  try {
    const res = runSubprocessWithCa(`
      "use strict";
      const assert = require("node:assert/strict");
      const lr = require(${JSON.stringify(libPath)});
      const { session } = require(${JSON.stringify(canaryLibPath)});

      (async () => {
        const sleepLog = [];
        const mk = () => {
          const lines = [];
          const sleeps = [];
          const tracker = lr.createTracker({ log: (l) => lines.push(l) });
          return { lines, sleeps, tracker, sleep: async (ms) => { sleeps.push(ms); } };
        };

        // (a) TLS handshake hangs once, then works
        {
          const h = mk();
          const r = await lr.request(${JSON.stringify(srvA.url)} + "/api/ready?secret=Q", {
            tracker: h.tracker, connectTimeoutMs: 250, timeoutMs: 2000, backoffsMs: [20, 50], sleep: h.sleep,
          });
          h.tracker.printSummary();
          assert.equal(r.status, 200);
          assert.equal(r.text, "ok");
          assert.deepEqual(h.sleeps, [20]);
          assert.deepEqual(h.lines, [
            "line hiccup: TLS handshake timed out, try 2 of 3, /api/ready",
            "line hiccups retried: 1",
          ]);
        }

        // (b) TLS handshake hangs 3 times -> red
        {
          const h = mk();
          await assert.rejects(() => lr.request(${JSON.stringify(srvB.url)} + "/api/ready", {
            tracker: h.tracker, connectTimeoutMs: 200, timeoutMs: 2000, backoffsMs: [20, 50], sleep: h.sleep,
          }));
          h.tracker.printSummary();
          assert.deepEqual(h.sleeps, [20, 50]);
          assert.deepEqual(h.lines, [
            "line hiccup: TLS handshake timed out, try 2 of 3, /api/ready",
            "line hiccup: TLS handshake timed out, try 3 of 3, /api/ready",
            "line hiccups retried: 2",
          ]);
        }

        // (c) 500 and 502 never retried
        for (const [u, want] of [[${JSON.stringify(srvC.url)}, 500], [${JSON.stringify(srvC502.url)}, 502]]) {
          const h = mk();
          const r = await lr.request(u + "/api/check", {
            tracker: h.tracker, connectTimeoutMs: 250, timeoutMs: 2000, backoffsMs: [20, 50], sleep: h.sleep,
          });
          h.tracker.printSummary();
          assert.equal(r.status, want);
          assert.deepEqual(h.lines, []);
          assert.deepEqual(h.sleeps, []);
        }

        // (d) POST dropped after receive -> red, never retried
        {
          const h = mk();
          await assert.rejects(() => lr.request(${JSON.stringify(srvD.url)} + "/api/items", {
            method: "POST", body: JSON.stringify({ x: 1 }),
            tracker: h.tracker, connectTimeoutMs: 250, timeoutMs: 2000, backoffsMs: [20, 50], sleep: h.sleep,
          }));
          h.tracker.printSummary();
          assert.deepEqual(h.lines, []);
        }

        // (e) GET dropped after receive -> retried, green on second
        {
          const h = mk();
          const r = await lr.request(${JSON.stringify(srvE.url)} + "/api/data?k=1", {
            tracker: h.tracker, connectTimeoutMs: 250, timeoutMs: 2000, backoffsMs: [20, 50], sleep: h.sleep,
          });
          h.tracker.printSummary();
          assert.equal(r.status, 200);
          assert.equal(r.text, "recovered");
          assert.deepEqual(h.sleeps, [20]);
          assert.deepEqual(h.lines, [
            "line hiccup: connection dropped, try 2 of 3, /api/data",
            "line hiccups retried: 1",
          ]);
        }

        // (f) no secrets in output
        {
          const h = mk();
          const r = await lr.request(${JSON.stringify(srvF.url)} + "/api/secret?token=SECRET_QUERY_XYZ", {
            method: "POST",
            headers: {
              authorization: "Bearer SECRET_BEARER_XYZ",
              cookie: "sess=SECRET_COOKIE_XYZ",
              "x-noevia-proxy-token": "SECRET_PROXY_XYZ",
            },
            body: JSON.stringify({ s: "SECRET_BODY_XYZ" }),
            tracker: h.tracker, connectTimeoutMs: 250, timeoutMs: 2000, backoffsMs: [20, 50], sleep: h.sleep,
          });
          h.tracker.printSummary();
          assert.equal(r.status, 200);
          const out = h.lines.join("\\n");
          assert.ok(out.includes("line hiccup: TLS handshake timed out, try 2 of 3, /api/secret"));
          for (const sec of ["SECRET_QUERY_XYZ", "SECRET_BEARER_XYZ", "SECRET_COOKIE_XYZ", "SECRET_PROXY_XYZ", "SECRET_BODY_XYZ"]) {
            assert.ok(!out.includes(sec), "leaked secret: " + sec);
          }
        }

        // Stream (SSE): rule 1 retries handshake; rule 2 does NOT retry drop after send; ms excludes retry wait
        {
          const h = mk();
          const r = await lr.openStream(${JSON.stringify(srvStreamOk.url)} + "/api/chat", {
            method: "POST", body: "{}",
            tracker: h.tracker, connectTimeoutMs: 250, timeoutMs: 2000, backoffsMs: [40, 80],
          });
          assert.equal(r.status, 200);
          assert.equal(r.lineRetries, 1);
          assert.ok(r.retryMs >= 200, "expected retryMs >= 200, got " + r.retryMs);
          assert.ok((Date.now() - r.attemptStartMs) < 200, "attemptStartMs should start after retry");
          for await (const _ of r.res) {}
        }
        {
          const h = mk();
          await assert.rejects(() => lr.openStream(${JSON.stringify(srvStreamDrop.url)} + "/api/chat", {
            method: "POST", body: "{}",
            tracker: h.tracker, connectTimeoutMs: 250, timeoutMs: 2000, backoffsMs: [20, 50], sleep: h.sleep,
          }));
          assert.deepEqual(h.lines, []);
        }
        console.log("ALL_NODE_LINE_RETRY_SUB_OK");
      })().catch((e) => {
        console.error(e);
        process.exit(1);
      });
    `);
    assert.equal(res.status, 0, res.stdout + "\n" + res.stderr);
    assert.ok(res.stdout.includes("ALL_NODE_LINE_RETRY_SUB_OK"));

    assert.equal(srvA.accepted, 2);
    assert.equal(srvA.requestsSeen.length, 1);
    assert.equal(srvB.accepted, 3);
    assert.equal(srvC.requestsSeen.length, 1);
    assert.equal(srvC502.requestsSeen.length, 1);
    assert.equal(srvD.requestsSeen.length, 1);
    assert.equal(srvE.requestsSeen.length, 2);
    assert.equal(srvF.requestsSeen.length, 1);
    assert.equal(srvStreamOk.accepted, 2);
    assert.equal(srvStreamOk.requestsSeen.length, 1);
    assert.equal(srvStreamDrop.requestsSeen.length, 1);
  } finally {
    await Promise.all([
      srvA.close(), srvB.close(), srvC.close(), srvC502.close(),
      srvD.close(), srvE.close(), srvF.close(), srvStreamOk.close(), srvStreamDrop.close(),
    ]);
  }
});

test("retryPlaywright retries before-send for POST, after-send only for GET, never cert errors", async () => {
  const mk = () => {
    const lines = [];
    const tracker = lineRetry.createTracker({ log: (l) => lines.push(l) });
    return { lines, tracker };
  };

  // POST with before-send connection refused -> retried
  {
    const h = mk();
    let n = 0;
    const out = await lineRetry.retryPlaywright(async () => {
      n += 1;
      if (n === 1) throw new Error("connect ECONNREFUSED 127.0.0.1:443");
      return "ok";
    }, "POST", "https://example.invalid/api/auth/login/password?x=1", { tracker: h.tracker, backoffsMs: [0, 0] });
    assert.equal(out, "ok");
    assert.equal(n, 2);
    assert.deepEqual(h.lines, ["line hiccup: connection refused, try 2 of 3, /api/auth/login/password"]);
  }

  // POST with after-send timeout -> NOT retried
  {
    const h = mk();
    let n = 0;
    await assert.rejects(() => lineRetry.retryPlaywright(async () => {
      n += 1;
      throw new Error("apiRequestContext.post: Timeout 30000ms exceeded");
    }, "POST", "https://example.invalid/api/auth/login/password", { tracker: h.tracker, backoffsMs: [0, 0] }));
    assert.equal(n, 1);
    assert.deepEqual(h.lines, []);
  }

  // GET with after-send reset -> retried
  {
    const h = mk();
    let n = 0;
    const out = await lineRetry.retryPlaywright(async () => {
      n += 1;
      if (n === 1) throw new Error("read ECONNRESET");
      return "ok";
    }, "GET", "https://example.invalid/api/features", { tracker: h.tracker, backoffsMs: [0, 0] });
    assert.equal(out, "ok");
    assert.equal(n, 2);
    assert.deepEqual(h.lines, ["line hiccup: connection dropped, try 2 of 3, /api/features"]);
  }

  // Cert error -> NOT retried
  {
    const h = mk();
    let n = 0;
    await assert.rejects(() => lineRetry.retryPlaywright(async () => {
      n += 1;
      throw new Error("ERR_CERT_AUTHORITY_INVALID");
    }, "GET", "https://example.invalid/api/features", { tracker: h.tracker, backoffsMs: [0, 0] }));
    assert.equal(n, 1);
    assert.deepEqual(h.lines, []);
  }
});

test("app-canary-lib session turn() keeps retryMs separate from ms", async () => {
  const srv = await createScriptedTlsServer(certData, {
    stallHandshakes: 1,
    handler: () => ({
      status: 200,
      headers: { "content-type": "text/event-stream" },
      body: 'data: {"type":"delta","text":"hello"}\n\ndata: {"type":"done"}\n\n',
    }),
  });
  try {
    const res = runSubprocessWithCa(`
      "use strict";
      const assert = require("node:assert/strict");
      const { session } = require(${JSON.stringify(path.join(__dirname, "../app-canary-lib.cjs"))});
      const lr = require(${JSON.stringify(path.join(__dirname, "../line-retry.cjs"))});
      (async () => {
        const lines = [];
        const tracker = lr.createTracker({ log: (l) => lines.push(l) });
        const s = session(${JSON.stringify(srv.url)}, { tracker });
        const t = await s.turn({ message: "hi" }, 30000);
        tracker.printSummary();
        assert.equal(t.st, 200);
        assert.equal(t.types.done, 1);
        assert.equal(t.lineRetries, 1);
        assert.ok(t.retryMs >= 10000, "retryMs should capture ~10s TLS timeout + 1s backoff, got " + t.retryMs);
        assert.ok(t.ms < 1000, "turn ms should reflect app time only, got " + t.ms);
        assert.deepEqual(lines, [
          "line hiccup: TLS handshake timed out, try 2 of 3, /api/chat",
          "line hiccups retried: 1",
        ]);
        console.log("TURN_TIMING_OK ms=" + t.ms + " retryMs=" + t.retryMs);
      })().catch((e) => { console.error(e); process.exit(1); });
    `);
    assert.equal(res.status, 0, res.stdout + "\n" + res.stderr);
    assert.ok(res.stdout.includes("TURN_TIMING_OK"));
  } finally {
    await srv.close();
  }
});
