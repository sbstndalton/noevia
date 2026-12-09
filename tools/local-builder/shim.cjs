'use strict';

const http = require('node:http');
const { parseArgs } = require('node:util');
const { repairToolArguments } = require('./lib/repair.cjs');

const LOOPBACK = '127.0.0.1';
const CHAT = '/v1/chat/completions';
const MAX_BODY = 16 * 1024 * 1024;
// The model gate consumes model to check the held ID, then filters against ALLOWED_FIELDS.
const GATE_FIELDS = ('model messages tools tool_choice parallel_tool_calls temperature top_p top_k min_p ' +
  'max_tokens max_completion_tokens stream stop response_format presence_penalty frequency_penalty ' +
  'repeat_penalty repetition_penalty seed reasoning_effort reasoning_format chat_template_kwargs ' +
  'thinking_budget_tokens').split(' ');

async function readBody(stream) {
  const chunks = [];
  let size = 0;
  for await (const chunk of stream.iterator({ destroyOnReturn: false })) {
    size += chunk.length;
    if (size > MAX_BODY) throw new RangeError('body too large');
    chunks.push(chunk);
  }
  return Buffer.concat(chunks);
}

function upstreamRequest(target, method, path, body, signal) {
  return new Promise((resolve, reject) => {
    const headers = body ? { 'content-type': 'application/json', 'content-length': Buffer.byteLength(body) } : {};
    const request = http.request({ ...target, method, path, headers, signal, agent: false }, async response => {
      try {
        resolve({ status: response.statusCode, headers: response.headers, body: await readBody(response) });
      } catch (error) {
        response.destroy();
        reject(error);
      }
    });
    request.on('error', reject);
    request.end(body);
  });
}

function send(res, status, headers, body) {
  const forwarded = { ...headers, connection: 'close' };
  delete forwarded['transfer-encoding'];
  res.writeHead(status, forwarded).end(body);
}

function repairAnswer(answer) {
  for (const { message } of answer.choices) {
    if (message.tool_calls === undefined) continue;
    if (!Array.isArray(message.tool_calls)) return 'tool calls must be an array';
    for (const tool of message.tool_calls) {
      const text = tool?.function?.arguments;
      if (typeof text === 'string' && text.trimStart().startsWith('{')) {
        try {
          JSON.parse(text);
          continue;
        } catch { /* only invalid JSON is eligible for repair */ }
      }
      const parsed = repairToolArguments(text);
      if (!parsed.ok) return parsed.error;
      tool.function.arguments = parsed.text;
    }
  }
  return null;
}

function replay(answer) {
  const { id, model, created, system_fingerprint, choices, usage } = answer;
  const base = { id, model, created, system_fingerprint, object: 'chat.completion.chunk' };
  const frame = fields => 'data: ' + JSON.stringify({ ...base, ...fields }) + '\n\n';
  const deltas = choices.map(({ index, message }) => {
    const { role = 'assistant', content, tool_calls } = message;
    const calls = tool_calls?.map((call, index) => ({ ...call, index }));
    return { index, delta: { role, content, tool_calls: calls }, finish_reason: null };
  });
  return frame({ choices: deltas }) +
    frame({ choices: choices.map(({ index, finish_reason }) => ({ index, delta: {}, finish_reason })) }) +
    (usage ? frame({ choices: [], usage }) : '') + 'data: [DONE]\n\n';
}

function createShim({ upstream, cap = 2048, log = console.log, reserveCorrection, reserveCompletion, onChatResponse } = {}) {
  if (!Number.isInteger(cap) || cap < 1 || cap > 2048) throw new Error('cap must be between 1 and 2048');
  const url = upstream?.startsWith('/') ? null : new URL(upstream);
  if (url && (url.protocol !== 'http:' || url.username || url.password || url.pathname !== '/' || url.search || url.hash)) {
    throw new Error('upstream must be an HTTP origin or an absolute socket path');
  }
  const target = url ? { hostname: url.hostname, port: url.port } : { socketPath: upstream };
  let chatting = false;
  const server = http.createServer({ requestTimeout: 30_000, headersTimeout: 10_000 }, async (req, res) => {
    let retries = 0, usage, ownsChat = false;
    const controller = new AbortController();
    const deadline = setTimeout(() => controller.abort(), 420_000);
    res.once('close', () => controller.abort());
    const reply = (status, headers, body) => {
      if (req.method === 'POST' && req.url === CHAT) {
        const receipt = { 'x-local-builder-retries': String(retries), 'x-local-builder-completions': '1' };
        onChatResponse?.(receipt);
        headers = { ...headers, ...receipt };
      }
      send(res, status, headers, body);
    };
    const fail = (status, message) => reply(status, { 'content-type': 'application/json' },
      JSON.stringify({ error: { message } }));
    try {
      const host = server.address()?.port;
      if (req.headers.host !== LOOPBACK + ':' + host) return fail(403, 'loopback host required');
      const path = req.url.split('?')[0];
      if (req.method === 'GET' && ['/v1/models', '/activity'].includes(path)) {
        const result = await upstreamRequest(target, 'GET', req.url, undefined, controller.signal);
        return reply(result.status, result.headers, result.body);
      }
      if (req.method !== 'POST' || req.url !== CHAT) return fail(404, 'unknown route');
      if (chatting) return fail(429, 'one chat request at a time');
      chatting = ownsChat = true;
      let input;
      try {
        input = JSON.parse(await readBody(req));
      } catch (error) {
        return fail(error instanceof RangeError ? 413 : 400, 'invalid request body');
      }
      if (!Array.isArray(input?.messages)) return fail(400, 'messages must be an array');
      if (reserveCompletion && !await reserveCompletion()) return fail(429, 'completion budget exhausted');
      const body = Object.fromEntries(GATE_FIELDS.filter(key => Object.hasOwn(input, key)).map(key => [key, input[key]]));
      body.stream = false;
      for (const key of ['max_tokens', 'max_completion_tokens']) {
        if (key === 'max_tokens' || Object.hasOwn(body, key)) {
          body[key] = Number.isSafeInteger(body[key]) && body[key] > 0 ? Math.min(body[key], cap) : cap;
        }
      }
      body.chat_template_kwargs = { enable_thinking: false, ...body.chat_template_kwargs };
      for (;;) {
        const result = await upstreamRequest(target, 'POST', CHAT, JSON.stringify(body), controller.signal);
        if (result.status !== 200) return reply(result.status, result.headers, result.body);
        let answer;
        try {
          answer = JSON.parse(result.body);
        } catch {
          return fail(502, 'upstream completion was cut or invalid');
        }
        if (typeof answer?.id !== 'string' || !answer.id || typeof answer.model !== 'string' || !answer.model ||
            !Number.isSafeInteger(answer.created) || answer.created < 0 ||
            !Array.isArray(answer.choices) || !answer.choices.length || answer.choices.some(choice =>
              !choice?.message || typeof choice.message !== 'object' || Array.isArray(choice.message) ||
              !Number.isSafeInteger(choice.index) || choice.index < 0 ||
              typeof choice.finish_reason !== 'string' || !choice.finish_reason ||
              (Array.isArray(choice.message.tool_calls) && choice.message.tool_calls.some(call =>
                typeof call?.id !== 'string' || !call.id.trim())))) {
          return fail(502, 'upstream completion was incomplete');
        }
        usage = answer.usage;
        const error = repairAnswer(answer);
        if (!error) {
          const streaming = input.stream === true;
          return reply(200, {
            'content-type': streaming ? 'text/event-stream' : 'application/json',
          }, streaming ? replay(answer) : JSON.stringify(answer));
        }
        if (retries === 2) return fail(422, 'invalid tool arguments after correction');
        if (!reserveCorrection) return fail(429, 'correction budget exhausted');
        try {
          const activity = await upstreamRequest(target, 'GET', '/activity', undefined, controller.signal);
          if (activity.status !== 200 || JSON.parse(activity.body)?.others_active !== false) {
            return fail(503, 'upstream activity prevents correction');
          }
        } catch {
          return fail(503, 'upstream activity prevents correction');
        }
        if (!await reserveCorrection()) return fail(429, 'correction budget exhausted');
        retries++;
        body.messages = [...input.messages, { role: 'user',
          content: 'Tool arguments had a JSON parse error: "' + error + '". Return one valid JSON object per tool call.' }];
      }
    } catch {
      if (!res.destroyed && !res.headersSent) fail(502, 'upstream connection failed or was cut');
    } finally {
      clearTimeout(deadline);
      if (ownsChat) chatting = false;
      const count = key => Number.isSafeInteger(usage?.[key]) ? usage[key] : 0;
      log(JSON.stringify({ time: new Date().toISOString(), status: res.headersSent ? res.statusCode : 0,
        prompt_tokens: count('prompt_tokens'), completion_tokens: count('completion_tokens'), retries }));
    }
  });
  server.on('connect', (_req, socket) => socket.end('HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n'));
  server.maxConnections = 16;
  server.setTimeout(420_000, socket => socket.destroy());
  return server;
}

if (require.main === module) {
  const { values } = parseArgs({ options: { upstream: { type: 'string' }, port: { type: 'string' },
    cap: { type: 'string' } } });
  const port = Number(values.port ?? process.env.BUILDER_SHIM_PORT);
  if (!Number.isInteger(port) || port < 1 || port > 65535) throw new Error('a shim port is required');
  createShim({ upstream: values.upstream ?? process.env.BUILDER_GATE,
    cap: Number(values.cap ?? process.env.BUILDER_TOKEN_CAP ?? 2048) }).listen(port, LOOPBACK);
}

module.exports = { createShim, upstreamRequest };
