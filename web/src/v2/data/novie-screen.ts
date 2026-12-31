// The live picture of Novie's computer: opens the view, draws it into an element with noVNC, and comes back by itself after a break. This line is for watching only:
// the server never passes on what a page sends here (rs/crates/screen-view). While he has taken over, noVNC also turns touches and keys into messages; they are taken
// off this line and handed to the other one (novie-hand.ts). Nothing is done with a clipboard text that might arrive.
import type RFB from '@novnc/novnc';

export const SCREEN_PATH = '/api/novie-screen/live';

/** Why there is no picture: her computer is silent, it did not accept Noevia, three views are open already, or this device lost Noevia itself. */
export type NoPicture = 'silent' | 'refused' | 'busy' | 'lost';
export type ScreenState = { at: 'connecting' } | { at: 'live'; width: number; height: number } | { at: 'off'; why: NoPicture; since: number };

/** The reason in a close code (screen-view's `Why::code`). `null`: the hour is over or the session changed, so ask again at once. */
export function reasonOf(code: number): NoPicture | null {
  if (code === 4001 || code === 4003) return 'silent';
  if (code === 4002) return 'refused';
  if (code === 4004) return 'busy';
  return code === 4005 ? null : 'lost';
}

/** Wait before try number `n` (from 0): one second, then longer, half a minute at most. */
export const waitBefore = (n: number): number => [1, 2, 4, 8, 15][n] * 1000 || 30_000;

/** The server hears from her computer every ten to twenty seconds even when nothing moves. Silence longer than this means the line is dead. */
const SILENCE_MS = 35_000;
/** The same while he has her computer: what he types goes out as long as the line counts as alive, so it is believed no longer than it must be. */
const HELD_SILENCE_MS = 22_000;
/** A phone that comes back from another app can hang while it opens the line. The first try is given up after this; the server itself needs ten seconds at most. */
const OPEN_MS = 12_000;
/** A new view counts as live once there is something to see on it. Looked at this often. Half of it is enough; after a
 *  second anything is; and after eight seconds her screen really is black. */
const LOOK_MS = 200;
const ANYTHING_AFTER = 5;
const BLACK_AFTER = 40;

/** How much of it is drawn, 0 to 1. A new view starts all black. Where that can't be told, all of it. */
function drawn(canvas: HTMLCanvasElement | null): number {
  const small = document.createElement('canvas');
  small.width = 16;
  small.height = 10;
  const pen = canvas && small.getContext?.('2d', { willReadFrequently: true });
  if (!pen) return 1;
  pen.drawImage(canvas, 0, 0, 16, 10);
  const dots = pen.getImageData(0, 0, 16, 10).data;
  let lit = 0;
  for (let i = 0; i < dots.length; i += 4) if (dots[i] || dots[i + 1] || dots[i + 2]) lit += 1;
  return lit / (dots.length / 4);
}
/** Clears every canvas in `target`, shrinks its backing store to 0x0, and removes all child nodes. */
function wipeCanvases(target: HTMLElement): void {
  for (const c of target.querySelectorAll('canvas')) {
    try { c.getContext?.('2d')?.clearRect(0, 0, c.width, c.height); } catch { /* ignore */ }
    c.width = 0;
    c.height = 0;
    c.remove();
  }
  target.replaceChildren();
}

type Viewer = Pick<RFB, 'viewOnly' | 'scaleViewport' | 'clipViewport' | 'dragViewport' | 'focusOnClick' | 'background' | 'disconnect' | 'focus'>;
export interface ScreenTools {
  load: () => Promise<new (target: HTMLElement, channel: WebSocket, options: { shared: boolean }) => Viewer>;
  open: () => WebSocket;
}
const TOOLS: ScreenTools = {
  load: () => import('@novnc/novnc').then((m) => m.default),
  open: () => new WebSocket(new URL(SCREEN_PATH, window.location.href.replace(/^http/, 'ws'))),
};

/** What he does on the picture while he has it. */
export interface Grip {
  /** noVNC's key and pointer messages. */
  touch: (message: Uint8Array) => void;
  /** Real size, moved about by dragging, instead of all of it. */
  near: boolean;
  /** Fingers instead of a mouse: tapping the picture must not close the phone's keyboard. */
  fingers: boolean;
}
export interface Watching {
  stop: () => void;
  /** Lets him use the picture, or only watch again (`null`). Holds for later views too. */
  grip: (grip: Grip | null) => void;
  /** Sends the keyboard to the picture. */
  focus: () => void;
}

/** Shows the screen in `target` until it is stopped. A hidden tab watches nothing, unless he has her computer; coming back opens the view again. */
export function watchScreen(target: HTMLElement, tell: (state: ScreenState) => void, tools: ScreenTools = TOOLS): Watching {
  let over = false;
  let grip: Grip | null = null;
  let shown: Viewer | null = null;
  let turn = 0; // the attempt that counts; an older one that answers late is ignored
  let end: (() => void) | null = null;
  let tries = 0;
  let since = 0;
  let barred = 0; // same cooldown for every close reason so nothing reveals why or hammers the server
  let timer: number | undefined;

  let heardAt = 0;
  let rearm: (() => void) | null = null;
  const silence = () => (grip ? HELD_SILENCE_MS : SILENCE_MS);
  let canvas: HTMLCanvasElement | null = null;

  const say = (state: ScreenState) => { tell(state); };
  const leave = () => {
    turn += 1;
    window.clearTimeout(timer);
    const liveCanvas = canvas;
    canvas = null;
    wipeCanvases(target);
    if (liveCanvas) {
      try { liveCanvas.getContext?.('2d')?.clearRect(0, 0, liveCanvas.width, liveCanvas.height); } catch { /* ignore */ }
      liveCanvas.width = 0;
      liveCanvas.height = 0;
      liveCanvas.remove();
    }
    end?.();
    end = null;
    rearm = null;
    shown = null;
    wipeCanvases(target);
  };
  const fit = (viewer: Viewer) => {
    const near = !!grip?.near;
    viewer.viewOnly = !grip;
    viewer.focusOnClick = !!grip && !grip.fingers;
    viewer.scaleViewport = !near;
    viewer.clipViewport = near;
    viewer.dragViewport = near;
  };
  // Exact same retry rhythm and cooldown for every close reason.
  const failed = (why: NoPicture | null) => {
    leave();
    since ||= Date.now();
    const wait = waitBefore(tries);
    barred = Date.now() + wait;
    say({ at: 'off', why: why ?? 'lost', since });
    timer = window.setTimeout(connect, wait);
    tries += 1;
  };
  const connect = async () => {
    leave();
    if (over || (document.visibilityState === 'hidden' && !grip)) return;
    const mine = turn;
    let Screen: Awaited<ReturnType<ScreenTools['load']>>;
    try { Screen = await tools.load(); } catch { if (mine === turn) failed('lost'); return; }
    if (mine !== turn) return;
    const line = tools.open();
    line.binaryType = 'arraybuffer';
    // Keys (4) and the pointer (5) never go out on this line, whoever asks for it.
    const watch = line.send.bind(line);
    line.send = (data) => {
      const m = data instanceof Uint8Array ? data : null;
      if (m?.[0] === 4 || m?.[0] === 5) grip?.touch(m); else watch(data);
    };
    const viewer = new Screen(target, line, { shared: true });
    fit(viewer);
    viewer.background = 'transparent';
    shown = viewer;
    let quiet: number | undefined;
    let shut = false; // the viewer cleans up after itself when the line closes, and complains when asked again
    end = () => { window.clearTimeout(quiet); if (!shut) viewer.disconnect(); };
    let messages = 0;
    const patience = () => (messages < 2 && tries === 0 ? OPEN_MS : silence());
    const wait = () => { window.clearTimeout(quiet); quiet = window.setTimeout(() => { if (mine === turn) failed('lost'); }, Math.max(0, heardAt + patience() - Date.now())); };
    const heard = () => { heardAt = Date.now(); wait(); };
    rearm = wait;
    heard();
    line.addEventListener('message', () => {
      if (mine !== turn) return;
      messages += 1;
      heard();
      // The first message only says how big the screen is; with the second one there is a picture.
      if (messages !== 2) return;
      tries = 0;
      since = 0;
      barred = 0;
      canvas = [...target.querySelectorAll<HTMLCanvasElement>('canvas')].at(-1) ?? null;
      const show = (looks: number) => {
        if (mine !== turn) return;
        const lit = drawn(canvas);
        if (lit < 0.5 && looks < BLACK_AFTER && !(lit > 0 && looks >= ANYTHING_AFTER)) { timer = window.setTimeout(show, LOOK_MS, looks + 1); return; }
        say({ at: 'live', width: canvas?.width || 16, height: canvas?.height || 10 });
      };
      show(0);
    });
    line.addEventListener('close', (e) => { shut = true; if (mine === turn) failed(reasonOf(e.code)); });
  };
  // Going away and coming back is no failure: it starts again without the waits of an earlier one, and says that it is connecting, not that it is live.
  const again = () => {
    leave();
    if (barred > Date.now()) { timer = window.setTimeout(connect, barred - Date.now()); return; }
    barred = 0;
    tries = 0;
    since = 0;
    say({ at: 'connecting' });
    void connect();
  };
  // A phone can wake the page without saying that it had been hidden. Then the line is dead, and its timers stood still too.
  const awake = () => { if (document.visibilityState !== 'hidden' && end && Date.now() - heardAt > silence()) again(); };
  // While he has her computer, a look elsewhere (a password, a code) doesn't end the view.
  const seen = () => {
    if (document.visibilityState !== 'hidden') { if (end) awake(); else again(); return; }
    if (grip) return;
    const open = !!end;
    leave();
    if (open) say({ at: 'connecting' });
  };
  const online = () => { if (end) awake(); else again(); };

  say({ at: 'connecting' });
  void connect();
  document.addEventListener('visibilitychange', seen);
  window.addEventListener('online', online);
  window.addEventListener('pageshow', awake);
  window.addEventListener('focus', awake);
  return {
    stop: () => {
      over = true;
      leave();
      document.removeEventListener('visibilitychange', seen);
      window.removeEventListener('online', online);
      window.removeEventListener('pageshow', awake);
      window.removeEventListener('focus', awake);
    },
    grip: (next) => { grip = next; if (shown) fit(shown); rearm?.(); },
    focus: () => shown?.focus(),
  };
}
