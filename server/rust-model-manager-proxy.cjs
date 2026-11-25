'use strict';
// Rust port track R11: with NOEVIA_RUST_MODEL_MANAGER=rust (read by the front and this process alike) the Rust front
// answers the /api/model-manager/* proxy itself (noevia-rs bins/noevia-server model_manager_routes.rs over
// crates/model-manager-proxy): the path checks, the benchmark, delete and section guards, the held models.ini writes,
// the forward to the model manager, the evidence and the delete clean-up. This process then refuses those requests before
// authentication, so a direct request on its port cannot act beside the front. Two stay here: POST
// /api/model-manager/benchmark/sweep (the front relays it: this process's sweep guard holds the maintenance gate for the
// sweep and takes it back after a restart), and exact GET /api/model-manager/models (already the front's,
// rust-model-manager-scan.cjs). This is the default; only NOEVIA_RUST_MODEL_MANAGER=node (rollback) keeps the proxy here.
// Council p17-1: with NOEVIA_RUST_SWEEP_GUARD=rust as well, the sweep start is the front's too (noevia-rs
// sweep_host.rs holds the gate and adopts after a restart): this process refuses it like the rest and its own guard
// does not adopt (routes/models.cjs), so one guard holds the gate. The sweep switch is off by default (the sweep stays
// here), and `NOEVIA_RUST_MODEL_MANAGER=node` keeps it here whatever the sweep switch says.
const SWITCH = 'NOEVIA_RUST_MODEL_MANAGER';
const SWEEP_SWITCH = 'NOEVIA_RUST_SWEEP_GUARD';
const PREFIX = '/api/model-manager/';
const KEPT = Object.freeze(['POST /api/model-manager/benchmark/sweep']);
const ROUTE_REFUSAL = Object.freeze({ error: 'The model manager proxy is owned by the Rust front.', code: 'RUST_MODEL_MANAGER_OWNED' });

/** Whether the front answers the proxy (always, unless the switch is exactly `node`: the rollback value). */
const frontOwns = (env = process.env) => env[SWITCH] !== 'node';
/** Whether the front keeps the sweep start and its guard as well (the proxy is the front's and the sweep switch is exactly `rust`). */
const frontOwnsSweep = (env = process.env) => frontOwns(env) && env[SWEEP_SWITCH] === 'rust';

/** The path as routes/models.cjs judges it: each segment decoded (a segment that does not decode is kept as it is). A
 *  segment that decodes to a path separator is no path at all here (core answers it 400 Invalid path, the front refuses it
 *  itself): it never reads as the sweep. */
const decoded = (pathname) => pathname.split('/').map((s) => {
  let d; try { d = decodeURIComponent(s); } catch { return s; }
  return /[/\\]/.test(d) ? `\u0000${s}` : d;
}).join('/');

/** True for a request the front answers under the switch (routes/models.cjs tests `p.startsWith('/api/model-manager/')`).
 *  The sweep is kept by its decoded path, as the front relays it (benchmark/sw%65ep is the sweep too). */
const owned = (method, pathname, env = process.env) => typeof pathname === 'string' && pathname.startsWith(PREFIX)
  && (frontOwnsSweep(env) || !KEPT.includes(`${method} ${decoded(pathname)}`)) && !(method === 'GET' && pathname === '/api/model-manager/models');

/** Runs before authentication (index.cjs). An unparseable target falls through. */
function refuseOwned(req, res, { parseRequestUrl, json, env = process.env }) {
  if (!frontOwns(env)) return false;
  const url = parseRequestUrl(req, `http://${req.headers.host || 'localhost'}`) || parseRequestUrl(req);
  if (!url || !owned(req.method || 'GET', url.pathname, env)) return false;
  json(res, 503, ROUTE_REFUSAL);
  return true;
}

module.exports = { SWITCH, SWEEP_SWITCH, PREFIX, KEPT, ROUTE_REFUSAL, frontOwns, frontOwnsSweep, owned, refuseOwned };
