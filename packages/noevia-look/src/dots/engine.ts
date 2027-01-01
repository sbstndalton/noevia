// One fixed set of dots draws the moving background: COUNT dots, made once, and nothing adds or takes one away. Another picture only gives the same dots new places. What waits for his
// answer is one yellow light with a short tail, lent from the dust, and answered it goes out and is dust again. Canvas 2D in flat colours of the page. A picture moves only while she
// works, or where his finger is. It lies behind the talk: where words stand over it there are fewer bright dots, and right behind a letter each is as faint as a dot may be. While
// something waits, its light wanders like a star and the dust drifts with it, slowly. Otherwise all is still and nothing is drawn; a hidden page draws nothing either. In the next face what only waits drifts for a minute and then stands (`drifts`).
//   PICTURE  what she is doing    HORIZON  the one calm line under every picture    FIELD  quiet dust over the whole page
import { clamp, COUNT, FIELD, hill, HORIZON, PICTURE, PICTURES, rng, sound, WORKING_MOON_DOTS, WORKING_MOON_SLOTS, workingMoonAt, type Dot, type Picture } from './pictures';
import { fresh, type Counted } from './count';
import { Words } from './words';
import { arrange, ARRIVE_FLOW, BURST, colourOf, DONE_FLOW, MAX_TASKS, ROOM, steerTask, SWARM, TAIL, type TaskItem, type TaskLight, type TaskState } from './lights';

export { COUNT, MAX_TASKS, SWARM, TAIL, type TaskItem, type TaskState };
const TAU = Math.PI * 2;
/** Where the dust begins in every list. Only dust is ever lent. */
const DUST = PICTURE + HORIZON;
/** Seconds of sky drift between redraws of the cached dust/horizon layer (dust moves at most 0.85 px/s, settles within 0.78s < 1.0s). */
const DUST_STEP = 1.0;
/** A light and its tail. */
export const LIGHT = 9;
/** O(1) lookup from Saturn picture slot -> working-moon dot index (0..13) or 255 for normal ring/sphere dots. */
const WORK_MOON_RANK = (() => {
  const rank = new Uint8Array(PICTURE).fill(255);
  WORKING_MOON_SLOTS.forEach((slot, n) => { rank[slot] = n; });
  return rank;
})();
const smooth = (t: number): number => { const z = clamp(t, 0, 1); return z * z * (3 - 2 * z); };

/** Motion, all in one place. */
export const MOTION = {
  speed: 8.5, // spring rate of a dot on its way (1/s): about 0.7 s to arrive, never overshoots
  sweep: 0.24, // s between the first and the last dot leaving, left to right
  arc: 1.5, // how far the path bends; every dot bends the same way
  light: 6, // spring rate of a light and its tail
  dust: 4, // and of dust, which goes home without hurry
  goes: 0.7, // s until a stopped, failed, or answered light sinks into the dust
  goesDone: 0.9, // s until a completed (Done) light swells and goes out in place
  flow: { speed: 170, band: 90, life: 1.7 }, // px/s, px and s of the colour that runs out from a light when it comes
  ring: { speed: 330, band: 34, life: 1.15 }, // and of the ring from a finger that taps
  finger: 58, // px around a finger in which dots make way
  rests: 1500, // ms after which a finger that doesn't move is none
  calmFps: 30, // while only the picture moves
  gentle: 0.3, // how fast a picture moves that is only to be there, and as seldom drawn as the sky
  slow: 24, // fewer than this for four seconds, and the dots are drawn less finely
  skyFps: 15, // while only the sky does
  skyPace: 0.45, // and how fast it turns then
  idleFps: 9, // after 60 s idle on the next face: slow gentle drift (8-10 fps) instead of stopping dead
  idlePace: 0.35, // how slowly the sky drifts during idle
  drifts: 60, // s for which lights that only wait drift at full pace in the next face, after they have come or changed
  settles: 4, // the last of those, in which they ease down to the idle pace
  idleRest: 300, // 5 more minutes of slow drift without use, then rest still (0 frames) until touch or real change
  quietRest: 45, // s after which quiet Saturn slows down softly and stands still (0 frames)
  quietEase: 4, // s of soft ease-down before standing still
  quietWake: 1, // s of soft ease-in when waking from rest
  dim: 0.12, // no dot is ever fainter than this but one that goes out, and none right behind a word is brighter
  fewer: 0.58, // so many of the picture's dots step back where the talk lies over it
  under: 0.36, // and the others lose so much of their brightness
};

/** What every picture needs above and below its middle, in its own units, and the px below it that belong to the horizon: so it ends above the words that begin there. */
const FITS = { above: 0.95, below: 1.19, line: 28 };

/** Flat colours of the page. `flow`: twelve steps from the ink to the yellow, so that a wave has no edge. `dust` is for dots right behind words; null: no colour leaves the words readable, and there is none behind them (and the count says so). */
export interface Colours { ink: string; accent?: string; dust: string | null; yellow: string; flow: readonly string[]; green?: string; greenFlow?: readonly string[] }
export interface Rect { x: number; y: number; w: number; h: number }
/** A frosted glass box on the page. Dots behind it draw soft instead of grey. */
export interface GlassBox { x: number; y: number; w: number; h: number; thick?: boolean; /** The phone's whole-screen sheet: every dot is a little soft and none brighter for it. How much light is left is the canvas's own opacity (next/side/side.css). */ sheet?: boolean }
/** `flow`: a colour runs out through the dots. Without it, a ring that only moves them a little. */
interface Wave { x: number; y: number; t: number; flow: boolean; hue?: 2 | 3; speed?: number; band?: number; life?: number; done?: boolean }

export class NoeviaDots {
  readonly x = new Float32Array(COUNT); readonly y = new Float32Array(COUNT);
  private vx = new Float32Array(COUNT); private vy = new Float32Array(COUNT); private a = new Float32Array(COUNT); private s = new Float32Array(COUNT);
  private tx = new Float32Array(COUNT); private ty = new Float32Array(COUNT); private ta = new Float32Array(COUNT); private ts = new Float32Array(COUNT); private wait = new Float32Array(COUNT);
  private slot = Uint16Array.from({ length: PICTURE }, (_, i) => i);
  private drawOrder = Uint16Array.from({ length: PICTURE }, (_, i) => i);
  private drawOrderDirty = false;
  /** Where each dot of dust lives: [across, down (0 to 1 beside the picture, 1 to 2 below it), brightness, size]. */
  private lives: [number, number, number, number][] = [];
  /** 1 for dust that is lent to a light. */
  private lent = new Uint8Array(COUNT);
  /** 0 ink (white), 1 accent, 2 yellow (needs), 3 green (ready). */
  private dotColour = new Uint8Array(COUNT);
  /** 1 when a picture dot uses the accent colour. */
  private picColour = new Uint8Array(PICTURE);
  /** What waits for his answer: its light first, then the tail. null: nothing does. */
  private waits: { id: string; crew: number[]; /** Words stand where it wanders: it is beside them, and its tail goes straight up. */ aside: boolean } | null = null;
  /** Up to MAX_TASKS active task lights, each borrowing its dots from the dust. */
  private taskList: TaskLight[] = [];
  private tasksKnown = false;
  /** Dots of a light that goes out: how bright each was, for how long already, total duration, and whether it is the head dot (for bloom). */
  private going: { i: number; a: number; t: number; dur: number; head?: boolean }[] = [];
  /** His finger on the background, in px of the canvas, with how fast it goes. */
  private finger: { x: number; y: number; vx: number; vy: number; at: number; gone: boolean } | null = null;
  private waves: Wave[] = [];
  /** Rare plain white shooting star in the quiet sky (never yellow or green: those mean a task). */
  private star: { x: number; y: number; vx: number; vy: number; t: number; life: number } | null = null;
  private starIn = 5;
  private starSeq = 1;
  private lens: readonly GlassBox[] = [];
  private lensMinX = Infinity; private lensMaxX = -Infinity; private lensMinY = Infinity; private lensMaxY = -Infinity;
  private clearBuf: [number, number, number][] = [];
  private quietBuf: number[] = [];
  private leavesSet = new Set<number>();
  private dustCanvas: HTMLCanvasElement | null = null;
  private dustPen: CanvasRenderingContext2D | null = null;
  private dustDirty = true;
  private dustSky = -Infinity;
  private dustCount = 0;
  private dustShown = false;
  private dustSettled = false;
  private dustHadFar = false;
  private dirtyRect: [number, number, number, number] | null = null;
  private frost: (HTMLCanvasElement | null)[] = [null, null, null, null];
  private halo: (HTMLCanvasElement | null)[] = [null, null, null, null];
  private readonly paletteCanvases: HTMLCanvasElement[] = [];
  private stamps: { ink: HTMLCanvasElement; accent: HTMLCanvasElement; yellow: HTMLCanvasElement; green: HTMLCanvasElement; flow: HTMLCanvasElement[]; greenFlow: HTMLCanvasElement[] } | null = null;
  private dotSprites: (HTMLCanvasElement[] | null)[] = [null, null];
  private spriteDpr = 0;
  private spriteCols: [string, string] = ['', ''];
  private picture: Picture = PICTURES.rest;
  private stage: Rect = { x: 0, y: 0, w: 1, h: 1 };
  private W = 0; private H = 0; private floor = 0; private R = 1; private cx = 0; private cy = 0; private dpr = 1;
  /** The picture's time, and the sky's: the star and the dust move on also while the picture stands still. */
  private clock = 0; private sky = 0; private last = 0; private fade = 1; private raf = 0;
  /** For so many seconds dots are on their way to a new place: those are drawn as often as the screen can. */
  private hurry = 0;
  /** For so many seconds more what only waits for him drifts at full pace, then idleLeft more seconds at slow drift before resting still. */
  private drift = 0;
  private idleLeft = 0;
  private quietLeft = MOTION.quietRest;
  private quietAge = MOTION.quietWake;
  private waitTimer = 0;
  /** When the talk last went over it. With a finger on it as well, thirty drawings a second are enough: scrolling comes first. */
  private scrolled = -Infinity;
  /** So many points drawn for one of the page. A device that can't hold `slow` pictures a second drops softness, then points, then sky pace, once each. */
  private points = 3; private span = 0; private shown = 0; private softOff = false; private skySlow = false;
  private dust: string | null = null; private started = false; private known = false; private away = false; private disposed = false; private workMoonOn = false; private leftAt = -Infinity;
  private o: Dot = { u: 0, v: 0, s: 1.75, a: 1 };
  private readonly pen: CanvasRenderingContext2D;
  private readonly back: HTMLCanvasElement;
  /** Where words stand. */
  words = new Words();
  /** Where the talk begins over the picture, as drawn: it follows slowly, so nothing jumps. */
  private cover: number | null = null;
  /** She is at something: only then does a picture move. */
  working = false;
  /** True when nobody can tell the current state: nothing moves, not even orbiting moons or drifting dust. */
  still = false;
  /** The picture hardly moves: she writes. A device too slow even for that shows it still. */
  gentle = false; private tired = false;
  /** True on the next face: uses the concept geometry and 30 fps sky (falling back to 15 fps on slow devices). */
  concept = false;
  /** Halo strength round merged task/question light heads (0 = off). */
  glow = 0;
  reduced: boolean;
  /** Told once when a picture could not be drawn; nothing is drawn after that. */
  broken: (error: unknown) => void = () => undefined;
  readonly stats: Counted;

  /** back: the canvas behind the page. */
  constructor({ back, reduced = false, stats = fresh() }: { back: HTMLCanvasElement; reduced?: boolean; stats?: Counted }) {
    this.back = back; this.pen = back.getContext('2d')!; this.reduced = reduced; this.stats = stats;
    const r = rng(7);
    for (let i = 0; i < FIELD; i++) this.lives.push([r(), i % 5 < 3 ? Math.pow(r(), 0.9) : 1 + r(), 0.16 + r() * 0.3, 0.9 + r() * 0.7]);
    document.addEventListener('visibilitychange', this.turned);
    if (typeof window !== 'undefined' && typeof window.addEventListener === 'function') window.addEventListener('keydown', this.nudged, { passive: true });
  }

  /** The page's own colours; nothing is mixed here. */
  paint(colours: Colours, immediate = false): void {
    if (this.disposed) return;
    // Keep one set of stamp surfaces across colour frames. Resetting the size
    // clears the previous tint, including the translucent edge of each stamp.
    let slot = 0;
    const surface = (size: number) => {
      const c = this.paletteCanvases[slot++] ??= document.createElement('canvas');
      c.width = c.height = size;
      return c;
    };
    const stamp = (col: string): HTMLCanvasElement => {
      const c = surface(12);
      const p = c.getContext('2d')!; p.fillStyle = col; p.beginPath(); p.arc(6, 6, 5.5, 0, TAU); p.fill();
      return c;
    };
    const ink = stamp(colours.ink), flow = colours.flow.map(stamp);
    const green = colours.green ? colours.green : null;
    const soft = (col: string | null | undefined, stops: readonly [number, number][]): HTMLCanvasElement | null => {
      if (!col || !/^#[0-9a-fA-F]{6}$/.test(col)) return null;
      const c = surface(48);
      const p = c.getContext('2d')!; if (!p.createRadialGradient) return null;
      const g = p.createRadialGradient(24, 24, 0, 24, 24, 24);
      for (const [at, a] of stops) g.addColorStop(at, col + Math.round(a * 255).toString(16).padStart(2, '0'));
      p.fillStyle = g; p.fillRect(0, 0, 48, 48); return c;
    };
    const palette = [colours.ink, colours.accent ?? colours.ink, colours.yellow, green];
    this.frost = palette.map((col) => soft(col, [[0, 1], [0.35, 0.72], [0.7, 0.2], [1, 0]]));
    this.halo = palette.map((col) => soft(col, [[0, 0.5], [0.25, 0.24], [0.6, 0.06], [1, 0]]));
    this.stamps = { ink, accent: colours.accent ? stamp(colours.accent) : ink, yellow: stamp(colours.yellow), green: green ? stamp(green) : ink, flow, greenFlow: colours.greenFlow?.length ? colours.greenFlow.map(stamp) : flow };
    this.spriteCols = [colours.ink, colours.accent ?? colours.ink];
    this.spriteDpr = 0;
    this.dust = colours.dust;
    this.dustDirty = true;
    // Palette frames share the page clock. Repaint the current positions now,
    // without waiting for (or advancing) the slower geometry animation.
    if (immediate && this.started && !this.away && !document.hidden) this.safely(() => this.draw());
    else this.wake();
  }

  /** Frosted glass boxes on the page: dots inside them (5 px inset) draw soft instead of grey. */
  through(list: readonly GlassBox[]): void {
    if (this.disposed) return;
    if (list.length === this.lens.length && list.every((b, i) => { const p = this.lens[i]!; return p.x === b.x && p.y === b.y && p.w === b.w && p.h === b.h && !!p.thick === !!b.thick && !!p.sheet === !!b.sheet; })) return;
    this.lens = list;
    let x0 = Infinity, x1 = -Infinity, y0 = Infinity, y1 = -Infinity;
    for (const b of list) {
      if (b.x + 5 < x0) x0 = b.x + 5;
      if (b.x + b.w - 5 > x1) x1 = b.x + b.w - 5;
      if (b.y + 5 < y0) y0 = b.y + 5;
      if (b.y + b.h - 5 > y1) y1 = b.y + b.h - 5;
    }
    this.lensMinX = x0; this.lensMaxX = x1; this.lensMinY = y0; this.lensMaxY = y1;
    this.dustDirty = true;
    this.wake();
  }

  /** The page's size, the part of it the picture lies in, and where the message box begins (no dot goes behind it). */
  place(w: number, h: number, stage: Rect, floor = h): void {
    if (this.disposed) return;
    const first = !this.started;
    const returning = this.away && performance.now() - this.leftAt < 1500;
    const jumped = first || (this.away && !returning);
    const oldW = this.W, oldH = this.H, oldCx = this.cx, oldCy = this.cy, oldR = this.R, oldStage = this.stage;
    this.W = w; this.H = h; this.stage = stage; this.floor = floor;
    if (this.concept) {
      this.R = Math.min(stage.h * 0.4, stage.w / 3.7); this.cx = stage.x + stage.w / 2; this.cy = stage.y + stage.h * 0.42;
    } else {
      const tall = Math.max(20, stage.h - FITS.line - 6), whole = FITS.above + FITS.below;
      this.R = Math.min(tall / whole, stage.w / 3.7); this.cx = stage.x + stage.w / 2; this.cy = stage.y + FITS.above * this.R + (tall - whole * this.R) / 2;
    }
    const d = this.dpr = Math.min(this.points, window.devicePixelRatio || 1), wide = Math.round(w * d), high = Math.round(h * d), emptied = this.back.width !== wide || this.back.height !== high;
    if (emptied) { this.back.width = wide; this.back.height = high; this.back.style.width = `${w}px`; this.back.style.height = `${h}px`; this.dirtyRect = null; }
    this.dustDirty = true;
    // Away for longer: whatever changed meanwhile makes no fuss, and nothing goes on that was on its way then.
    if (this.away && !returning) { this.known = this.tasksKnown = false; this.putOut(); }
    this.started = true; this.away = false;
    this.aim();
    if (jumped || returning) this.stir();
    if (jumped) {
      this.cover = null;
      this.jump();
      // On animated cold handoff, emerge Saturn's working moon smoothly from its ring slots so frame 0 matches the neutral silhouette without a centroid jump.
      if (!this.reduced && this.workMoonOn) {
        for (let i = 0; i < PICTURE; i++) {
          const sl = this.slot[i]!;
          if (WORK_MOON_RANK[sl]! < WORKING_MOON_DOTS) {
            const o = this.spot(this.picture, sl);
            this.x[i] = clamp(this.cx + o.u * this.R, 3, this.W - 3);
            this.y[i] = clamp(this.cy + o.v * this.R, 3, this.H - 3);
            this.a[i] = Math.max(MOTION.dim, o.a);
            this.s[i] = clamp(o.s, 0.5, 6);
          }
        }
      }
    } else if (returning) {
      if (this.reduced) { this.fade = 0.25; this.jump(); } else this.leave(MOTION.sweep);
    } else if (this.reduced) {
      this.jump();
    } else {
      this.remapResize(oldW, oldH, oldCx, oldCy, oldR, oldStage);
    }
    this.wake();
    if (emptied && !document.hidden) this.safely(() => { this.words.look(); this.follow(0); this.draw(); }); // another size empties a canvas: not one picture without the dots
  }
  /** Affinely transports dots, velocities, finger, and waves on live resize / phone turn so angular phase stays continuous and active sweeps never snap or whip. */
  private remapResize(oldW: number, oldH: number, oldCx: number, oldCy: number, oldR: number, oldStage: Rect): void {
    if (oldW <= 0 || oldH <= 0 || oldR <= 0 || oldStage.w <= 0 || oldStage.h <= 0) return;
    const scaleR = this.R / oldR, sx = this.W / oldW, sy = this.H / oldH;
    const stSx = this.stage.w / oldStage.w, stSy = this.stage.h / oldStage.h;
    const maxW = this.W - 3, maxH = this.H - 3, planet = this.picture.planet === true;
    let needsEase = false;
    for (let i = 0; i < COUNT; i++) {
      if (i < PICTURE || (planet && this.lent[i] === 1)) {
        this.x[i] = clamp(this.cx + (this.x[i] - oldCx) * scaleR, 3, maxW);
        this.y[i] = clamp(this.cy + (this.y[i] - oldCy) * scaleR, 3, maxH);
        this.vx[i] *= scaleR; this.vy[i] *= scaleR;
      } else if (i < DUST) {
        this.x[i] = clamp(this.stage.x + (this.x[i] - oldStage.x) * stSx, 3, maxW);
        this.y[i] = clamp(this.stage.y + (this.y[i] - oldStage.y) * stSy, 3, maxH);
        this.vx[i] *= stSx; this.vy[i] *= stSy;
      } else {
        this.x[i] = clamp(this.x[i] * sx, 3, maxW);
        this.y[i] = clamp(this.y[i] * sy, 3, maxH);
        this.vx[i] *= sx; this.vy[i] *= sy;
      }
      if (!needsEase && Math.abs(this.tx[i] - this.x[i]) + Math.abs(this.ty[i] - this.y[i]) > 1.5) needsEase = true;
    }
    if (this.finger) {
      this.finger.x = clamp(this.finger.x * sx, 0, this.W);
      this.finger.y = clamp(this.finger.y * sy, 0, this.H);
      this.finger.vx *= sx; this.finger.vy *= sy;
    }
    for (const v of this.waves) {
      v.x = clamp(this.cx + (v.x - oldCx) * scaleR, 0, this.W);
      v.y = clamp(this.cy + (v.y - oldCy) * scaleR, 0, this.H);
    }
    this.dustSettled = false;
    if (needsEase) this.hurry = Math.max(this.hurry, 0.35);
  }
  /** Tears down all listeners, rAF loops, timers, and cached layers permanently. Safe to call more than once. */
  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.leaveOff();
    this.putOut();
    document.removeEventListener('visibilitychange', this.turned);
    if (typeof window !== 'undefined' && typeof window.removeEventListener === 'function') window.removeEventListener('keydown', this.nudged);
    if (this.dustCanvas) {
      this.dustCanvas.remove?.();
      this.dustCanvas = null;
      this.dustPen = null;
      this.dustShown = false;
    }
    this.stamps = null;
    this.waits = null;
    this.taskList = [];
    this.star = null;
  }
  /** The talk was scrolled, or words stand elsewhere: one drawing, and more only as long as that goes on. */
  over(): void {
    if (this.disposed) return;
    this.dustDirty = true; if (!this.still && !this.reduced) this.hurry = Math.max(this.hurry, 0.15); this.scrolled = performance.now();
    if (!this.waits && !this.taskList.some((k) => k.crew.length > 0)) {
      if (this.quietLeft <= 0) this.quietAge = 0;
      this.quietLeft = MOTION.quietRest;
    }
    this.wake();
  }
  /** There is no room at all, or her page is closed: nothing is drawn until `place`. Keeps in-flight waves, fading lights, and known state for quick returning switches (< 1.5 s). */
  leaveOff(): void {
    this.away = true; this.leftAt = performance.now(); this.last = 0; this.finger = null;
    if (this.raf) cancelAnimationFrame(this.raf); this.raf = 0;
    if (this.waitTimer && typeof window !== 'undefined' && typeof window.clearTimeout === 'function') window.clearTimeout(this.waitTimer);
    this.waitTimer = 0;
  }

  private ensureDotSprites(): void {
    const d = this.dpr || 1;
    if (this.spriteDpr === d && this.dotSprites[0] && this.dotSprites[1]) return;
    this.spriteDpr = d;
    const make = (col: string, previous: HTMLCanvasElement[] | null): HTMLCanvasElement[] => {
      const list: HTMLCanvasElement[] = [];
      for (let px = 1; px <= 18; px++) {
        const c = previous?.[px - 1] ?? document.createElement('canvas'); c.width = c.height = px;
        const p = c.getContext?.('2d');
        if (p) {
          p.fillStyle = col;
          if (px <= 2) p.fillRect(0, 0, px, px);
          else { p.beginPath(); p.arc(px / 2, px / 2, Math.max(0.8, px / 2 - 0.15), 0, TAU); p.fill(); }
        }
        list.push(c);
      }
      return list;
    };
    this.dotSprites = [make(this.spriteCols[0], this.dotSprites[0]!), make(this.spriteCols[1], this.dotSprites[1]!)];
  }
  /** Takes away what is drawn, for a page that has no room for it. */
  wipe(): void {
    this.pen.setTransform(1, 0, 0, 1, 0, 0); this.pen.clearRect(0, 0, this.back.width, this.back.height);
    if (this.dustPen && this.dustCanvas) { this.dustPen.setTransform(1, 0, 0, 1, 0, 0); this.dustPen.clearRect(0, 0, this.dustCanvas.width, this.dustCanvas.height); }
    this.dustShown = false; this.dustSettled = false; this.dustHadFar = false; this.dirtyRect = null; this.dustDirty = true;
  }

  private horizon(x: number): number { const l = this.picture.line, s = this.stage, k = (x - s.x) / s.w, drop = this.concept ? 6 : FITS.line; return s.y + s.h - drop - l[0] * hill((k - l[1]) / l[2]); }
  /** Where dot k of a picture is now. */
  private spot(p: Picture, k: number): Dot { const o = this.o, d = p.dots[k]; o.u = d.u; o.v = d.v; o.s = d.s; o.a = d.a; o.c = d.c; p.move?.(k, this.clock, o); return o; }

  private wantsWorkMoon(): boolean { return this.picture.planet === true && this.working && !this.still && !this.waits; }
  private snapWorkMoon(): void {
    for (let i = 0; i < PICTURE; i++) {
      if (WORK_MOON_RANK[this.slot[i]!]! < WORKING_MOON_DOTS) this.stand([i]);
    }
  }
  /** Give every dot its place in the present picture. The only place where targets are set. */
  private aim(all = true): void {
    const { x: sx, w: sw } = this.stage, maxSize = this.picture.planet ? 6 : 4;
    const wantMoon = this.wantsWorkMoon();
    this.workMoonOn = wantMoon;
    for (let i = 0; i < PICTURE; i++) {
      const sl = this.slot[i]!;
      const mn = wantMoon ? WORK_MOON_RANK[sl]! : 255;
      let o: Dot;
      if (mn < WORKING_MOON_DOTS) {
        workingMoonAt(this.clock, mn, this.R, this.o);
        o = this.o;
      } else {
        o = this.spot(this.picture, sl);
      }
      this.tx[i] = clamp(this.cx + o.u * this.R, 3, this.W - 3);
      this.ty[i] = clamp(this.cy + o.v * this.R, 3, this.H - 3);
      this.ta[i] = Math.max(MOTION.dim, o.a);
      this.ts[i] = clamp(o.s, 0.5, maxSize);
      this.picColour[i] = o.c === 1 ? 1 : 0;
    }
    const needSky = all || this.dustDirty || Math.abs(this.sky - this.dustSky) >= DUST_STEP;
    if (needSky) {
      for (let k = 0; k < HORIZON; k++) { const i = PICTURE + k, x = sx + ((k + 0.5) / HORIZON) * sw; this.tx[i] = clamp(x, 3, this.W - 3); this.ty[i] = clamp(this.horizon(x), 3, this.H - 3); this.ta[i] = 0.2 + 0.5 * hill(((k + 0.5) / HORIZON) * 2 - 1); this.ts[i] = 1.4; }
      for (let k = 0; k < FIELD; k++) if (!this.lent[DUST + k]) this.rest(DUST + k, k);
    }
    if (this.waits) this.steer(this.waits);
    if (this.taskList.length) {
      const box = { stage: this.stage, W: this.W, H: this.H, R: this.R, cx: this.cx, cy: this.cy, cover: this.cover, sky: this.sky, words: this.words, planet: this.picture.planet === true };
      const out = { tx: this.tx, ty: this.ty, ta: this.ta, ts: this.ts, dotColour: this.dotColour };
      const asks = this.waits?.crew[0]; arrange(this.taskList, box, asks === undefined ? [] : [[this.tx[asks], this.ty[asks]]]);
      for (const k of this.taskList) if (k.hidden) for (const i of k.crew) { this.dotColour[i] = 0; this.rest(i, i - DUST); } else steerTask(k, box, out);
    }
    // Nothing may leave the page: a dot off the screen is a dot taken away.
    if (needSky || this.waits || this.taskList.length) {
      this.dustSettled = false;
      for (let i = PICTURE; i < COUNT; i++) { this.tx[i] = clamp(this.tx[i], 3, this.W - 3); this.ty[i] = clamp(this.ty[i], 3, this.H - 3); }
    }
  }
  /** Where a light is: a star among the stars, with a region of the sky in which it wanders, above the words where there is room. Where words stand it goes beside them. */
  private steer(w: { crew: number[]; aside: boolean }): void {
    const { x: sx, y: sy, w: sw, h: sh } = this.stage, t = this.sky, room = Math.max(36, Math.min(sh * 0.62, (this.cover ?? Infinity) - sy - 56));
    const x = clamp(sx + sw * (0.07 + 0.86 * 0.17) + 30 * Math.sin(t * 0.13) + 9 * Math.sin(t * 0.31), 16, this.W - 38), y = Math.max(40, sy + 14 + room * 0.13 + 12 * Math.cos(t * 0.11)), beside = this.words.beside(x, y, sx, sx + sw);
    w.aside = beside !== x;
    w.crew.forEach((i, n) => {
      const f = n / (LIGHT - 1), d = 4 + 22 * f;
      if (!n) { this.tx[i] = beside; this.ty[i] = y; this.ta[i] = 0.95; this.ts[i] = 4.8; return; }
      // Its tail: a short straight streak, as behind a falling stone, flickering. Beside words it goes straight up, or it would lie behind them.
      this.tx[i] = beside + (w.aside ? 0 : 0.7 * d); this.ty[i] = y - (w.aside ? d : 0.714 * d); this.ts[i] = 3.8 - 2.2 * f; this.ta[i] = Math.max(0.2, 0.95 - 0.72 * f + 0.1 * Math.sin(t * 5 + n * 2.1));
    });
  }
  /** A place in the dust, which drifts a little, all of it. */
  private rest(i: number, k: number): void {
    const h = this.lives[k], s = this.stage, below = h[1] > 1, dx = 5 * Math.sin(this.sky * 0.17 + k * 1.3), dy = 4 * Math.cos(this.sky * 0.14 + k * 2.1);
    this.tx[i] = (below ? h[0] * this.W : s.x + h[0] * s.w) + dx;
    this.ty[i] = (below ? s.y + s.h + (h[1] - 1) * Math.max(0, this.floor - s.y - s.h - 6) : s.y * 0.3 + h[1] * (s.y * 0.7 + s.h)) + dy;
    this.ta[i] = Math.max(MOTION.dim, below ? h[2] * 0.62 : h[2]); this.ts[i] = h[3];
    // Not only in `aim`: dust that has just been given back stands here before that is asked again, and one that wants to go off the page would never arrive.
    this.tx[i] = clamp(this.tx[i], 3, this.W - 3); this.ty[i] = clamp(this.ty[i], 3, this.H - 3);
  }
  private jump(): void { for (let i = 0; i < COUNT; i++) { this.x[i] = this.tx[i]; this.y[i] = this.ty[i]; this.a[i] = this.ta[i]; this.s[i] = this.ts[i]; this.vx[i] = this.vy[i] = this.wait[i] = 0; } }

  /** Another picture, same dots. Neighbours travel together. The one way in for a picture: a list that isn't whole or holds something else than numbers is the sun. */
  show(given: Picture | undefined): void {
    if (this.disposed) return;
    const next = sound(given) ? given : PICTURES.rest;
    if (next === this.picture) return;
    if (!this.started) { this.picture = next; return; }
    // Forty columns of forty, by rank and not by position: left stays left, top stays top, and nothing tears.
    const order = (px: (i: number) => number, py: (i: number) => number): number[] => {
      const all = Array.from({ length: PICTURE }, (_, i) => i).sort((a, b) => px(a) - px(b)), out: number[] = [];
      for (let c = 0; c < PICTURE; c += 40) out.push(...all.slice(c, c + 40).sort((a, b) => py(a) - py(b)));
      return out;
    };
    const from = order((i) => this.x[i], (i) => this.y[i]);
    this.picture = next; this.stir();
    const U = new Float32Array(PICTURE), V = new Float32Array(PICTURE);
    for (let k = 0; k < PICTURE; k++) { const o = this.spot(next, k); U[k] = this.cx + o.u * this.R; V[k] = this.cy + o.v * this.R; }
    const to = order((i) => U[i], (i) => V[i]);
    for (let k = 0; k < PICTURE; k++) this.slot[from[k]] = to[k];
    this.drawOrderDirty = true;
    this.aim();
    if (!this.away) { if (this.reduced) { this.fade = 0.25; this.jump(); } else this.leave(MOTION.sweep); } // reduced motion: nothing travels, the picture dims, changes, and comes back
    this.wake();
  }
  /** Every dot sets off, left to right, all bending the same way. A dot already moving just turns. */
  private leave(sweep: number): void {
    if (this.reduced) return this.jump();
    this.hurry = 1.5;
    this.dustSettled = false;
    for (let i = 0; i < COUNT; i++) {
      const dx = this.tx[i] - this.x[i], dy = this.ty[i] - this.y[i]; if (dx * dx + dy * dy < 9) continue;
      this.wait[i] = sweep * clamp((this.x[i] - this.stage.x) / this.stage.w, 0, 1); this.vx[i] += -dy * MOTION.arc; this.vy[i] += dx * MOTION.arc;
    }
  }

  /** What waits for his answer: one yellow light until then. null: nothing does, and the light goes out. What waited already when the page opened makes no fuss. */
  asks(id: string | null): void {
    if (this.disposed) return;
    const hadMoon = this.workMoonOn;
    const known = this.known && this.started && !this.away; this.known = true;
    if (this.waits && this.waits.id !== id) this.goOut(this.waits.crew, known && !this.reduced);
    if (this.waits?.id === id) return;
    if (id !== null || this.waits) this.stir();
    if (id === null) {
      this.waits = null;
      if (this.started && this.wantsWorkMoon() !== this.workMoonOn) {
        this.aim(false);
        if (this.reduced || this.still) this.snapWorkMoon();
      }
      this.wake();
      return;
    }
    // The dust nearest to its place is lent for the light, and for the tail some from all over the sky, so that nobody misses it.
    const crew: number[] = [], w = this.waits = { id, crew, aside: false }, lend = (i: number): void => { this.lent[i] = 1; this.dotColour[i] = 2; crew.push(i); };
    let near = -1, least = Infinity; const at = this.started ? [this.stage.x + this.stage.w * 0.2162, this.stage.y + 40] : [0, 0];
    for (let i = DUST; i < COUNT; i++) { const d = Math.hypot(this.x[i] - at[0], this.y[i] - at[1]); if (!this.lent[i] && d < least) { least = d; near = i; } }
    lend(near); const b = near;
    for (let n = 0; crew.length < LIGHT && n < FIELD; n++) { const i = DUST + ((n * 197) % FIELD); if (!this.lent[i]) { lend(i); this.x[i] = this.x[b]; this.y[i] = this.y[b]; this.a[i] = 0.5; this.s[i] = 2; this.wait[i] = this.vx[i] = this.vy[i] = 0; } }
    if (!this.started) return;
    this.aim();
    if (hadMoon && (this.reduced || this.still)) this.snapWorkMoon();
    if (known) { this.waves.push({ x: this.x[b], y: this.y[b], t: 0, flow: true }); this.hurry = 1.5; if (!this.reduced) this.s[b] = 5.5; }
    if (!known || this.reduced) this.stand(w.crew);
    this.wake();
  }
  /** At their places at once, without a way. */
  private stand(crew: readonly number[]): void { for (const i of crew) { this.x[i] = this.tx[i]; this.y[i] = this.ty[i]; this.a[i] = this.ta[i]; this.s[i] = this.ts[i]; this.vx[i] = this.vy[i] = this.wait[i] = 0; } }
  /** Dust again, somewhere else. */
  private free(i: number): void { this.lent[i] = 0; this.dotColour[i] = 0; this.rest(i, i - DUST); this.stand([i]); this.a[i] = MOTION.dim; this.dustSettled = false; this.dustDirty = true; }
  /** What is on its way out, and every colour that runs, is gone at once. */
  private putOut(): void { this.waves = []; for (const g of this.going.splice(0)) this.free(g.i); }
  /** A light goes out where it is; only then its dots are dust again. */
  private goOut(crew: readonly number[], slowly: boolean): void {
    if (slowly) { this.hurry = 1.5; for (let n = 0; n < crew.length; n++) { const i = crew[n]!; this.going.push({ i, a: this.a[i], t: 0, dur: MOTION.goes, head: n === 0 }); this.tx[i] = this.x[i]; this.ty[i] = this.y[i]; } } else for (const i of crew) this.free(i);
  }

  /** Active tasks (at most MAX_TASKS; extras ignored). Ids in `done` play the soft green completion wave when they leave as `ready`; others leave quietly. `quiet`: skip all waves and jump directly (e.g. entering/leaving Diary or returning from unknown state). */
  tasks(list: readonly TaskItem[], done: readonly string[] = [], quiet = false): void {
    if (this.disposed) return;
    if (quiet) this.putOut(); // into the Diary: also what the page before had still on its way
    const seen = new Set<string>(), want: TaskItem[] = [];
    for (const item of list) {
      if (want.length >= MAX_TASKS) break;
      if (seen.has(item.id)) continue;
      seen.add(item.id); want.push(item);
    }
    const doneSet = new Set(done), old = new Map(this.taskList.map((k) => [k.id, k])), known = !quiet && this.tasksKnown && this.started && !this.away, next: TaskLight[] = [];
    if (this.taskList.some((k) => !seen.has(k.id)) || want.some((w) => old.get(w.id)?.state !== w.state)) this.stir();
    for (const k of this.taskList) if (!seen.has(k.id)) this.releaseTask(k, known && !this.reduced, doneSet.has(k.id) && k.state === 'ready' && known);
    const taken = new Set(this.taskList.filter((k) => seen.has(k.id)).map((k) => k.place));
    for (const w of want) {
      let k = old.get(w.id); const was = k ? k.state : null;
      if (!k) { let p = 0; while (taken.has(p)) p++; taken.add(p); k = { id: w.id, place: p, state: w.state, crew: [], merged: false, loud: false, aside: false, behind: false, slot: 0, spot: [0, 0], hidden: false }; }
      k.state = w.state; next.push(k);
      if (was === w.state) continue;
      if (w.state === 'working') {
        if (k.merged && k.crew.length) this.spread(k, known);
        else this.gather(k, SWARM);
        k.merged = false; k.loud = false;
      } else if (!k.crew.length) {
        this.gather(k, 1); k.loud = known; k.merged = k.crew.length === 1;
        if (k.merged && known) { this.arrive(k); this.trail(k); }
      } else if (was === 'working') {
        k.loud = known; k.merged = false;
      } else if (k.merged) {
        const wantCount = TAIL[w.state];
        while (k.crew.length > wantCount) this.free(k.crew.pop()!);
        for (const i of k.crew) this.dotColour[i] = colourOf(w.state);
        k.loud = known;
        if (known) { this.arrive(k); this.trail(k); } else this.trail(k);
      } else {
        k.loud = known;
      }
    }
    this.taskList = next; this.tasksKnown = true;
    if (!this.started) return;
    this.aim();
    if (this.reduced || !known) {
      for (const k of next) {
        if (k.state !== 'working' && k.crew.length) {
          if (!k.merged) this.become(k);
          this.trail(k);
        }
      }
      this.aim();
      for (const k of next) this.stand(k.crew);
    }
    this.wake();
  }
  private gather(k: TaskLight, count: number): void {
    const at = k.crew.length ? [this.x[k.crew[0]!], this.y[k.crew[0]!]] : this.started ? [this.stage.x + this.stage.w * ((k.place * 0.618034 + 0.17) % 1), this.stage.y + 40] : [0, 0];
    const free: [number, number][] = [];
    for (let i = DUST; i < COUNT; i++) if (!this.lent[i]) free.push([Math.hypot(this.x[i] - at[0], this.y[i] - at[1]), i]);
    free.sort((a, b) => a[0] - b[0]);
    for (let n = 0; k.crew.length < count && n < free.length; n++) {
      const i = free[n]![1]; this.lent[i] = 1; this.dotColour[i] = 0; this.wait[i] = this.reduced ? 0 : n * 0.03; k.crew.push(i);
    }
  }
  private freeDust(): number[] {
    const free: number[] = [];
    for (let n = 0; n < FIELD; n++) { const i = DUST + ((n * 197) % FIELD); if (!this.lent[i]) free.push(i); }
    return free;
  }
  private trail(k: TaskLight): void {
    if (k.state === 'working' || !k.crew.length) return;
    const b = k.crew[0]!, free = this.freeDust(), target = TAIL[k.state];
    while (k.crew.length > target) this.free(k.crew.pop()!);
    for (let n = k.crew.length; n < target && free.length; n++) {
      const i = free.shift()!; this.lent[i] = 1; this.dotColour[i] = this.dotColour[b]; k.crew.push(i);
      this.x[i] = this.x[b]; this.y[i] = this.y[b]; this.a[i] = 0.5; this.s[i] = 2; this.wait[i] = this.vx[i] = this.vy[i] = 0;
    }
  }
  private spread(k: TaskLight, seen: boolean): void {
    const b = k.crew[0]!, free = this.freeDust();
    for (const i of k.crew) { this.dotColour[i] = 0; this.a[i] = Math.max(this.a[i], 0.8); }
    if (seen && !this.reduced) this.s[b] = 5;
    for (let n = k.crew.length; n < SWARM && free.length; n++) {
      const i = free.shift()!, th = n * 2.399963; this.lent[i] = 1; this.dotColour[i] = 0; k.crew.push(i);
      this.x[i] = this.x[b]; this.y[i] = this.y[b]; this.a[i] = 1; this.s[i] = 2.6; this.wait[i] = 0;
      this.vx[i] = BURST * Math.cos(th); this.vy[i] = BURST * Math.sin(th);
    }
  }
  private become(k: TaskLight): void {
    for (const i of k.crew.splice(1)) this.free(i);
    k.merged = k.crew.length > 0;
    if (k.merged) this.dotColour[k.crew[0]!] = colourOf(k.state);
  }
  private arrive(k: TaskLight): void {
    const b = k.crew[0]; if (b === undefined) return;
    const hue = colourOf(k.state);
    this.dotColour[b] = hue;
    if (k.loud && (hue === 2 || hue === 3)) {
      this.waves.push({ x: this.x[b], y: this.y[b], t: 0, flow: true, hue, ...ARRIVE_FLOW });
      this.hurry = Math.max(this.hurry, 1.5);
      if (!this.reduced) this.s[b] = 5.5;
    }
    k.loud = false;
  }
  private releaseTask(k: TaskLight, slow: boolean, reallyDone: boolean): void {
    const head = k.crew[0]; if (head === undefined) return;
    if (reallyDone) this.waves.push({ x: this.x[head], y: this.y[head], t: 0, flow: true, hue: 3, done: true, ...DONE_FLOW });
    if (slow) {
      const dur = reallyDone ? MOTION.goesDone : MOTION.goes;
      const bloom = reallyDone || k.merged;
      this.hurry = Math.max(this.hurry, 1.5);
      const out = k.crew.splice(0);
      for (let n = 0; n < out.length; n++) {
        const i = out[n]!;
        this.going.push({ i, a: this.a[i], t: 0, dur, head: bloom && n === 0 });
        this.tx[i] = this.x[i]; this.ty[i] = this.y[i];
      }
    } else for (const i of k.crew.splice(0)) this.free(i);
  }

  /** His finger on the background: the dots make way, are dragged along a little, and come back by themselves. `tap`: a ring runs out from it, without a colour. */
  touch(x: number, y: number, tap = false): void {
    if (this.disposed || this.reduced || !this.started || this.away) return;
    const now = performance.now(), p = this.finger, ms = p ? now - p.at : Infinity, sec = Math.max(8, ms) / 1000;
    if (tap) this.waves.push({ x, y, t: 0, flow: false });
    this.finger = { x, y, vx: p && ms < 120 ? clamp((x - p.x) / sec, -900, 900) : 0, vy: p && ms < 120 ? clamp((y - p.y) / sec, -900, 900) : 0, at: now, gone: tap };
    this.dustSettled = false; this.dustDirty = true;
    this.hurry = Math.max(this.hurry, 1); this.stir(); this.wake();
  }
  /** It is gone. The dots return smoothly into their continuing sweep without a post-lift jolt. */
  lift(): void {
    if (this.disposed || !this.finger) return;
    this.finger = null;
    this.dustSettled = false;
    if (!this.reduced && !this.still) { this.hurry = Math.max(this.hurry, 0.7); this.wake(); }
  }
  /** Small plain white ripple when a new message arrives (never yellow or green). Wakes the quiet sky for a minute. */
  pulse(): void {
    if (this.disposed || this.reduced || this.still || !this.started || this.away) return;
    this.waves.push({ x: this.cx, y: this.cy, t: 0, flow: false, speed: 280, band: 40, life: 0.9 });
    this.hurry = Math.max(this.hurry, 0.8);
    this.stir();
    this.wake();
  }

  // ---- Loop ----
  private wake(): void {
    if (this.disposed) return;
    if (this.waitTimer && typeof window !== 'undefined' && typeof window.clearTimeout === 'function') { window.clearTimeout(this.waitTimer); this.waitTimer = 0; }
    if (!this.raf && this.started && !this.away && this.stamps && !document.hidden) this.raf = requestAnimationFrame(this.frame);
  }
  private waitThenWake(ms: number): void {
    if (this.disposed || this.raf || this.waitTimer || !this.started || this.away || !this.stamps || document.hidden) return;
    if (ms > 12 && typeof window !== 'undefined' && typeof window.setTimeout === 'function') {
      this.waitTimer = window.setTimeout(() => { this.waitTimer = 0; this.wake(); }, Math.floor(ms));
    } else {
      this.raf = requestAnimationFrame(this.frame);
    }
  }
  /** Something came or changed, or he is there: the lights drift at full pace for a minute again, then slow drift for five more; quiet Saturn wakes softly for 45 s. */
  private stir(): void {
    if (this.quietLeft <= 0) this.quietAge = 0;
    this.drift = MOTION.drifts; this.idleLeft = MOTION.idleRest; this.quietLeft = MOTION.quietRest;
  }
  private nudged = (): void => { if (this.disposed || !this.concept || this.reduced || this.still) return; if (this.started && !this.away && !document.hidden) { this.stir(); this.wake(); } };
  /** For a change of `working`, `still`, or `reduced`. */
  go(): void {
    if (this.disposed) return;
    if (this.started && !this.away) {
      if (this.still) {
        this.aim(false);
        this.jump();
      } else if (this.wantsWorkMoon() !== this.workMoonOn) {
        this.aim(false);
        if (this.reduced) this.snapWorkMoon();
      }
    }
    this.wake();
  }
  private turned = (): void => { if (this.disposed) return; this.last = 0; this.wake(); };
  private frame = (now: number): void => this.safely(() => this.next(now));
  private safely(draws: () => void): void {
    try { draws(); } catch (error) {
      this.dispose(); this.broken(error);
    }
  }
  private next(now: number): void {
    this.raf = 0; if (document.hidden || this.away) return;
    const gap = this.last ? now - this.last : 16.7, calm = (this.hurry <= 0 || (this.finger !== null && performance.now() - this.scrolled < 200)) && !this.waves.length && this.fade >= 1;
    const active = !this.reduced && !this.still && this.working && !!this.picture.move && !(this.gentle && this.tired), lights = !!this.waits || this.taskList.some((k) => k.crew.length > 0);
    const workingTask = this.taskList.some((k) => k.state === 'working' && k.crew.length > 0);
    const quietPlanet = this.concept && active && this.picture.planet === true && !workingTask;
    const hasMoment = this.waves.length > 0 || this.going.length > 0 || !!this.star || !!this.finger || this.hurry > 0 || this.fade < 1;
    const quietStopped = quietPlanet && this.quietLeft <= 0 && !hasMoment;
    // What is worked at goes on at full pace. On the next face: quiet Saturn (with no working task) rests after 45 s (0 frames); lights drift 60 s full, 5 min slow, then rest.
    const works = (active && !quietPlanet) || workingTask;
    const rests = this.concept && !works && !quietPlanet && this.drift <= 0;
    const idle = rests && this.idleLeft > 0 && !this.reduced && !this.still, stopped = quietStopped || (rests && this.idleLeft <= 0);
    const live = (active && !quietStopped) || (!this.reduced && !this.still && (lights || idle) && !stopped);
    const skyTarget = idle ? MOTION.idleFps : this.concept && !this.skySlow ? MOTION.calmFps : MOTION.skyFps;
    const quietTurn = quietPlanet && !hasMoment && !quietStopped;
    const targetFps = quietTurn ? (this.W <= 820 ? MOTION.skyFps : 24) : (live && (!active || this.gentle || idle) ? skyTarget : MOTION.calmFps);
    const quietFpsTol = quietTurn ? 6 : 4;
    const minGap = 1000 / targetFps;
    if (calm && this.last && gap < minGap - quietFpsTol) {
      if (quietTurn || idle) this.waitThenWake(minGap - gap - 2);
      else this.raf = requestAnimationFrame(this.frame);
      return;
    }
    this.last = now;
    const dt = Math.min(0.1, gap / 1000); this.hurry -= dt;
    if (quietPlanet && !quietStopped && this.quietAge < MOTION.quietWake) this.quietAge = Math.min(MOTION.quietWake, this.quietAge + dt);
    const quietEase = quietPlanet ? Math.min(smooth(this.quietLeft / MOTION.quietEase), smooth(this.quietAge / MOTION.quietWake)) : 1;
    if (active && !quietStopped) { this.clock += (this.gentle ? dt * MOTION.gentle : dt) * quietEase; if (quietTurn) this.span = this.shown = 0; else this.pace(gap); }
    else if (this.concept && live && !idle && !this.skySlow) { this.pace(gap); }
    this.words.look();
    if (quietPlanet) { if (!hasMoment) this.quietLeft = Math.max(0, this.quietLeft - dt); }
    else if (works) this.stir(); else if (idle) this.idleLeft = Math.max(0, this.idleLeft - Math.min(1, gap / 1000)); else if (live) this.drift -= dt;
    if (live) { const ease = quietPlanet ? quietEase : idle ? MOTION.idlePace : this.concept ? MOTION.idlePace + (1 - MOTION.idlePace) * clamp(this.drift / MOTION.settles, 0, 1) : 1; this.sky += dt * (active ? 1 : MOTION.skyPace) * ease; this.aim(!active || lights); }
    // Saturn's working moon dissolves back into the ring when working stops or still/asks begins.
    else if (this.wantsWorkMoon() !== this.workMoonOn) { this.aim(false); if (this.reduced || this.still) this.snapWorkMoon(); }
    // They stand, and something else is drawn (he scrolls): out of the way of words they go as ever, not at once.
    else if (lights && stopped && !this.reduced && !this.still) this.aim();
    // With reduced motion too the light of her question or a task is never under words that have come over it: it is simply elsewhere then.
    else if (!this.still && (this.waits || this.taskList.length)) { this.aim(); if (this.waits) this.stand(this.waits.crew); for (const k of this.taskList) this.stand(k.crew); }
    const moves = this.move(dt), follows = this.follow(dt), busy = moves || follows; if (follows) this.dustDirty = true; this.draw();
    if (live || busy || this.waves.length || this.going.length || this.fade < 1) {
      if ((quietTurn || idle) && !busy) this.waitThenWake(minGap - (performance.now() - now) - 8);
      else this.wake();
    } else this.last = this.hurry = 0;
  }
  private pace(gap: number): void {
    if (gap > 1000) return; // it was away
    this.span += gap; this.shown += 1;
    if (this.span < 4000) return;
    const held = this.shown / (this.span / 1000);
    if (this.gentle) { if (held < MOTION.skyFps * 0.7) this.tired = true; }
    else if (held < MOTION.slow) {
      if (this.concept) {
        if (!this.softOff) this.softOff = true;
        else if (this.points > 2) { this.points = 2; this.place(this.W, this.H, this.stage, this.floor); }
        else if (!this.skySlow) this.skySlow = true;
      } else if (this.points > 2) {
        this.points = 2; this.place(this.W, this.H, this.stage, this.floor);
      }
    }
    this.span = this.shown = 0;
  }
  /** Follows the place where the words begin. */
  private follow(dt: number): boolean {
    const s = this.stage, to = this.words.begin(s.y, s.x, s.x + s.w) ?? s.y + s.h + 100, prev = this.cover;
    if (prev === null || this.reduced || this.still) {
      this.cover = to;
      if (prev !== to) this.dustDirty = true;
      return false;
    }
    const next = prev + (to - prev) * (1 - Math.exp(-14 * dt));
    if (Math.abs(to - next) >= 0.5) {
      this.cover = next;
      if (next !== prev) this.dustDirty = true;
      return true;
    }
    this.cover = to;
    if (to !== prev) this.dustDirty = true;
    return false;
  }
  private move(dt: number): boolean {
    let busy = false; const F = this.finger; if (F) { busy = true; if (F.gone || performance.now() - F.at > MOTION.rests) this.finger = null; }
    if (F) { const ef = Math.exp(-9 * dt); F.vx *= ef; F.vy *= ef; }
    const eLight = Math.exp(-MOTION.light * dt), eSpeed = Math.exp(-MOTION.speed * dt), eDust = Math.exp(-MOTION.dust * dt);
    const eA = 1 - Math.exp(-7 * dt), eS = 1 - Math.exp(-4 * dt);
    const maxW = this.W - 3, maxH = this.H - 3;
    const perturbed = !!F || this.waves.length > 0 || this.going.length > 0;
    if (perturbed) this.dustSettled = false;
    const skipDust = !perturbed && this.dustSettled && this.dustShown && !this.dustDirty && this.picture.planet === true && !this.waits && !this.taskList.length && this.hurry <= 0 && this.fade >= 1 && Math.abs(this.sky - this.dustSky) < DUST_STEP;
    const limit = skipDust ? PICTURE : COUNT;
    let dustBusy = false, dustFar = false;
    for (let i = 0; i < limit; i++) {
      if (F) {
        const ux = this.x[i] - F.x, uy = this.y[i] - F.y, l = Math.hypot(ux, uy);
        if (l < MOTION.finger) { const f = (1 - l / MOTION.finger) * (0.7 + 0.6 * ((i * 0.618034) % 1)), z = l || 1; this.vx[i] += ((ux / z) * 2600 * f + F.vx * 9 * f) * dt; this.vy[i] += ((uy / z) * 2600 * f + F.vy * 9 * f) * dt; }
      }
      if (this.wait[i] > 0) { this.wait[i] -= dt; busy = true; if (i >= PICTURE) dustBusy = dustFar = true; continue; }
      const isLent = this.lent[i] === 1;
      const w = isLent ? MOTION.light : i < DUST ? MOTION.speed : MOTION.dust;
      const e = isLent ? eLight : i < DUST ? eSpeed : eDust;
      let d = this.x[i] - this.tx[i], q = (this.vx[i] + w * d) * dt; this.x[i] = clamp(this.tx[i] + (d + q) * e, 3, maxW); this.vx[i] = (this.vx[i] - w * q) * e;
      const dx = d; d = this.y[i] - this.ty[i]; q = (this.vy[i] + w * d) * dt; this.y[i] = clamp(this.ty[i] + (d + q) * e, 3, maxH); this.vy[i] = (this.vy[i] - w * q) * e;
      this.a[i] += (this.ta[i] - this.a[i]) * eA; this.s[i] += (this.ts[i] - this.s[i]) * eS;
      if (Math.abs(dx) + Math.abs(d) > 1.5 || Math.abs(this.ta[i] - this.a[i]) > 0.06) busy = true;
      if (i >= PICTURE && !perturbed) {
        const dp = Math.abs(this.tx[i] - this.x[i]) + Math.abs(this.ty[i] - this.y[i]);
        const dv = Math.abs(this.vx[i]) + Math.abs(this.vy[i]);
        const da = Math.abs(this.ta[i] - this.a[i]);
        const ds = Math.abs(this.ts[i] - this.s[i]);
        if (dp > 0.25 || dv > 1 || da > 0.01 || ds > 0.02) {
          dustBusy = true;
          if (dp > 1.5 || dv > 5 || da > 0.03 || ds > 0.05) dustFar = true;
        }
      }
    }
    if (!skipDust && !perturbed) {
      if (dustBusy) {
        this.dustSettled = false;
        if (dustFar) { this.dustDirty = true; this.dustHadFar = true; }
      } else if (!this.dustSettled) {
        this.dustSettled = true;
        if (this.dustHadFar) { this.dustDirty = true; this.dustHadFar = false; }
      }
    }
    for (const k of this.taskList) {
      if (k.state === 'working' || k.merged || !k.crew.length) continue;
      const b = k.crew[0]!;
      k.crew = k.crew.filter((i, n) => {
        if (!n || this.wait[i] > 0 || Math.hypot(this.x[i] - this.x[b], this.y[i] - this.y[b]) > 2) return true;
        this.free(i); return false;
      });
      busy = true;
      if (k.crew.length === 1) { k.merged = true; this.arrive(k); this.trail(k); this.aim(); }
    }
    for (const g of this.going) { g.t += dt; const dur = g.dur || MOTION.goes; const z = clamp(g.t / dur, 0, 1); this.a[g.i] = this.ta[g.i] = g.a * (1 - z) * (1 - z); if (g.head) this.s[g.i] = this.ts[g.i] = 4 + 1.5 * z; if (z >= 1) { this.free(g.i); busy = true; } } // one more drawing, as dust
    this.going = this.going.filter((g) => g.t < (g.dur || MOTION.goes));
    for (const v of this.waves) v.t += dt; this.waves = this.waves.filter((v) => v.t < (v.life ?? (v.flow ? MOTION.flow : MOTION.ring).life));
    if (this.concept && !this.reduced && !this.still && this.working && this.picture.planet === true && this.quietLeft > MOTION.quietEase && !this.lens.some((b) => b.sheet)) {
      if (this.star) {
        this.star.t += dt;
        this.star.x += this.star.vx * dt;
        this.star.y += this.star.vy * dt;
        if (this.star.t >= this.star.life) this.star = null;
      } else {
        this.starIn -= dt;
        if (this.starIn <= 0) {
          const s = (this.starSeq = (this.starSeq * 1664525 + 1013904223) >>> 0);
          const fromRight = (s & 1) === 1;
          const x0 = this.stage.x + this.stage.w * (fromRight ? 0.72 + ((s >>> 8) & 15) * 0.014 : 0.08 + ((s >>> 8) & 15) * 0.014);
          const y0 = this.stage.y + Math.max(12, this.stage.h * (0.08 + ((s >>> 12) & 15) * 0.014));
          const dir = fromRight ? -1 : 1;
          this.star = { x: x0, y: y0, vx: dir * 240, vy: 110, t: 0, life: 0.75 };
          this.starIn = 9 + ((s >>> 16) % 8);
        }
      }
    } else if (this.star) {
      this.star = null;
    }
    if (this.fade < 1) this.fade = Math.min(1, this.fade + dt / 0.24);
    return busy;
  }
  private ensureDustLayer(): boolean {
    const parent = this.back.parentElement;
    if (!parent || typeof parent.insertBefore !== 'function') return false;
    if (!this.dustCanvas) {
      const c = document.createElement('canvas');
      c.dataset.dots = 'dust';
      c.setAttribute('aria-hidden', 'true');
      const p = c.getContext?.('2d');
      if (!p) return false;
      this.dustCanvas = c; this.dustPen = p;
    }
    if (this.dustCanvas.parentElement !== parent) parent.insertBefore(this.dustCanvas, this.back);
    const d = this.dpr, wide = Math.round(this.W * d), high = Math.round(this.H * d);
    if (this.dustCanvas.width !== wide || this.dustCanvas.height !== high) {
      this.dustCanvas.width = wide; this.dustCanvas.height = high;
      this.dustCanvas.style.width = `${this.W}px`; this.dustCanvas.style.height = `${this.H}px`;
      this.dustDirty = true;
    }
    return true;
  }
  private drawDotSlice(pen: CanvasRenderingContext2D, from: number, to: number, cover: number, hasLens: boolean, sheet: boolean, hasClear: boolean, hasWaves: boolean, hasGoing: boolean): number {
    const { stamps, stats: st, words, dust } = this;
    if (!stamps) return 0;
    const quiet = this.quietBuf; quiet.length = 0;
    const leaves = this.leavesSet;
    const { lensMinX, lensMaxX, lensMinY, lensMaxY } = this;
    const clear = this.clearBuf;
    const maxW = this.W - 2, maxH = this.H - 2;
    let lastAlpha = -1, drawn = 0;
    for (let i = from; i < to; i++) {
      let x = this.x[i], y = this.y[i], a = this.a[i], s = this.s[i], tint = 0, hue: 2 | 3 = 2; const mine = this.lent[i] === 1, leaving = hasGoing && leaves.has(i);
      if (i < DUST && hasClear) for (const q of clear) { const dx = x - q[0], dy = y - q[1], l = Math.hypot(dx, dy); if (l < q[2] && l > 0) { x += (dx / l) * (q[2] - l) * 0.62; y += (dy / l) * (q[2] - l) * 0.62; } } // the picture makes room for a light
      if (!mine && hasWaves) for (const v of this.waves) {
        const dx = x - v.x, dy = y - v.y, r = Math.hypot(dx, dy) || 1, base = v.flow ? MOTION.flow : MOTION.ring, speed = v.speed ?? base.speed, band = v.band ?? base.band, life = v.life ?? base.life, left = 1 - v.t / life;
        if (!v.flow) { const off = Math.abs(r - v.t * speed); if (off < band && !this.reduced) { const f = (1 - off / band) * left; x += (dx / r) * 7 * f; y += (dy / r) * 7 * f; } continue; }
        let up = Math.exp(-r / 70) * left;
        if (!this.reduced) { const back = (v.t * speed - r) / band; if (back < 0 || back >= 1) continue; up = smooth(back < 0.3 ? back / 0.3 : (1 - back) / 0.7) * Math.sqrt(left) * Math.min(1, left * 3); const push = v.done ? 1 : 1.2; x += (dx / r) * up * push; y += (dy / r) * up * push; }
        if (up > tint) { tint = up; hue = v.hue ?? 2; } a += up * (i < PICTURE ? 0.3 : 0.55); s += up * (i < PICTURE ? 0.35 : 0.8);
      }
      if (y > cover - 26 && i < DUST) {
        const z = clamp((y - cover + 26) / 70, 0, 1), part = (i * 0.618034) % 1;
        if (i < PICTURE && this.picture.letters && words.inLine(y, this.stage.x, this.stage.x + this.stage.w)) { a = MOTION.dim; x += (part - 0.5) * 44; y += (((i * 0.381966) % 1) - 0.5) * 44; }
        else if (i < PICTURE) a *= part > MOTION.fewer * z ? 1 - MOTION.under * z : 1 - z;
        else { y = Math.min(y + smooth(z) * (part - 0.5) * 110, Math.max(y, this.floor - 4)); a *= 1 - 0.55 * smooth(z); }
      }
      x = clamp(x, 2, maxW); y = clamp(y, 2, maxH); a = Math.min(1, a) * this.fade;
      if (!leaving) a = Math.max(MOTION.dim, a);
      if (!(x >= 0 && y >= 0 && x <= this.W && y <= this.H)) st.outside++;
      const m = hasLens && !mine && x > lensMinX && x < lensMaxX && y > lensMinY && y < lensMaxY ? this.lens.find((b) => x > b.x + 5 && x < b.x + b.w - 5 && y > b.y + 5 && y < b.y + b.h - 5) : null;
      const baseIndex = i < PICTURE && this.picColour[i] === 1 ? 1 : 0;
      const frostStamp = m ? this.frost[tint > 0.4 ? hue : baseIndex] : null;
      const veiled = sheet ? this.frost[mine ? this.dotColour[i] : tint > 0.4 ? hue : baseIndex] : null;
      if (veiled) {
        const z = s * 1.6 + 4;
        if (a !== lastAlpha) { pen.globalAlpha = a; lastAlpha = a; }
        pen.drawImage(veiled, x - z / 2, y - z / 2, z, z);
      } else if (m && frostStamp) {
        const z = m.thick ? 20 : 9, ma = Math.min(1, m.thick ? a * 2 : a * 0.95);
        if (ma !== lastAlpha) { pen.globalAlpha = ma; lastAlpha = ma; }
        pen.drawImage(frostStamp, x - z / 2, y - z / 2, z, z);
      } else if (mine || (!this.concept && !this.picture.planet) ? words.behind(x, y) : words.near(x, y, Math.max(5, Math.ceil(s * 0.5) + 4), Math.max(7, Math.ceil(s * 0.5) + 4))) {
        if (dust === null) continue;
        s = Math.min(s, 1.75); a = Math.min(a, MOTION.dim);
        if (leaving) {
          if (a !== lastAlpha) { pen.globalAlpha = a; lastAlpha = a; }
          pen.fillStyle = dust; pen.fillRect(x - s / 2, y - s / 2, s, s);
        } else quiet.push(x, y, s);
      } else {
        const hi = this.dotColour[i];
        if (!this.softOff && this.glow > 0 && mine && (hi === 2 || hi === 3) && this.s[i] > 3.85 && this.halo[hi]) {
          const z = 46 + 22 * this.glow, ha = Math.min(1, a * 0.5 * this.glow);
          if (ha !== lastAlpha) { pen.globalAlpha = ha; lastAlpha = ha; }
          pen.drawImage(this.halo[hi]!, x - z / 2, y - z / 2, z, z);
        }
        const ramp = hue === 3 ? stamps.greenFlow : stamps.flow;
        const own = hi === 2 ? stamps.yellow : hi === 3 ? stamps.green : stamps.ink;
        const base = baseIndex === 1 ? stamps.accent : stamps.ink;
        if (a !== lastAlpha) { pen.globalAlpha = a; lastAlpha = a; }
        pen.drawImage(mine ? own : tint > 0.04 ? ramp[Math.min(ramp.length - 1, Math.floor(Math.pow(tint, 0.7) * ramp.length))]! : base, x - s / 2, y - s / 2, s, s);
      }
      drawn++; if (!leaving && a < st.faintest) st.faintest = a;
    }
    if (quiet.length && dust !== null) {
      pen.globalAlpha = MOTION.dim; pen.fillStyle = dust; pen.beginPath();
      for (let i = 0; i < quiet.length; i += 3) { const s = quiet[i + 2] * 0.89; pen.rect(quiet[i] - s / 2, quiet[i + 1] - s / 2, s, s); }
      pen.fill();
    }
    return drawn;
  }
  private drawDustSprites(pen: CanvasRenderingContext2D, cover: number, hasLens: boolean): number {
    const sp0 = this.dotSprites[0]!, quiet = this.quietBuf; quiet.length = 0;
    const d = this.dpr, { words, dust, lensMinX, lensMaxX, lensMinY, lensMaxY } = this;
    const maxW = this.W - 2, maxH = this.H - 2, frost0 = this.frost[0], st = this.stats;
    let lastAlpha = -1, drawn = 0;
    pen.setTransform(1, 0, 0, 1, 0, 0);
    pen.clearRect(0, 0, this.dustCanvas!.width, this.dustCanvas!.height);
    for (let i = PICTURE; i < COUNT; i++) {
      let x = this.x[i], y = this.y[i], a = this.a[i], s = this.s[i];
      if (y > cover - 26 && i < DUST) {
        const z = clamp((y - cover + 26) / 70, 0, 1), part = (i * 0.618034) % 1;
        y = Math.min(y + smooth(z) * (part - 0.5) * 110, Math.max(y, this.floor - 4));
        a *= 1 - 0.55 * smooth(z);
      }
      x = clamp(x, 2, maxW); y = clamp(y, 2, maxH); a = Math.max(MOTION.dim, Math.min(1, a));
      const dx = x * d, dy = y * d;
      const m = hasLens && x > lensMinX && x < lensMaxX && y > lensMinY && y < lensMaxY ? this.lens.find((b) => x > b.x + 5 && x < b.x + b.w - 5 && y > b.y + 5 && y < b.y + b.h - 5) : null;
      if (m && frost0) {
        const z = (m.thick ? 20 : 9) * d, ma = Math.min(1, m.thick ? a * 2 : a * 0.95);
        if (ma !== lastAlpha) { pen.globalAlpha = ma; lastAlpha = ma; }
        pen.drawImage(frost0, dx - z / 2, dy - z / 2, z, z);
      } else if (words.near(x, y, 5, 7)) {
        if (dust === null) continue;
        quiet.push(dx, dy, Math.min(s, 1.75) * d);
      } else {
        const sz = Math.max(1, Math.min(18, Math.round(s * d)));
        if (a !== lastAlpha) { pen.globalAlpha = a; lastAlpha = a; }
        pen.drawImage(sp0[sz - 1]!, Math.round(dx - sz / 2), Math.round(dy - sz / 2));
      }
      drawn++; if (a < st.faintest) st.faintest = a;
    }
    if (quiet.length && dust !== null) {
      pen.globalAlpha = MOTION.dim; pen.fillStyle = dust; pen.beginPath();
      for (let i = 0; i < quiet.length; i += 3) { const qz = quiet[i + 2] * 0.89; pen.rect(quiet[i] - qz / 2, quiet[i + 1] - qz / 2, qz, qz); }
      pen.fill();
    }
    return drawn;
  }
  private draw(): void {
    const d = this.dpr, { pen, stamps, stats: st, words } = this, cover = this.cover ?? Infinity;
    const leaves = this.leavesSet; leaves.clear();
    const hasGoing = this.going.length > 0;
    if (hasGoing) for (const g of this.going) leaves.add(g.i);
    const head = this.waits?.crew[0], planet = this.picture.planet === true, sheet = !this.softOff && this.lens.some((b) => b.sheet);
    const hasLens = !this.softOff && this.lens.length > 0, hasWaves = this.waves.length > 0;
    const clear = this.clearBuf; clear.length = 0;
    if (head !== undefined) clear.push([this.x[head], this.y[head], 14]);
    for (const k of this.taskList) {
      if (!k.crew.length || k.behind || k.hidden) continue;
      if (k.merged) clear.push([this.x[k.crew[0]!], this.y[k.crew[0]!], 14]);
      else { let sx = 0, sy = 0; for (const i of k.crew) { sx += this.x[i]; sy += this.y[i]; } clear.push([sx / k.crew.length, sy / k.crew.length, planet ? 16 : ROOM]); }
    }
    if (!stamps) return;
    const canSplit = planet && !hasWaves && !hasGoing && !this.finger && !this.taskList.length && !this.waits && !sheet && !this.star && this.hurry <= 0 && this.fade >= 1 && this.ensureDustLayer();
    let drawn = 0;
    if (canSplit && this.dustPen && this.dustCanvas) {
      this.ensureDotSprites();
      if (this.dustDirty || !this.dustShown || Math.abs(this.sky - this.dustSky) >= DUST_STEP) {
        this.dustCount = this.drawDustSprites(this.dustPen, cover, hasLens);
        this.dustSky = this.sky;
        this.dustDirty = false;
        this.dustShown = true;
      }
      pen.setTransform(1, 0, 0, 1, 0, 0);
      if (this.dirtyRect) pen.clearRect(this.dirtyRect[0], this.dirtyRect[1], this.dirtyRect[2], this.dirtyRect[3]);
      else pen.clearRect(0, 0, this.back.width, this.back.height);
      const sp0 = this.dotSprites[0]!, sp1 = this.dotSprites[1]!, quiet = this.quietBuf; quiet.length = 0;
      const { dust } = this, hasL = hasLens, maxW = this.W - 2, maxH = this.H - 2;
      const { lensMinX, lensMaxX, lensMinY, lensMaxY } = this;
      if (this.drawOrderDirty) {
        const ord = this.drawOrder, inv = new Uint16Array(PICTURE);
        for (let i = 0; i < PICTURE; i++) inv[this.slot[i]!] = i;
        for (let k = 0; k < PICTURE; k++) ord[k] = inv[k]!;
        this.drawOrderDirty = false;
      }
      const ord = this.drawOrder;
      let lastAlpha = -1, x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
      for (let idx = 0; idx < PICTURE; idx++) {
        const i = ord[idx]!;
        let x = this.x[i], y = this.y[i], a = this.a[i], s = this.s[i];
        const col = this.picColour[i] === 1 ? 1 : 0;
        const n = idx + 1 < PICTURE ? ord[idx + 1]! : -1;
        const pair = n >= 0 && Math.abs(this.x[n] - x) < 0.02 && Math.abs(this.y[n] - y) < 0.02 && Math.abs(this.s[n] - s) < 0.02 && (this.picColour[n] === 1 ? 1 : 0) === col;
        let a2 = 0;
        if (y > cover - 26) {
          const z = clamp((y - cover + 26) / 70, 0, 1);
          const part = (i * 0.618034) % 1;
          a *= part > MOTION.fewer * z ? 1 - MOTION.under * z : 1 - z;
          if (pair) {
            const part2 = (n * 0.618034) % 1;
            a2 = this.a[n] * (part2 > MOTION.fewer * z ? 1 - MOTION.under * z : 1 - z);
          }
        } else if (pair) {
          a2 = this.a[n];
        }
        x = clamp(x, 2, maxW); y = clamp(y, 2, maxH); a = Math.max(MOTION.dim, Math.min(1, a));
        const minA = pair ? Math.min(a, (a2 = Math.max(MOTION.dim, Math.min(1, a2)))) : a;
        const dx = x * d, dy = y * d, pad = Math.max(s + 4, 12) * d;
        if (dx - pad < x0) x0 = dx - pad;
        if (dx + pad > x1) x1 = dx + pad;
        if (dy - pad < y0) y0 = dy - pad;
        if (dy + pad > y1) y1 = dy + pad;
        const m = hasL && x > lensMinX && x < lensMaxX && y > lensMinY && y < lensMaxY ? this.lens.find((b) => x > b.x + 5 && x < b.x + b.w - 5 && y > b.y + 5 && y < b.y + b.h - 5) : null;
        if (m) {
          const frostStamp = this.frost[col];
          if (frostStamp) {
            const z = (m.thick ? 20 : 9) * d, ma = Math.min(1, m.thick ? a * 2 : a * 0.95);
            if (ma !== lastAlpha) { pen.globalAlpha = ma; lastAlpha = ma; }
            pen.drawImage(frostStamp, dx - z / 2, dy - z / 2, z, z);
            drawn++; if (a < st.faintest) st.faintest = a; continue;
          }
        }
        if (words.near(x, y, Math.max(5, Math.ceil(s * 0.5) + 4), Math.max(7, Math.ceil(s * 0.5) + 4))) {
          if (dust === null) { if (pair) idx++; continue; }
          quiet.push(dx, dy, Math.min(s, 1.75) * d);
        } else {
          const sz = Math.max(1, Math.min(18, Math.round(s * d)));
          const spr = (col === 1 ? sp1 : sp0)[sz - 1]!;
          const da = pair ? 1 - (1 - a) * (1 - a2) : a;
          if (da !== lastAlpha) { pen.globalAlpha = da; lastAlpha = da; }
          pen.drawImage(spr, Math.round(dx - sz / 2), Math.round(dy - sz / 2));
        }
        drawn += pair ? 2 : 1; if (minA < st.faintest) st.faintest = minA; if (pair) idx++;
      }
      if (quiet.length && dust !== null) {
        pen.globalAlpha = MOTION.dim; pen.fillStyle = dust; pen.beginPath();
        for (let i = 0; i < quiet.length; i += 3) { const qz = quiet[i + 2] * 0.89; pen.rect(quiet[i] - qz / 2, quiet[i + 1] - qz / 2, qz, qz); }
        pen.fill();
      }
      const rx0 = Math.max(0, Math.floor(x0)), ry0 = Math.max(0, Math.floor(y0));
      this.dirtyRect = [rx0, ry0, Math.min(this.back.width, Math.ceil(x1)) - rx0, Math.min(this.back.height, Math.ceil(y1)) - ry0];
      drawn += this.dustCount;
    } else {
      if (this.dustShown && this.dustPen && this.dustCanvas) {
        this.dustPen.setTransform(1, 0, 0, 1, 0, 0);
        this.dustPen.clearRect(0, 0, this.dustCanvas.width, this.dustCanvas.height);
        this.dustShown = false;
      }
      this.dirtyRect = null;
      pen.setTransform(d, 0, 0, d, 0, 0); pen.clearRect(0, 0, this.W, this.H);
      drawn = this.drawDotSlice(pen, 0, COUNT, cover, hasLens, sheet, clear.length > 0, hasWaves, hasGoing);
    }
    // Rare plain white shooting star in the quiet sky (never yellow/green, never drawn behind words or the open phone sheet).
    if (this.star && !sheet && stamps) {
      const p = clamp(this.star.t / this.star.life, 0, 1);
      const env = Math.sin(p * Math.PI);
      const nx = -this.star.vx / 264, ny = -this.star.vy / 264;
      for (let k = 0; k < 6; k++) {
        const sx = this.star.x + nx * k * 7, sy = this.star.y + ny * k * 7;
        if (sx < 4 || sx > this.W - 4 || sy < 4 || sy > this.floor - 4 || words.near(sx, sy, 5, 7)) continue;
        const sz = Math.max(1.1, 2.8 - k * 0.3);
        pen.globalAlpha = env * (0.75 - k * 0.11);
        pen.drawImage(stamps.ink, sx - sz / 2, sy - sz / 2, sz, sz);
      }
    }
    st.frames++; st.min = Math.min(st.min, drawn); st.max = Math.max(st.max, drawn);
  }
  /** Current picture geometry so the glow canvas sits on the exact center and radius of the picture. */
  geometry(): { W: number; H: number; cx: number; cy: number; R: number } { return { W: this.W, H: this.H, cx: this.cx, cy: this.cy, R: this.R }; }
  /** Counted while drawing, not assumed. pass = the picture had all its dots in every drawing since the page opened, and none was off the page. */
  check(): Counted & { pass: boolean } { const s = this.stats; return { ...s, pass: s.min === COUNT && s.max === COUNT && s.outside === 0 }; }
}
