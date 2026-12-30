'use strict';
// #/continue for the stub server: QA_CONTINUE=<https origin> names the address in /api/features, answers one ticket per value, and serves the page under the front's own
// rules (rs/bins/noevia-server/src/reply.rs), with that address allowed for forms. QA_CONTINUE_POLICY=0 leaves it out, as a server would that forgot it.
const fs = require('node:fs');
const path = require('node:path');

module.exports = (origin, signedIn) => {
  if (!origin) return { said: {}, page: () => ({}), serve: () => null };
  const reply = fs.readFileSync(path.join(__dirname, '..', '..', 'rs', 'bins', 'noevia-server', 'src', 'reply.rs'), 'utf8');
  const policy = /pub const CSP: &str = "([^"]+)"/.exec(reply)[1];
  const referrer = /REFERRER_POLICY,\s*HeaderValue::from_static\("([^"]+)"\)/.exec(reply)[1];
  if (!policy.includes("form-action 'self'")) throw new Error('reply.rs has another form-action: look at this stub');
  const asked = [];
  return {
    said: { continue: { origin } },
    page: () => ({ 'content-security-policy': process.env.QA_CONTINUE_POLICY === '0' ? policy : policy.replace("form-action 'self'", `form-action 'self' ${origin}`), 'referrer-policy': referrer }),
    /** The answer for this request as [status, body], or null when it is not ours. */
    serve: (p, method, body) => {
      if (p === '/api/qa-continue') return [200, { asked }];
      if (p !== '/api/continue/ticket' || method !== 'POST') return null;
      const n = body?.nonce_hash;
      asked.push(n);
      if (!signedIn() || !/^[A-Za-z0-9_-]{43}$/.test(n) || asked.filter((x) => x === n).length > 1) return [404, { error: 'not found' }];
      return [200, { ticket: `qa-ticket-${asked.length}`, expires_in: 30 }];
    },
  };
};
