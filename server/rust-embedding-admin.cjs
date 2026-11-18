'use strict';
// The Rust front always answers /api/embedding (noevia-rs bins/noevia-server, over crates/embedding-migration and
// crates/embedding-admin): the status, the five migration actions and the two service actions, writing
// embedding-config.json itself under its publication lock. This process refuses that path before authentication,
// whatever the method, so a direct request on its port cannot change the configuration beside the front, and reads
// embedding-config.json again whenever the file changes (embedding-config.cjs `reread`), so retrieval and the delete
// guard follow the front's change at once. NOEVIA_RUST_EMBEDDING_ADMIN is retired: it is no longer read; SWITCH is
// kept only as the name of that retired variable.
const SWITCH = 'NOEVIA_RUST_EMBEDDING_ADMIN';
const OWNED_PATH = '/api/embedding';
const ROUTE_REFUSAL = Object.freeze({ error: 'The embedding settings are owned by the Rust front.', code: 'RUST_EMBEDDING_ADMIN_OWNED' });

/** The front always answers /api/embedding (the retired switch is not read). */
const frontOwns = () => true;

/** True for the exact pathname the front answers (the exact path, as the removed Node route compared it), any method. */
const owned = (pathname) => pathname === OWNED_PATH;

/** Runs before authentication (index.cjs). An unparseable target falls through. */
function refuseOwned(req, res, { parseRequestUrl, json }) {
  const url = parseRequestUrl(req, `http://${req.headers.host || 'localhost'}`) || parseRequestUrl(req);
  if (!url || !owned(url.pathname)) return false;
  json(res, 503, ROUTE_REFUSAL);
  return true;
}

module.exports = { SWITCH, OWNED_PATH, ROUTE_REFUSAL, frontOwns, owned, refuseOwned };
