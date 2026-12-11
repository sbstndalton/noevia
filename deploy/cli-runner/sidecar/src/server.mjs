// The sidecar's local API: one process per account, started by the runner under that account's uid, listening on a unix
// socket inside the account's own directory (mode 0600). No TCP, no other listener.
//
//   GET  /health                -> {ok:true}
//   GET  /login/status          -> {cli:"claude", loggedIn, email, subscriptionType}   (from `claude auth status`, passive)
//   POST /turn {prompt, model?, effort?, mcpConfigFile?} -> NDJSON stream of events (turn-claude.mjs), one turn at a time
//   POST /turn/cancel           -> {ok:true}
//
// Login itself (`claude auth login`, the owner pastes the code) stays with the runner's terminal flow for now.

import { createServer } from "node:http";
import { execFile } from "node:child_process";
import { chmodSync, existsSync, lstatSync, mkdirSync, realpathSync, rmSync, unlinkSync } from "node:fs";
import { join } from "node:path";
import { runTurn, turnEnv } from "./turn-claude.mjs";

const BODY_LIMIT = 256 * 1024;
const PROMPT_LIMIT = 200 * 1024;
const EFFORTS = new Set(["low", "medium", "high", "xhigh", "max"]);
const MODEL = /^[A-Za-z0-9._:\-\[\]]{1,80}$/;

function reply(res, status, body) {
  const text = JSON.stringify(body);
  res.writeHead(status, { "content-type": "application/json", "content-length": Buffer.byteLength(text) });
  res.end(text);
}

async function readJson(req) {
  let size = 0;
  const chunks = [];
  for await (const chunk of req) {
    size += chunk.length;
    if (size > BODY_LIMIT) throw Object.assign(new Error("too large"), { status: 413 });
    chunks.push(chunk);
  }
  try {
    return JSON.parse(Buffer.concat(chunks).toString("utf8"));
  } catch {
    throw Object.assign(new Error("bad json"), { status: 400 });
  }
}

/** The MCP config file: inside the account's tmp dir, a regular file, private to us. */
export function checkedConfigFile(path, tmp) {
  if (typeof path !== "string" || path.length > 512) return null;
  try {
    const real = realpathSync(path);
    const root = realpathSync(tmp);
    if (!real.startsWith(root + "/")) return null;
    const st = lstatSync(real);
    if (!st.isFile() || (st.mode & 0o077) !== 0 || st.uid !== process.getuid()) return null;
    return real;
  } catch {
    return null;
  }
}

/** `claude auth status` (passive: no session, no MCP server, no hook). Only three fields are read from its output. */
function status({ binary, home, tmp }) {
  return new Promise((resolve) => {
    if (!binary) return resolve({ cli: "claude", installed: false, loggedIn: false });
    execFile(binary, ["auth", "status", "--json"], { env: turnEnv({ home, tmp }), timeout: 15_000, maxBuffer: 64 * 1024, shell: false }, (error, stdout) => {
      let parsed = {};
      try {
        parsed = JSON.parse(stdout);
      } catch {
        // not JSON: signed out or an old CLI
      }
      resolve({
        cli: "claude",
        installed: !error || error.code !== "ENOENT",
        loggedIn: parsed.loggedIn === true,
        email: typeof parsed.email === "string" ? parsed.email : undefined,
        subscriptionType: typeof parsed.subscriptionType === "string" ? parsed.subscriptionType : undefined,
      });
    });
  });
}

export function makeServer({ home, tmp, cwd, binary, proxy, run = runTurn }) {
  let busy = null;
  return createServer(async (req, res) => {
    try {
      const url = new URL(req.url, "http://sidecar");
      if (req.method === "GET" && url.pathname === "/health") return reply(res, 200, { ok: true });
      if (req.method === "GET" && url.pathname === "/login/status") return reply(res, 200, await status({ binary, home, tmp }));
      if (req.method === "POST" && url.pathname === "/turn/cancel") {
        busy?.abort();
        return reply(res, 200, { ok: true });
      }
      if (req.method === "POST" && url.pathname === "/turn") {
        if (busy) return reply(res, 409, { error: "busy" });
        const body = await readJson(req);
        if (typeof body.prompt !== "string" || !body.prompt || body.prompt.length > PROMPT_LIMIT) return reply(res, 400, { error: "prompt" });
        if (body.model !== undefined && !MODEL.test(String(body.model))) return reply(res, 400, { error: "model" });
        if (body.effort !== undefined && !EFFORTS.has(body.effort)) return reply(res, 400, { error: "effort" });
        let mcpConfigFile;
        if (body.mcpConfigFile !== undefined) {
          mcpConfigFile = checkedConfigFile(body.mcpConfigFile, tmp);
          if (!mcpConfigFile) return reply(res, 400, { error: "mcpConfigFile" });
        }
        const abort = new AbortController();
        busy = abort;
        res.on("close", () => abort.abort());
        res.writeHead(200, { "content-type": "application/x-ndjson", "cache-control": "no-store" });
        try {
          for await (const event of run({ prompt: body.prompt, cwd, home, tmp, proxy, executable: binary, model: body.model, effort: body.effort, mcpConfigFile, abort })) {
            if (res.writableEnded) break;
            res.write(JSON.stringify(event) + "\n");
          }
        } finally {
          busy = null;
          // The per-turn token file is spent: gone the moment the turn ends, whatever happened.
          if (mcpConfigFile) {
            try {
              unlinkSync(mcpConfigFile);
            } catch {
              // already gone
            }
          }
          res.end();
        }
        return undefined;
      }
      return reply(res, 404, { error: "not found" });
    } catch (error) {
      if (!res.headersSent) return reply(res, error?.status ?? 500, { error: "request failed" });
      res.end();
      return undefined;
    }
  });
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const home = process.env.SIDECAR_HOME;
  const tmp = process.env.SIDECAR_TMP;
  const socket = process.env.SIDECAR_SOCKET;
  if (!home || !tmp || !socket) {
    process.stderr.write("sidecar: SIDECAR_HOME, SIDECAR_TMP and SIDECAR_SOCKET are required\n");
    process.exit(64);
  }
  const cwd = join(home, "work");
  mkdirSync(cwd, { recursive: true, mode: 0o700 });
  process.umask(0o177); // the socket is created 0600, not chmodded afterwards
  const server = makeServer({ home, tmp, cwd, binary: process.env.SIDECAR_CLAUDE_BIN, proxy: process.env.SIDECAR_PROXY });
  if (existsSync(socket)) rmSync(socket);
  server.listen(socket, () => chmodSync(socket, 0o600));
  for (const sig of ["SIGTERM", "SIGINT"]) process.on(sig, () => server.close(() => process.exit(0)));
}
