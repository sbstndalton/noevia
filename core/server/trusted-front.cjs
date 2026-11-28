'use strict';
// The Rust front's own direct loopback call to this process (sbstndalton/noevia#2210, #2218): one check for every
// internal route it calls (the model maintenance lease, the inference admission lease, the research bridge), so
// they cannot drift apart. Three things together: the peer is loopback, the request is not one the front is
// proxying (a proxied request carries the client's address), and it carries the per-start secret the web supervisor
// hands both processes (NOEVIA_PROJECT_STORE_TOKEN, header x-noevia-store-token). An empty secret trusts nobody.
const crypto = require('node:crypto');

const LOOPBACK = /^(127\.|::1$|::ffff:127\.)/;

function sameSecret(given, secret) {
  if (typeof given !== 'string' || !secret) return false;
  const a = crypto.createHash('sha256').update(given).digest();
  const b = crypto.createHash('sha256').update(secret).digest();
  return crypto.timingSafeEqual(a, b);
}

function trustedFront(req, secret) {
  return LOOPBACK.test(req.socket?.remoteAddress || '')
    && !req.headers['x-noevia-client-ip'] && !req.headers['x-forwarded-for']
    && sameSecret(req.headers['x-noevia-store-token'], secret);
}

// sbstndalton/noevia#3071: whether the Host names this listener on loopback: a 127.0.0.0/8 address, [::1] or
// localhost, with no port or the port the request arrived on. Anything else (a DNS-rebound page's own name, which
// resolves to loopback, included) is refused. The front reaches Node at NOEVIA_LEGACY_UPSTREAM, a loopback IP and
// port, so its own calls always name it. Not part of trustedFront: the chat-turn relay forwards the client's Host.
function loopbackAuthority(host, port) {
  if (typeof host !== 'string' || !host) return false;
  let name, given;
  if (host.startsWith('[')) {
    const m = /^\[([0-9a-fA-F:.]+)\](?::(\d+))?$/.exec(host);
    if (!m || !['::1', '0:0:0:0:0:0:0:1'].includes(m[1].toLowerCase())) return false;
    given = m[2];
  } else {
    const m = /^([^:]+)(?::(\d+))?$/.exec(host);
    if (!m) return false;
    name = m[1].toLowerCase();
    given = m[2];
    const v4 = /^127\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(name);
    if (name !== 'localhost' && !(v4 && v4.slice(1).every((o) => Number(o) <= 255))) return false;
  }
  if (given === undefined) return true;
  return Number.isInteger(port) && Number(given) === port;
}

// trustedFront plus loopbackAuthority on the port the request arrived on: for the approval write bridge
// (sbstndalton/noevia#3071), whose callers are only the front's own direct calls.
function trustedFrontAuthority(req, secret) {
  return trustedFront(req, secret) && loopbackAuthority(req.headers.host, req.socket?.localPort);
}

module.exports = { trustedFront, trustedFrontAuthority, loopbackAuthority, sameSecret, LOOPBACK };
