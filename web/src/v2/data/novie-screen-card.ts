// View-only screen card (contract: hub/lanes/novie/SCREEN-CARD.md).
// Opens /api/novie-tab/screen-card[?task=<uuid>] only while the door says {"shown":true}. The server checks the door
// at least every second and closes the line the instant it isn't. When the line closes, the tab hides, or the card
// unmounts, the viewer disconnects, every canvas is cleared and shrunk to 0x0 to free memory, and nothing is kept.
import type RFB from '@novnc/novnc';

export const SCREEN_CARD_PATH = '/api/novie-tab/screen-card';

export const screenCardUrl = (task?: string | null): string =>
  task ? `${SCREEN_CARD_PATH}?task=${encodeURIComponent(task)}` : SCREEN_CARD_PATH;

/** Strictly `{"shown": true}` with no extra keys. Anything else is absent. */
export function isScreenCardShown(raw: unknown): boolean {
  return !!raw && typeof raw === 'object' && !Array.isArray(raw)
    && (raw as { shown?: unknown }).shown === true
    && Object.keys(raw as object).length === 1;
}

/** Strictly an integer in 0..=100. Anything else is absent. */
export function memoryPercentOf(raw: unknown): number | null {
  return typeof raw === 'number' && Number.isInteger(raw) && raw >= 0 && raw <= 100 ? raw : null;
}

/** Client-side gate mirroring server PageReader::strict(): allows only RFB opening (14 bytes),
 *  SetPixelFormat (0), SetEncodings (2), and FramebufferUpdateRequest (3). Rejects 4 (key), 5 (pointer),
 *  6 (clipboard), and any other message type. */
export class ScreenCardGate {
  private opening = 0;
  private skip = 0;
  private head: number[] = [];

  allow(data: unknown): boolean {
    let bytes: Uint8Array;
    if (data instanceof Uint8Array) bytes = data;
    else if (data instanceof ArrayBuffer) bytes = new Uint8Array(data);
    else if (ArrayBuffer.isView(data)) bytes = new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
    else return false;
    let i = 0;
    while (i < bytes.length) {
      if (this.skip > 0) {
        const take = Math.min(this.skip, bytes.length - i);
        this.skip -= take;
        i += take;
        continue;
      }
      const b = bytes[i++]!;
      if (this.opening < 14) {
        this.opening += 1;
        continue;
      }
      this.head.push(b);
      const [kind] = this.head;
      if (kind === 0) { this.head.length = 0; this.skip = 19; }
      else if (kind === 3) { this.head.length = 0; this.skip = 9; }
      else if (kind === 2) {
        if (this.head.length === 4) {
          const count = (this.head[2]! << 8) | this.head[3]!;
          this.head.length = 0;
          this.skip = count * 4;
        }
      } else {
        this.head.length = 0;
        return false;
      }
    }
    return true;
  }
}

type Viewer = Pick<RFB, 'viewOnly' | 'scaleViewport' | 'clipViewport' | 'dragViewport' | 'focusOnClick' | 'background' | 'disconnect'>;
export interface ScreenCardTools {
  load: () => Promise<new (target: HTMLElement, channel: WebSocket, options: { shared: boolean }) => Viewer>;
  open: (url: string) => WebSocket;
}

const DEFAULT_TOOLS: ScreenCardTools = {
  load: () => import('@novnc/novnc').then((m) => m.default),
  open: (url) => new WebSocket(new URL(url, window.location.href.replace(/^http/, 'ws'))),
};

/** Clears every canvas inside `target`, shrinks backing stores to 0x0, and removes all child nodes. */
export function wipeCanvases(target: HTMLElement): void {
  const canvases = target.querySelectorAll('canvas');
  for (const canvas of canvases) {
    try {
      const ctx = canvas.getContext?.('2d');
      ctx?.clearRect(0, 0, canvas.width, canvas.height);
    } catch { /* ignore */ }
    canvas.width = 0;
    canvas.height = 0;
    canvas.remove();
  }
  target.replaceChildren();
}

/** Opens the view-only screen card line into `target`. Calls `onGone` once when it ends for any reason. Never reconnects. */
export function watchScreenCard(
  target: HTMLElement,
  task: string | null,
  onGone: () => void,
  tools: ScreenCardTools = DEFAULT_TOOLS,
): () => void {
  let done = false;
  let viewer: Viewer | null = null;
  let socket: WebSocket | null = null;
  let shut = false;

  const finish = (notify: boolean) => {
    if (done) return;
    done = true;
    document.removeEventListener('visibilitychange', onHide);
    const v = viewer;
    const s = socket;
    viewer = null;
    socket = null;
    wipeCanvases(target);
    if (v && !shut) {
      try { v.disconnect(); } catch { /* ignore */ }
    }
    if (s && s.readyState !== 3) {
      try { s.close(1000, ''); } catch { /* ignore */ }
    }
    wipeCanvases(target);
    if (notify) onGone();
  };

  const onHide = () => {
    if (document.visibilityState === 'hidden') finish(true);
  };

  if (document.visibilityState === 'hidden') {
    finish(true);
    return () => {};
  }
  document.addEventListener('visibilitychange', onHide);

  void (async () => {
    let Screen: Awaited<ReturnType<ScreenCardTools['load']>>;
    try {
      Screen = await tools.load();
    } catch {
      finish(true);
      return;
    }
    if (done || document.visibilityState === 'hidden') {
      finish(true);
      return;
    }
    let line: WebSocket;
    try {
      line = tools.open(screenCardUrl(task));
    } catch {
      finish(true);
      return;
    }
    socket = line;
    line.binaryType = 'arraybuffer';
    const gate = new ScreenCardGate();
    const rawSend = line.send.bind(line);
    line.send = (data) => {
      if (gate.allow(data)) rawSend(data);
    };
    const rfb = new Screen(target, line, { shared: true });
    rfb.viewOnly = true;
    rfb.focusOnClick = false;
    rfb.scaleViewport = true;
    rfb.clipViewport = false;
    rfb.dragViewport = false;
    rfb.background = 'transparent';
    viewer = rfb;
    line.addEventListener('close', () => { shut = true; finish(true); });
    line.addEventListener('error', () => { shut = true; finish(true); });
  })();

  return () => finish(false);
}
