// Main-thread client for draw-blocks.worker.ts: keeps computeBlocksData off the UI thread in browsers,
// falling back to synchronous fromBlocks only when Web Workers are unavailable (e.g. Node unit tests).
import { fromBlocks, pictureFromBlocksData, type BlocksData } from './draw-scene';
import type { Picture } from './pictures';

let worker: Worker | null = null;
let workerFailed = false;
let nextId = 1;
const pending = new Map<number, (data: BlocksData | null) => void>();

function getWorker(): Worker | null {
  if (workerFailed || typeof Worker === 'undefined') return null;
  if (worker) return worker;
  try {
    const w = new Worker(new URL('./draw-blocks.worker.ts', import.meta.url), { type: 'module' });
    w.onmessage = (event: MessageEvent<{ id: number; data: BlocksData | null }>) => {
      const done = pending.get(event.data.id);
      if (!done) return;
      pending.delete(event.data.id);
      done(event.data.data);
    };
    w.onerror = () => {
      workerFailed = true;
      for (const [, done] of pending) done(null);
      pending.clear();
      w.terminate();
      worker = null;
    };
    worker = w;
    return w;
  } catch {
    workerFailed = true;
    return null;
  }
}

export async function buildBlocksPicture(raw: unknown, signal?: AbortSignal): Promise<Picture | null> {
  if (signal?.aborted) return null;
  const w = getWorker();
  if (!w) {
    // 5c: in a browser, never fall back to computing blocks on the main thread when the worker fails.
    if (typeof window !== 'undefined' && typeof Worker !== 'undefined') return null;
    return fromBlocks(raw);
  }
  const id = nextId++;
  const data = await new Promise<BlocksData | null>((resolve) => {
    const onAbort = () => {
      if (pending.delete(id)) resolve(null);
    };
    pending.set(id, (res) => {
      signal?.removeEventListener('abort', onAbort);
      resolve(res);
    });
    signal?.addEventListener('abort', onAbort, { once: true });
    w.postMessage({ id, raw });
  });
  if (signal?.aborted || !data) return null;
  return pictureFromBlocksData(data);
}
