'use strict';

const { upstreamRequest } = require('../shim.cjs');
const template = require('../pi/models.example.json');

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
  return { models: signal => get('/v1/models', signal), activity: signal => get('/activity', signal) };
}

function renderModels({ modelId, baseUrl, contextWindow }) {
  shimBase(baseUrl);
  const models = structuredClone(template);
  const provider = models.providers.builder;
  provider.baseUrl = baseUrl;
  const model = provider.models[0];
  model.id = modelId;
  if (contextWindow !== undefined) model.contextWindow = contextWindow;
  return models;
}

function piArgs(modelId) {
  return ['--mode', 'rpc', '--provider', 'builder', '--model', modelId, '--offline', '--no-session',
    '--no-approve', '--no-context-files', '--no-extensions', '--no-skills', '--no-prompt-templates',
    '--no-themes', '--tools', 'read,edit,write'];
}

async function* events(output) {
  let pending = '';
  output.setEncoding('utf8');
  for await (const chunk of output) {
    const lines = (pending + chunk).split('\n');
    pending = lines.pop();
    for (const line of lines) {
      if (line.length > 8_000_000) throw Error('pi event exceeds its limit');
      if (line.trim()) yield JSON.parse(line);
    }
    if (pending.length > 8_000_000) throw Error('pi event exceeds its limit');
  }
}

const transient = message => Object.assign(Error(message), { code: 'TRANSIENT' });

function createPiClient({ open, setModels }) {
  let modelId;
  return {
    async configure(spec) {
      await setModels(renderModels(spec), spec.signal);
      modelId = spec.modelId;
    },
    async prompt(message, { signal, reserveCorrection }) {
      signal.throwIfAborted();
      const { input, output, close } = await open({ args: piArgs(modelId), signal, reserveCorrection });
      const send = command => input.write(JSON.stringify(command) + '\n');
      const abort = () => output.destroy(transient('pi request was cut'));
      const onInputError = () => output.destroy(transient('pi connection was cut'));
      input.on('error', onInputError);
      signal.addEventListener('abort', abort, { once: true });
      try {
        signal.throwIfAborted();
        send({ id: 'retry', type: 'set_auto_retry', enabled: false });
        let edited = false, accepted = false, failure;
        for await (const event of events(output)) {
          if (event.type === 'response' && ['retry', 'compact', 'step'].includes(event.id)) {
            if (!event.success) throw Error('pi RPC command refused');
            if (event.id === 'retry') send({ id: 'compact', type: 'set_auto_compaction', enabled: false });
            else if (event.id === 'compact') send({ id: 'step', type: 'prompt', message });
            else accepted = true;
          }
          if (event.type === 'tool_execution_end' && !event.isError && ['edit', 'write'].includes(event.toolName)) {
            edited = true;
          }
          if (event.type === 'agent_end') {
            failure = event.messages?.findLast(item => item.role === 'assistant');
          }
          if (event.type !== 'agent_settled' || !accepted) continue;
          if (failure?.stopReason === 'aborted') throw transient('pi request was cut');
          if (failure?.stopReason === 'error') {
            const detail = failure.errorMessage ?? '';
            if (/\b409\b/.test(detail)) throw Object.assign(Error('held model changed'), { status: 409 });
            if (/\b(429|502|503|504|ECONNRESET|ECONNREFUSED|EPIPE)\b|cut|fetch failed|socket hang up|connection|timed out/i.test(detail)) {
              throw transient('pi provider unavailable');
            }
            throw Error('pi provider refused the step');
          }
          return { edited };
        }
        throw transient('pi stream ended before settling');
      } finally {
        signal.removeEventListener('abort', abort);
        await close();
        input.removeListener('error', onInputError);
      }
    },
  };
}

module.exports = { createGateClient, createPiClient, piArgs, renderModels };
