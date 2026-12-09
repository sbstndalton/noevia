'use strict';

const { createHash } = require('node:crypto');
const { buildPack } = require('./lib/pack.cjs');
const { denied } = require('./lib/guard.cjs');

const STEPS = 12, WALL_MS = 40 * 60_000, ROUND_MS = 20 * 60_000, REQUEST_MS = 420_000;
const POLL_MS = 30_000, IDLE_WAIT_MS = 10 * 60_000;
const retryable = error => [429, 502, 503, 504].includes(error.status) ||
  ['TRANSIENT', 'ECONNRESET', 'ECONNREFUSED', 'ETIMEDOUT', 'EPIPE'].includes(error.code);
const capped = () => Object.assign(Error('task time limit'), { code: 'LIMIT' });

function holdsOnly(reply, modelId) {
  if (!Array.isArray(reply?.data)) return false;
  const ids = reply.data.map(item => item?.id);
  if (!ids.includes(modelId)) return false;
  // The model gate may list the same physical model under its documented alias.
  return ids.length === 1 || (ids.length === 2 && ids.includes('home'));
}

async function runBuilder(config, task, { gate, pi, runTest, clock, fs }) {
  const modelId = config.roles?.[config.role];
  const minIdle = config.minIdleSeconds ?? 900;
  if (typeof modelId !== 'string' || !modelId || modelId === 'home' || !Number.isSafeInteger(minIdle) ||
      (minIdle !== 0 && minIdle < 900)) return 1;
  if (!Array.isArray(task.paths) || !Array.isArray(task.files) || typeof task.text !== 'string' ||
      !['test', 'pin', 'lint', 'docs-with-code', 'fix'].includes(task.kind)) return 1;
  const paths = [...task.paths, ...task.files.map(file => file.path)];
  if (denied(paths).length) return 4;
  if (!paths.length || task.files.length > 3 || !task.text?.trim()) return 1;

  const key = createHash('sha256').update(JSON.stringify([modelId, task])).digest('hex');
  const saved = await fs.read('STATE.json');
  const state = saved ? JSON.parse(saved) : { key, started: clock.now(), steps: 0, rounds: 0, roundMs: 0 };
  if (state.key !== key) return 1;
  const remaining = () => state.started + WALL_MS - clock.now();
  const save = () => fs.write('STATE.json', JSON.stringify(state) + '\n');
  const wait = async ms => {
    const duration = Math.min(ms, remaining());
    if (duration > 0) await clock.wait(duration);
  };
  const request = async (action, max = REQUEST_MS, recheck = false) => {
    const duration = Math.min(remaining(), max, REQUEST_MS);
    if (duration <= 0) throw capped();
    const signal = clock.timeout(duration);
    signal.throwIfAborted();
    let abort;
    const timeout = new Promise((_, reject) => {
      abort = () => reject(signal.reason);
      signal.addEventListener('abort', abort, { once: true });
    });
    try {
      const value = await Promise.race([action(signal), timeout]);
      if (signal.aborted) throw signal.reason;
      return value;
    } catch (error) {
      if (signal.aborted) {
        if (!recheck || remaining() <= 0) throw capped();
        throw Object.assign(Error('request deadline reached'), { code: 'TRANSIENT' });
      }
      throw error;
    } finally {
      signal.removeEventListener('abort', abort);
    }
  };
  const pack = () => buildPack({ ...task, task: task.text, failingTest: state.testTail ?? task.failingTest },
    { maxTokens: config.maxTokens }).text;
  const diffDenied = diff => denied(diff.paths).length ||
    (task.kind === 'fix' && (!Number.isSafeInteger(diff.lines) || diff.lines < 0 || diff.lines >= 150));

  async function idle() {
    const until = clock.now() + IDLE_WAIT_MS;
    for (;;) {
      try {
        const activity = await request(gate.activity, Math.max(1, until - clock.now()), true);
        const seconds = activity?.seconds_since;
        if (activity?.others_active === false && (minIdle === 0 || (Number.isFinite(seconds) && seconds >= minIdle))) {
          return clock.now() <= until;
        }
      } catch (error) {
        if (!retryable(error)) throw error;
      }
      if (clock.now() >= until || remaining() <= 0) return false;
      await wait(Math.min(POLL_MS, until - clock.now()));
    }
  }

  try {
    if (state.finished !== undefined) return diffDenied(await fs.diff()) ? 4 : state.finished;
    if (!holdsOnly(await request(gate.models), modelId)) return 1;
    await request(signal => pi.configure({ modelId, baseUrl: config.baseUrl, contextWindow: config.contextWindow, signal }));
    if (await fs.read('PLAN.md') == null) await fs.write('PLAN.md', task.text + '\n');
    if (await fs.read('NOTES.md') == null) await fs.write('NOTES.md', '');
    while (remaining() > 0) {
      const before = await fs.diff();
      if (diffDenied(before)) return 4;
      if (state.pendingTest) {
        const result = await request(signal => runTest({ signal }), WALL_MS);
        if (result?.code === 75) {
          await wait(POLL_MS);
          continue;
        }
        if (!Number.isInteger(result?.code)) return 1;
        state.pendingTest = false;
        const diff = await fs.diff();
        if (diffDenied(diff)) return 4;
        if (result.code === 0) {
          if (!diff.paths.length) return 1;
          state.finished = 0;
          return 0;
        }
        state.testTail = String(result.output ?? '').slice(-8000);
        state.roundMs = 0;
        if (++state.rounds === 3) {
          const plan = await fs.read('PLAN.md');
          await fs.write('HANDBACK.md', [task.text, '## Context\n' + pack(), '## Plan\n' + plan,
            '## Last test output\n' + state.testTail, '## Diff\n' + diff.text].join('\n\n') + '\n');
          state.finished = 3;
          return 3;
        }
        await save();
      }
      if (state.steps >= STEPS || state.roundMs >= ROUND_MS || !await idle()) return 2;
      const prompt = [pack(), '## PLAN.md\n' + String(await fs.read('PLAN.md') ?? '').slice(-2000),
        '## NOTES.md\n' + String(await fs.read('NOTES.md') ?? '').slice(-2000),
        'Make one small T0 edit step. Record progress in PLAN.md and NOTES.md. The loop runs the targeted test.'].join('\n\n');
      const start = clock.now();
      async function reserveCorrection() {
        if (state.steps >= STEPS || remaining() <= 0) return false;
        state.steps++;
        await save();
        return true;
      }
      let resumeLater = false;
      try {
        if (!await reserveCorrection()) return 2;
        const result = await request(signal => pi.prompt(prompt, { signal, reserveCorrection }), ROUND_MS - state.roundMs);
        state.pendingTest = result.edited;
      } catch (error) {
        if (!retryable(error)) throw error;
        if (diffDenied(await fs.diff())) return 4;
        resumeLater = true;
      } finally {
        state.roundMs += Math.min(REQUEST_MS, clock.now() - start);
        await save();
      }
      if (resumeLater && state.steps < STEPS) await wait(POLL_MS);
    }
    return 2;
  } catch (error) {
    if (error.code === 'LIMIT' || retryable(error)) return 2;
    if (error.status === 409) return 1;
    throw error;
  } finally {
    await save();
  }
}

async function main() {
  const { readFile } = require('node:fs/promises');
  const { resolve } = require('node:path');
  const { setTimeout: wait } = require('node:timers/promises');
  const { parseArgs } = require('node:util');
  const { createGateClient, createPiClient } = require('./lib/clients.cjs');
  const { values } = parseArgs({ options: {
    config: { type: 'string' }, task: { type: 'string' }, driver: { type: 'string' },
    'min-idle-seconds': { type: 'string' },
  } });
  const config = JSON.parse(await readFile(values.config, 'utf8'));
  const task = JSON.parse(await readFile(values.task, 'utf8'));
  if (values['min-idle-seconds'] !== undefined) config.minIdleSeconds = Number(values['min-idle-seconds']);
  // The operator supplies the sandbox transport, trusted changed-path inspection and test runner.
  const driver = await require(resolve(values.driver))(config);
  return runBuilder(config, task, {
    ...driver,
    gate: driver.gate ?? createGateClient(config.gateSocket ?? config.baseUrl),
    pi: driver.pi ?? createPiClient(driver),
    clock: driver.clock ?? { now: Date.now, wait, timeout: AbortSignal.timeout },
  });
}

if (require.main === module) {
  main().then(code => { process.exitCode = code; }, () => {
    console.error('builder stopped on a configuration or adapter error');
    process.exitCode = 1;
  });
}

module.exports = { runBuilder };
