// Dedicated Web Worker for heavy 3D block SDF sampling (computeBlocksData) so phones never stall.
// Same-origin module bundled by Vite (`worker-src 'self'`). Zero network, zero DOM.
import { computeBlocksData, type BlocksData } from './draw-scene';

interface RequestMsg {
  id: number;
  raw: unknown;
}

interface ResponseMsg {
  id: number;
  data: BlocksData | null;
}

self.onmessage = (event: MessageEvent<RequestMsg>) => {
  const { id, raw } = event.data ?? { id: 0, raw: null };
  let data: BlocksData | null = null;
  try {
    data = computeBlocksData(raw);
  } catch {
    data = null;
  }
  const reply: ResponseMsg = { id, data };
  self.postMessage(reply);
};
