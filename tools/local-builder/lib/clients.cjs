'use strict';

const { upstreamRequest } = require('../shim.cjs');

function shimBase(baseUrl) {
  const url = new URL(baseUrl);
  if (url.protocol !== 'http:' || url.hostname !== '127.0.0.1' || url.pathname !== '/v1' ||
      url.username || url.password || url.search || url.hash) throw Error('expected a loopback shim /v1 URL');
  return url.origin;
}

function createGateClient(endpoint, request = fetch) {
  const socketPath = endpoint.startsWith('/') ? endpoint : null;
  const origin = socketPath ? null : shimBase(endpoint);
  async function call(path, signal) {
    if (!socketPath) return request(origin + path, { signal, redirect: 'error' });
    const reply = await upstreamRequest({ socketPath }, 'GET', path, undefined, signal);
    return { ok: reply.status === 200, status: reply.status, json: () => JSON.parse(reply.body) };
  }
  async function get(path, signal) {
    let reply;
    try {
      reply = await call(path, signal);
    } catch {
      throw Object.assign(Error('gate transport failed'), { code: 'TRANSIENT' });
    }
    if (!reply.ok) throw Object.assign(Error('gate request refused'), { status: reply.status });
    return reply.json();
  }
  return { models: ({ signal } = {}) => get('/v1/models', signal),
    activity: ({ signal } = {}) => get('/activity', signal) };
}

module.exports = { createGateClient, shimBase };
