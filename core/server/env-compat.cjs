'use strict';
// Owner order 2026-12-01 (phase 1 of the rename): every deployment setting has a Noevia name. The old COWORK_* /
// LAYA_* name keeps working; when both are set the new one wins. Code keeps reading the old name: at startup each
// new name that is set is copied onto its old name, and one log line names (never a value) the settings still set
// only under their old name.
//
// The same table lives in rs/crates/env-compat (the web supervisor and the system-one service), build/web-supervisor.sh
// and services/laya/server.py; tests/server/env-compat-table-2026-12-01.test.cjs keeps every copy equal.

/** [old, new], sorted by old name. */
const RENAMED = Object.freeze([
  ['COWORK_CODE_NET_ADDR', 'NOEVIA_CODE_NET_ADDR'],
  ['COWORK_DAV_HOST', 'NOEVIA_DAV_HOST'],
  ['COWORK_DAV_ORIGIN', 'NOEVIA_DAV_ORIGIN'],
  ['COWORK_DAV_PORT', 'NOEVIA_DAV_PORT'],
  ['COWORK_DAV_PROXY_TOKEN', 'NOEVIA_DAV_PROXY_TOKEN'],
  ['COWORK_DAV_SCOPE', 'NOEVIA_DAV_SCOPE'],
  ['COWORK_DECISION_API_KEY', 'NOEVIA_DECISION_API_KEY'],
  ['COWORK_DECISION_MODEL', 'NOEVIA_DECISION_MODEL'],
  ['COWORK_DECISION_SERVED_MODEL', 'NOEVIA_DECISION_SERVED_MODEL'],
  ['COWORK_DECISION_URL', 'NOEVIA_DECISION_URL'],
  ['COWORK_DIARY_STORAGE', 'NOEVIA_DIARY_STORAGE'],
  ['COWORK_LAYA_MODEL_DIR', 'NOEVIA_SYSTEM_ONE_MODEL_DIR'],
  ['COWORK_PORT', 'NOEVIA_PORT'],
  ['COWORK_PROJECT_DIR', 'NOEVIA_PROJECT_DIR'],
  ['COWORK_SENSITIVITY_DECISION_API_KEY', 'NOEVIA_SENSITIVITY_DECISION_API_KEY'],
  ['COWORK_SENSITIVITY_DECISION_MODEL', 'NOEVIA_SENSITIVITY_DECISION_MODEL'],
  ['COWORK_SENSITIVITY_DECISION_URL', 'NOEVIA_SENSITIVITY_DECISION_URL'],
  ['COWORK_SOURCE_DIR', 'NOEVIA_SOURCE_DIR'],
  ['COWORK_STATE_DIR', 'NOEVIA_STATE_DIR'],
  ['COWORK_SYSTEM_ONE_URL', 'NOEVIA_SYSTEM_ONE_URL'],
  ['COWORK_VERSION', 'NOEVIA_VERSION'],
  ['COWORK_WEB_STORAGE', 'NOEVIA_WEB_STORAGE'],
  ['LAYA_ALLOWED_HOSTS', 'NOEVIA_SYSTEM_ONE_ALLOWED_HOSTS'],
  ['LAYA_API_KEY', 'NOEVIA_SYSTEM_ONE_API_KEY'],
  ['LAYA_DECISION_TIMEOUT_S', 'NOEVIA_SYSTEM_ONE_DECISION_TIMEOUT_S'],
  ['LAYA_KEEP_WARM_S', 'NOEVIA_SYSTEM_ONE_KEEP_WARM_S'],
  ['LAYA_MAX_CONCURRENCY', 'NOEVIA_SYSTEM_ONE_MAX_CONCURRENCY'],
  ['LAYA_QUEUE_TIMEOUT_MS', 'NOEVIA_SYSTEM_ONE_QUEUE_TIMEOUT_MS'],
  ['NOEVIA_LAYA_IMPL', 'NOEVIA_SYSTEM_ONE_IMPL'],
].map((pair) => Object.freeze(pair)));

// Set and not blank: a blank new name counts as unset, so it never hides a real old value (review of #3525).
const has = (env, k) => Object.prototype.hasOwnProperty.call(env, k) && typeof env[k] === 'string' && env[k].trim() !== '';

/** The old names set without their new name, in table order. */
function stillOld(env) {
  return RENAMED.filter(([o, n]) => has(env, o) && !has(env, n)).map(([o]) => o);
}

/** One line naming the settings still old (names only), or null. */
function startupLine(who, names) {
  if (!names.length) return null;
  const byOld = new Map(RENAMED);
  return `${who}: these settings still use their old name (it keeps working; the new name wins when both are set): `
    + names.map((o) => `${o} (new name ${byOld.get(o)})`).join(', ');
}

/** Copy each new name that is set and not blank onto its old name, in `env` itself; returns the startup line or null. */
function apply(env) {
  const old = stillOld(env);
  for (const [o, n] of RENAMED) if (has(env, n)) env[o] = env[n];
  return startupLine('noevia', old);
}

module.exports = { RENAMED, stillOld, startupLine, apply };
