'use strict';
// An execution-local fence survives every credential/connection await. All write-capable
// executors call send synchronously at their outbound boundary, including each retry.
// A write the front performs (Drive, the coworker page save, an MCP call it runs: noevia-rs#566) is
// not done when it is sent: the front awaits its own credentials and connections, and may retry. So
// the fence travels with it as a lease id (`outbound(id)`, sent as `writeFence`), open while the send
// is outstanding, and the front asks for it (POST FENCE_PATH {id} -> {open}) right before every effect
// it performs, each retry included. A front that refused a write on a closed fence answers
// FENCED_STATUS {fenced: true}, read as this fence's refusal (refusedByFront).
const crypto = require('node:crypto');
const { AsyncLocalStorage } = require('node:async_hooks');
const scope = new AsyncLocalStorage();
const CODE = 'APPROVAL_REVOKED';
const FENCE_PATH = '/internal/chat/tools/fence';
const FENCED_STATUS = 409;
const LEASE = /^[0-9a-f]{32}$/;
const leases = new Map();
const closed = () => Object.assign(Error('The permission changed before the write was sent; tool was not run. Ask again.'), { code: CODE });
// noevia#3114: a send outside any fence still takes a lease, open exactly while that send is outstanding, so every
// request to the front carries `writeFence` (the front refuses a write-class request without one) and a late retry
// the front makes after core stopped waiting is refused.
const OUTSTANDING = Object.freeze({ open: () => true });
// noevia#3059: an older front ignores `writeFence` and runs the write without asking about the lease, so a
// write is delegated to the front only once the front has proven it enforces the lease: its --features lists
// FRONT_CAPABILITY and the web supervisor confirms that to this process (FRONT_ENV=1, as NOEVIA_FRONT_CLIENT_IP).
// Unconfirmed, a delegated write is refused here, before anything is sent: not run (CODE, `frontUnfenced`).
const FRONT_CAPABILITY = 'rust-write-fence-v1';
const FRONT_ENV = 'NOEVIA_FRONT_WRITE_FENCE';
const frontEnforces = (env = process.env) => env?.[FRONT_ENV] === '1';
const unfenced = () => Object.assign(Error('This server\'s front cannot enforce the write permission (it predates rust-write-fence-v1); tool was not run. Update the image.'), { code: CODE, frontUnfenced: true });
function send(outbound) {
  const fence = scope.getStore() || OUTSTANDING;
  if (!fence.open()) throw closed();
  const id = crypto.randomBytes(16).toString('hex');
  leases.set(id, fence);
  let out;
  try { out = outbound(id); } catch (error) { leases.delete(id); throw error; }
  return Promise.resolve(out).finally(() => { leases.delete(id); });
}
/** `send` for a call delegated to the front: a write (`write`) goes out only to a front confirmed to enforce the
 *  lease (frontEnforces), else it is refused before `outbound` runs. A read is sent either way. */
function delegate(outbound, { write = true, env = process.env } = {}) {
  if (write && !frontEnforces(env)) throw unfenced();
  return send(outbound);
}
/** Whether lease `id` names a send still outstanding whose fence is open now (unknown, ended or throwing: closed). */
function leaseOpen(id) {
  const fence = typeof id === 'string' && LEASE.test(id) ? leases.get(id) : undefined;
  if (!fence) return false;
  try { return fence.open() === true; } catch { return false; }
}
/** noevia#3195: `leaseOpen`, but a lease whose fence is closed only because its trust window ran out is asked again
 *  (fence.renew(): a fresh check at the front) before it is refused. The answer is read with no await after it. */
async function leaseRenew(id) {
  const fence = typeof id === 'string' && LEASE.test(id) ? leases.get(id) : undefined;
  if (!fence || typeof fence.renew !== 'function') return false;
  try {
    if ((await fence.renew()) !== true) return false;
    return leases.get(id) === fence && fence.open() === true;
  } catch { return false; }
}
/** The front's answer to a write it refused at its own effect boundary, the fence closed meanwhile. */
const refusedByFront = (res) => !!res && res.status === FENCED_STATUS && res.body?.fenced === true;
/** `writeFence` for the request to the front: only when a lease was taken. */
const field = (id) => (id ? { writeFence: id } : {});
module.exports = { CODE, FENCE_PATH, FENCED_STATUS, LEASE, FRONT_CAPABILITY, FRONT_ENV, frontEnforces, send, delegate, leaseOpen, leaseRenew, refusedByFront, closed, field,
  run: (fence, execute) => scope.run(fence || null, execute), leases: () => leases.size };
