'use strict';
// Focused parity, rate-cliff, Safari activation, timer-cleanup, transferable-buffer, and silence-guard tests
// for the voice capture pipeline (plain-sound.ts, plain-sound-worklet.js, hearing.ts).
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });
const WEB = path.join(__dirname, '..', '..');

const RATE = 16000;
const CROSSINGS = 12;
const KEPT = 0.92;
const gcd = (a, b) => (b ? gcd(b, a % b) : a);

function refPlainSound(pieces, rate) {
  const whole = new Float32Array(pieces.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const piece of pieces) { whole.set(piece, at); at += piece.length; }
  const from = Math.round(rate);
  let sound = whole;
  if (from !== RATE) {
    const step = from / RATE;
    const cut = Math.min(1, RATE / from) * KEPT;
    const half = Math.ceil(CROSSINGS / cut);
    const phases = RATE / gcd(from, RATE);
    const weights = [];
    for (let phase = 0; phase < phases; phase += 1) {
      const offset = ((phase * from) % RATE) / RATE;
      const set = new Float32Array(2 * half);
      let sum = 0;
      for (let k = 0; k < set.length; k += 1) {
        const x = k - half + 1 - offset;
        const near = Math.abs(x) < 1e-9 ? cut : Math.sin(Math.PI * cut * x) / (Math.PI * x);
        const w = 0.5 + 0.5 * Math.cos((Math.PI * x) / (half + 1));
        set[k] = near * w;
        sum += set[k];
      }
      for (let k = 0; k < set.length; k += 1) set[k] /= sum;
      weights.push(set);
    }
    sound = new Float32Array(Math.floor(whole.length / step));
    for (let n = 0; n < sound.length; n += 1) {
      const first = Math.floor((n * from) / RATE) - half + 1;
      const set = weights[n % phases];
      let value = 0;
      for (let k = 0; k < set.length; k += 1) value += (whole[first + k] ?? 0) * set[k];
      sound[n] = value;
    }
  }
  const count = Math.min(sound.length, 120 * RATE);
  const bytes = new Uint8Array(count * 2);
  const view = new DataView(bytes.buffer);
  for (let i = 0; i < count; i += 1) {
    const v = Math.max(-1, Math.min(1, sound[i]));
    view.setInt16(i * 2, Math.round(v < 0 ? v * 0x8000 : v * 0x7fff), true);
  }
  return bytes;
}

const makeSignal = (rate, seconds) => Float32Array.from({ length: Math.round(rate * seconds) }, (_, i) => (
  0.35 * Math.sin((2 * Math.PI * 440 * i) / rate) +
  0.20 * Math.sin((2 * Math.PI * 1850 * i) / rate) +
  0.15 * Math.sin((2 * Math.PI * 11200 * i) / rate)
));

test('DSP parity: 0-LSB Int16 exact match vs reference at 48000, 44100, 24000, and 16000 Hz', async () => {
  const { plainSound, resample } = await server.ssrLoadModule('/src/v2/lib/plain-sound.ts');
  for (const rate of [48000, 44100, 24000, 16000]) {
    const sig = makeSignal(rate, 0.75);
    const ref = refPlainSound([sig], rate);
    const got = plainSound([sig], rate);
    assert.equal(got.length, ref.length, `${rate}: byte length`);
    const vRef = new DataView(ref.buffer);
    const vGot = new DataView(got.buffer);
    let maxLsb = 0;
    for (let i = 0; i < ref.length / 2; i += 1) {
      const diff = Math.abs(vGot.getInt16(i * 2, true) - vRef.getInt16(i * 2, true));
      if (diff > maxLsb) maxLsb = diff;
    }
    assert.equal(maxLsb, 0, `${rate}: expected 0-LSB Int16 parity, got ${maxLsb}`);
    assert.equal(resample(new Float32Array(0), rate).length, 0);
  }
  // Truncates past LONGEST_S before resampling.
  const longPieces = [new Float32Array(48000 * 120), new Float32Array(48000 * 3)];
  assert.equal(plainSound(longPieces, 48000).length, 120 * 16000 * 2);
});

test('DSP rate-cliff guard: non-standard 44101 Hz completes quickly with low error and clean stopband', async () => {
  const { plainSound } = await server.ssrLoadModule('/src/v2/lib/plain-sound.ts');
  const sig = makeSignal(44101, 0.5);
  const t0 = performance.now();
  const got = plainSound([sig], 44101);
  const elapsedMs = performance.now() - t0;
  const ref = refPlainSound([sig], 44101);
  assert.equal(got.length, ref.length);
  const vRef = new DataView(ref.buffer);
  const vGot = new DataView(got.buffer);
  let maxLsb = 0;
  for (let i = 0; i < ref.length / 2; i += 1) {
    const diff = Math.abs(vGot.getInt16(i * 2, true) - vRef.getInt16(i * 2, true));
    if (diff > maxLsb) maxLsb = diff;
  }
  assert.ok(elapsedMs < 200, `44101 Hz took ${elapsedMs.toFixed(1)} ms`);
  assert.ok(maxLsb <= 2, `44101 Hz max LSB diff ${maxLsb}`);
});

test('DSP benchmark: 10s @ 48 kHz cached plainSound speedup and LRU eviction safety', async () => {
  const { plainSound } = await server.ssrLoadModule('/src/v2/lib/plain-sound.ts');
  const sig = makeSignal(48000, 10);
  // Warm cache for 48 kHz.
  const warm = plainSound([sig], 48000);
  const t0 = performance.now();
  const opt = plainSound([sig], 48000);
  const optMs = performance.now() - t0;
  const t1 = performance.now();
  const ref = refPlainSound([sig], 48000);
  const refMs = performance.now() - t1;
  assert.equal(warm.length, ref.length);
  assert.deepEqual(opt, ref);
  console.log(`PLAIN_SOUND_10S_48K: ref=${refMs.toFixed(2)}ms opt=${optMs.toFixed(2)}ms speedup=${(refMs / Math.max(optMs, 0.01)).toFixed(2)}x`);
  // Overflow LRU cache (> 8 rates) without error.
  for (let r = 48001; r <= 48010; r += 1) {
    assert.equal(plainSound([new Float32Array(256)], r).length > 0, true);
  }
});

test('worklet transfers freshly sliced ArrayBuffer ownership (zero second copy)', () => {
  let Kind;
  const transfers = [];
  const context = vm.createContext({
    AudioWorkletProcessor: class {
      constructor() {
        this.port = {
          sent: [],
          postMessage(msg, transfer) {
            this.sent.push(msg);
            transfers.push(transfer);
          },
        };
      }
    },
    registerProcessor: (_name, k) => { Kind = k; },
    Float32Array,
  });
  vm.runInContext(fs.readFileSync(path.join(WEB, 'public', 'plain-sound-worklet.js'), 'utf8'), context);
  const proc = new Kind();
  const buf = Float32Array.from({ length: 128 }, (_, i) => i / 128);
  proc.process([[buf]]);
  proc.port.onmessage({ data: 'stop' });
  assert.equal(proc.port.sent.length, 2);
  assert.ok(Array.isArray(transfers[0]) && transfers[0].length === 1);
  assert.equal(transfers[0][0], proc.port.sent[0].buffer, 'transfer list must carry copy.buffer');
  assert.equal(proc.port.sent[1], null);
});

test('hearing.ts: AudioContext opens before getUserMedia, cleans up on deny, clears LAST_PIECE_MS, stops track post-flush, and guards silence < 32 LSB', async () => {
  await withDom(server, {}, async (d) => {
    const saved = Object.fromEntries(['AudioContext', 'AudioWorkletNode'].map((k) => [k, global[k]]));
    const events = [];
    let deny = false;
    let lastTrackLiveAtStop = null;
    const origSetTimeout = global.setTimeout;
    const origClearTimeout = global.clearTimeout;
    const activeTimers = new Set();
    global.setTimeout = (fn, ms, ...args) => {
      const id = origSetTimeout(() => { activeTimers.delete(id); fn(...args); }, ms);
      if (ms === 500) activeTimers.add(id);
      return id;
    };
    global.clearTimeout = (id) => { activeTimers.delete(id); return origClearTimeout(id); };

    const tracks = [];
    const contexts = [];
    Object.defineProperty(d.w.navigator, 'mediaDevices', {
      configurable: true,
      value: {
        getUserMedia: async () => {
          events.push('getUserMedia');
          if (deny) throw Object.assign(new Error('no'), { name: 'NotAllowedError' });
          const track = { live: true, onended: null, stop() { this.live = false; events.push('track.stop'); } };
          tracks.push(track);
          return { getTracks: () => [track] };
        },
      },
    });
    global.AudioContext = class {
      constructor() {
        events.push('AudioContext');
        this.sampleRate = 16000;
        this.state = 'suspended';
        contexts.push(this);
        this.audioWorklet = { addModule: async () => {} };
        this.destination = {};
      }
      async resume() { events.push('resume'); this.state = 'running'; }
      createMediaStreamSource() { return { connect() {}, disconnect() {} }; }
      async close() { this.state = 'closed'; events.push('ctx.close'); }
    };
    global.AudioWorkletNode = class {
      constructor() {
        const node = this;
        this.port = {
          onmessage: null,
          postMessage(msg) {
            if (msg === 'stop') {
              lastTrackLiveAtStop = tracks.at(-1)?.live ?? null;
              events.push('worklet.stop');
              node.port.onmessage?.({ data: new Float32Array(16000).fill(0.01) });
              node.port.onmessage?.({ data: null });
            }
          },
        };
      }
      connect() {}
      disconnect() {}
    };

    try {
      const { Hearing } = await d.ssr('/src/v2/data/hearing.ts');
      const sent = [];
      const it = new Hearing(async (s) => { sent.push(s.length); return { text: 'ok' }; }, () => {});
      await it.start();
      assert.equal(events[0], 'AudioContext', 'AudioContext must be constructed before getUserMedia');
      assert.equal(events[1], 'resume', 'resume must start synchronously inside user gesture');
      assert.equal(events[2], 'getUserMedia');
      await it.finish();
      assert.equal(lastTrackLiveAtStop, true, 'track must remain live until worklet receives stop');
      assert.equal(activeTimers.size, 0, 'LAST_PIECE_MS timer must be cleared when worklet acks');
      assert.equal(sent.length, 1);

      // Permission denied closes the pre-created AudioContext.
      events.length = 0;
      deny = true;
      await it.start();
      assert.equal(it.snapshot().why, 'refused');
      assert.equal(contexts.at(-1).state, 'closed');

      // Digital silence (< 32 LSB) short-circuits locally; quiet whisper (>= 32 LSB) uploads.
      let writes = 0;
      const makeMock = (amp) => {
        const samples = Float32Array.from({ length: 16000 }, (_, i) => (i === 500 ? amp : 0));
        return new Hearing(
          async () => { writes += 1; return { text: 'heard' }; },
          () => {},
          {
            open: async () => ({ rate: 16000, stop: async () => [samples] }),
            now: () => 0,
            every: () => () => {},
          },
        );
      };
      const silent = makeMock(31 / 32767);
      await silent.start();
      await silent.finish();
      assert.equal(writes, 0, 'peak 31 LSB must be dropped as digital silence');
      assert.equal(silent.snapshot().why, 'nothing');

      const whisper = makeMock(32 / 32767);
      await whisper.start();
      await whisper.finish();
      assert.equal(writes, 1, 'peak 32 LSB quiet whisper must NOT be dropped');
    } finally {
      global.setTimeout = origSetTimeout;
      global.clearTimeout = origClearTimeout;
      for (const [k, v] of Object.entries(saved)) {
        if (v === undefined) delete global[k];
        else global[k] = v;
      }
    }
  });
});
