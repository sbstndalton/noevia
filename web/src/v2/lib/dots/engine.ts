// One fixed set of dots draws the moving background. COUNT dots are made once, in the constructor, and nothing here adds or removes one: another picture only gives the same
// dots new places. Canvas 2D in flat colours of the page. A picture moves only while she works. While something waits for an answer its light wanders like a star, and the dust drifts
// with it, slowly. Otherwise all is still, and then nothing is drawn; a hidden page draws nothing either.
//   PICTURE  what she is doing    HORIZON  the one calm line under every picture    FIELD  quiet dust over the whole page
//   CARRIERS two for each light: one is the light in the picture, the other the mark in its row. When the state changes, the two swap places.
import { CARRIERS, clamp, COUNT, FIELD, hill, HORIZON, LINE, MAX_TASKS, PICTURE, rng, SCENES, type SceneName } from './pictures';
import { fresh, type Counted } from './count';

export { COUNT, SCENES };
const TAU = Math.PI * 2, FIRST = COUNT - CARRIERS;

/** Motion, all in one place. */
export const MOTION = {
  speed: 8.5, // spring rate of a dot on its way (1/s): about 0.7 s to arrive, never overshoots
  sweep: 0.24, // s between the first and the last dot leaving, left to right
  arc: 1.5, // how far the path bends; every dot bends the same way
  carrier: 7, // spring rate of a light
  waveSpeed: 330, // px/s of the ring that runs out from a landing
  waveLife: 1.15, // s
  calmFps: 30, // while only the picture moves
  skyFps: 15, // while only the sky does
  skyPace: 0.45, // and how fast it turns then
  dim: 0.12, // no dot is ever fainter than this, and dust behind words never brighter
};

/** Flat colours of the page. `dust` is for dots behind words; null: no colour leaves the words readable, and the dust stays inside the picture's box. */
export interface Colours { ink: string; dust: string | null; yellow: string; green: string }
export interface Rect { x: number; y: number; w: number; h: number }
export type LightState = 'waiting' | 'working' | 'needs' | 'ready';
const INK = 0, DUST = 1, YELLOW = 2, GREEN = 3;
const colourOf = (state: LightState): number => (state === 'needs' ? YELLOW : state === 'ready' ? GREEN : INK);
interface Light { id: string; state: LightState; light: number; mark: number; seated: boolean; seat: HTMLElement | null; fresh: boolean; changed: boolean; flying: boolean; loud: boolean; land: number }
interface Wave { x: number; y: number; c: number; t: number }

export class NoeviaDots {
  readonly x = new Float32Array(COUNT); readonly y = new Float32Array(COUNT);
  private vx = new Float32Array(COUNT); private vy = new Float32Array(COUNT); private a = new Float32Array(COUNT); private s = new Float32Array(COUNT);
  private tx = new Float32Array(COUNT); private ty = new Float32Array(COUNT); private ta = new Float32Array(COUNT); private ts = new Float32Array(COUNT); private wait = new Float32Array(COUNT);
  private c = new Uint8Array(COUNT);
  private slot = Uint16Array.from({ length: PICTURE }, (_, i) => i);
  /** Where each dot of dust lives: [across, down (0 to 1 beside the picture, 1 to 2 below it), brightness, size]. */
  private lives: [number, number, number, number][] = [];
  private tasks: Light[] = [];
  private owner = new Int8Array(CARRIERS).fill(-1);
  private waves: Wave[] = [];
  private stamps: HTMLCanvasElement[] | null = null;
  private scene: SceneName = 'rest';
  private stage: Rect = { x: 0, y: 0, w: 1, h: 1 };
  private W = 0; private H = 0; private floor = 0; private R = 1; private cx = 0; private cy = 0; private dpr = 1;
  /** The picture's time, and the sky's: a light and the dust move on also while the picture stands still. */
  private clock = 0; private sky = 0; private last = 0; private fade = 1; private raf = 0;
  /** For so many seconds dots are on their way to a new place: those are drawn as often as the screen can. */
  private hurry = 0;
  private inside = false; private started = false; private known = false; private dirty = false; private away = false;
  private o = { u: 0, v: 0, a: 1 };
  private readonly pen: CanvasRenderingContext2D; private readonly fore: CanvasRenderingContext2D;
  private readonly back: HTMLCanvasElement; private readonly front: HTMLCanvasElement;
  private readonly seatOf: (id: string) => HTMLElement | null;
  /** She is at something: only then does a picture move. */
  working = false;
  reduced: boolean;
  /** Told once when a picture could not be drawn; nothing is drawn after that. */
  broken: (error: unknown) => void = () => undefined;
  readonly stats: Counted;

  /** back: canvas behind the page. front: canvas over it, only for a light in flight. seatOf(id): the element in the open page where the mark of that light sits. */
  constructor({ back, front, seatOf = () => null, reduced = false, stats = fresh() }: { back: HTMLCanvasElement; front: HTMLCanvasElement; seatOf?: (id: string) => HTMLElement | null; reduced?: boolean; stats?: Counted }) {
    this.back = back; this.front = front; this.pen = back.getContext('2d')!; this.fore = front.getContext('2d')!;
    this.seatOf = seatOf; this.reduced = reduced; this.stats = stats;
    const r = rng(7);
    for (let i = 0; i < FIELD + CARRIERS; i++) this.lives.push([r(), i % 5 < 3 ? Math.pow(r(), 0.9) : 1 + r(), 0.16 + r() * 0.3, 0.9 + r() * 0.7]);
    document.addEventListener('visibilitychange', () => { this.last = 0; this.wake(); });
  }

  /** The page's own colours; nothing is mixed here. */
  paint(colours: Colours): void {
    this.stamps = [colours.ink, colours.dust ?? colours.ink, colours.yellow, colours.green].map((col) => {
      const c = document.createElement('canvas'); c.width = c.height = 32;
      const p = c.getContext('2d')!; p.fillStyle = col; p.beginPath(); p.arc(16, 16, 15, 0, TAU); p.fill();
      return c;
    });
    const inside = colours.dust === null, moves = inside !== this.inside;
    this.inside = inside;
    if (moves && this.started) { this.aim(); this.leave(0); }
    this.wake();
  }

  /** The page's size, the box the picture may use (text never goes in it), and where the message box begins (no dot goes behind it). */
  place(w: number, h: number, stage: Rect, floor = h): void {
    const first = !this.started || this.away;
    this.W = w; this.H = h; this.stage = stage; this.floor = floor;
    this.R = Math.min(stage.h * 0.4, stage.w / 3.7); this.cx = stage.x + stage.w / 2; this.cy = stage.y + stage.h * 0.45;
    const d = this.dpr = Math.min(2, window.devicePixelRatio || 1);
    const wide = Math.round(w * d), high = Math.round(h * d), emptied = this.back.width !== wide || this.back.height !== high;
    if (emptied) for (const c of [this.back, this.front]) { c.width = wide; c.height = high; c.style.width = `${w}px`; c.style.height = `${h}px`; }
    this.started = true; this.away = false;
    this.aim();
    if (first) this.jump(); else this.leave(0);
    this.wake();
    if (emptied && !document.hidden) this.safely(() => this.draw()); // another size empties a canvas: not one picture without the dots
  }
  /** There is no room for the picture, or her page is closed: nothing is drawn until `place`. The dots stay as they are. */
  leaveOff(): void { this.away = true; this.last = 0; this.waves = []; for (const k of this.tasks) k.flying = false; if (this.raf) cancelAnimationFrame(this.raf); this.raf = 0; }

  private horizon(x: number): number { const l = LINE[this.scene], s = this.stage, k = (x - s.x) / s.w; return s.y + s.h - 6 - l[0] * hill((k - l[1]) / l[2]); }

  /** Give every dot its place in the present picture. The only place where targets are set. */
  private aim(): void {
    const sc = SCENES[this.scene], o = this.o, { x: sx, y: sy, w: sw, h: sh } = this.stage, t = this.sky;
    for (let i = 0; i < PICTURE; i++) {
      sc.at(this.slot[i], this.clock, o);
      this.tx[i] = this.cx + o.u * this.R; this.ty[i] = this.cy + o.v * this.R; this.ta[i] = Math.max(MOTION.dim, o.a); this.ts[i] = 1.75;
    }
    for (let k = 0; k < HORIZON; k++) { const i = PICTURE + k, x = sx + ((k + 0.5) / HORIZON) * sw; this.tx[i] = x; this.ty[i] = this.horizon(x); this.ta[i] = 0.2 + 0.5 * hill(((k + 0.5) / HORIZON) * 2 - 1); this.ts[i] = 1.4; }
    for (let k = 0; k < FIELD; k++) this.rest(PICTURE + HORIZON + k, k);
    for (let c = 0; c < CARRIERS; c++) if (this.owner[c] < 0) { this.rest(FIRST + c, FIELD + c); this.c[FIRST + c] = INK; }
    this.tasks.forEach((k, j) => {
      // A star among the stars: it has a region of the sky and wanders there.
      const i = k.light, f1 = (j * 0.618034 + 0.17) % 1, f2 = (j * 0.381966 + 0.13) % 1, twinkle = 0.86 + 0.14 * Math.sin(t * 1.3 + j * 2.1), plain = !colourOf(k.state);
      this.tx[i] = sx + sw * (0.07 + 0.86 * f1) + 30 * Math.sin(t * 0.13 + j * 1.7) + 9 * Math.sin(t * 0.31 + j); this.ty[i] = sy + sh * (0.07 + 0.62 * f2) + 15 * Math.cos(t * 0.11 + j * 2.3);
      this.ta[i] = (k.state === 'waiting' ? 0.45 : plain ? 0.8 : 0.95) * twinkle; this.ts[i] = plain ? 1.9 : 2.9; this.c[i] = colourOf(k.state);
      const m = k.mark; if (k.seated) return;
      const box = k.seat?.isConnected ? k.seat.getBoundingClientRect() : null;
      if (box?.width) { this.tx[m] = box.left + box.width / 2; this.ty[m] = box.top + box.height / 2; this.ta[m] = 1; this.ts[m] = 8; this.c[m] = colourOf(k.state); }
      else { this.rest(m, FIELD + (m - FIRST)); this.c[m] = INK; }
    });
    // Nothing may leave the page: a dot off the screen is a dot taken away.
    for (let i = 0; i < COUNT; i++) { this.tx[i] = clamp(this.tx[i], 3, this.W - 3); this.ty[i] = clamp(this.ty[i], 3, this.H - 3); }
  }
  /** A place in the dust, which drifts a little, all of it. Behind words (above and below the picture's box) every dot is as faint as a dot may be, so that they stay easy to read. */
  private rest(i: number, k: number): void {
    const h = this.lives[k], s = this.stage, below = h[1] > 1, dx = 5 * Math.sin(this.sky * 0.17 + k * 1.3), dy = 4 * Math.cos(this.sky * 0.14 + k * 2.1);
    if (this.inside) { this.tx[i] = s.x + h[0] * s.w + dx; this.ty[i] = clamp(s.y + (below ? h[1] - 1 : h[1]) * s.h + dy, s.y, s.y + s.h); }
    else {
      this.tx[i] = (below ? h[0] * this.W : s.x + h[0] * s.w) + dx;
      this.ty[i] = (below ? s.y + s.h + (h[1] - 1) * (this.floor - s.y - s.h - 6) : s.y * 0.3 + h[1] * (s.y * 0.7 + s.h)) + dy;
    }
    this.ta[i] = this.behindWords(this.ty[i]) ? MOTION.dim : h[2]; this.ts[i] = h[3];
  }
  private behindWords(y: number): boolean { return y < this.stage.y || y > this.stage.y + this.stage.h; }
  private jump(): void { for (let i = 0; i < COUNT; i++) { this.x[i] = this.tx[i]; this.y[i] = this.ty[i]; this.a[i] = this.ta[i]; this.s[i] = this.ts[i]; this.vx[i] = this.vy[i] = this.wait[i] = 0; } }

  /** Another picture, same dots. Neighbours travel together. */
  show(name: SceneName): void {
    if (name === this.scene) return;
    if (!this.started) { this.scene = name; return; }
    // Forty columns of forty, by rank and not by position: left stays left, top stays top, and nothing tears.
    const order = (px: (i: number) => number, py: (i: number) => number): number[] => {
      const all = Array.from({ length: PICTURE }, (_, i) => i).sort((a, b) => px(a) - px(b)), out: number[] = [];
      for (let c = 0; c < PICTURE; c += 40) out.push(...all.slice(c, c + 40).sort((a, b) => py(a) - py(b)));
      return out;
    };
    const from = order((i) => this.x[i], (i) => this.y[i]);
    this.scene = name;
    const sc = SCENES[name], o = this.o, U = new Float32Array(PICTURE), V = new Float32Array(PICTURE);
    for (let k = 0; k < PICTURE; k++) { sc.at(k, this.clock, o); U[k] = this.cx + o.u * this.R; V[k] = this.cy + o.v * this.R; }
    const to = order((i) => U[i], (i) => V[i]);
    for (let k = 0; k < PICTURE; k++) this.slot[from[k]] = to[k];
    this.reseat(); this.aim();
    if (this.reduced) this.blink(); else this.leave(MOTION.sweep);
    this.wake();
  }
  /** Every dot sets off, left to right, all bending the same way. A dot already moving just turns. */
  private leave(sweep: number): void {
    if (this.reduced) return this.jump();
    this.hurry = 1.5;
    for (let i = 0; i < FIRST; i++) {
      const dx = this.tx[i] - this.x[i], dy = this.ty[i] - this.y[i]; if (dx * dx + dy * dy < 9) continue;
      this.wait[i] = sweep * clamp((this.x[i] - this.stage.x) / this.stage.w, 0, 1); this.vx[i] += -dy * MOTION.arc; this.vy[i] += dx * MOTION.arc;
    }
  }
  /** Reduced motion: nothing travels. The picture dims, changes, and comes back. */
  private blink(): void { this.fade = 0.25; this.jump(); }

  // ---- Lights ----
  /** The newest MAX_TASKS are shown. */
  setTasks(list: readonly { id: string; state: LightState }[]): void {
    const want = list.slice(0, MAX_TASKS), old = new Map(this.tasks.map((k) => [k.id, k])), next: Light[] = [];
    for (const k of this.tasks) if (!want.some((w) => w.id === k.id)) { if (k.seated) this.stand(k); for (const i of [k.light, k.mark]) this.owner[i - FIRST] = -1; }
    for (const w of want) {
      let k = old.get(w.id);
      if (!k) {
        const free: number[] = [];
        for (let c = 0; c < CARRIERS && free.length < 2; c++) if (this.owner[c] < 0) { this.owner[c] = 1; free.push(FIRST + c); }
        k = { id: w.id, state: w.state, light: free[0], mark: free[1], seated: false, seat: null, fresh: true, changed: false, flying: false, loud: false, land: INK };
      } else if (k.state !== w.state) { k.state = w.state; k.changed = true; }
      next.push(k);
    }
    this.tasks = next;
    // What was already there when the page opened makes no fuss.
    if (!this.known || !this.started) { this.known = true; next.forEach((k) => { k.fresh = k.changed = false; }); if (!this.started) return; }
    this.hurry = 1.5; this.reseat();
    for (const k of next) if (k.changed || k.fresh) {
      // The mark in the row goes up into the picture, and the old light comes down to the row.
      if (k.changed) { if (k.seated) this.stand(k); const m = k.mark; k.mark = k.light; k.light = m; }
      k.flying = true; k.land = colourOf(k.state); k.loud = k.fresh || k.land > 0; k.changed = k.fresh = false;
      const i = k.light; if (!this.reduced) { this.s[i] = 6; this.vy[i] -= 160; }
    }
    this.aim();
    if (this.reduced) { for (const k of next) if (k.flying) { if (k.loud) this.ring(this.tx[k.light], this.ty[k.light], k.land); k.flying = false; } this.jump(); this.sit(true); }
    this.wake();
  }
  /** The open page changed: marks leave rows that are gone and look for new ones. */
  reseat(): void {
    for (const k of this.tasks) { const el = this.seatOf(k.id); if (el === k.seat && (!el || el.isConnected)) continue; if (k.seated) this.stand(k); k.seat = el; }
    if (!this.started) return;
    this.aim();
    if (this.reduced) { this.jump(); this.sit(true); }
    this.wake();
  }
  /** A mark that has arrived is drawn by the row itself, so it scrolls with it. Still one dot. */
  private sit(now = false): void {
    for (const k of this.tasks) {
      if (k.seated || !k.seat?.isConnected) continue;
      const m = k.mark;
      if (now || Math.hypot(this.tx[m] - this.x[m], this.ty[m] - this.y[m]) < 1.2) { k.seated = true; k.seat.classList.add('on'); k.seat.dataset.state = k.state; }
    }
  }
  private stand(k: Light): void {
    const b = k.seat?.isConnected ? k.seat.getBoundingClientRect() : null, m = k.mark;
    if (b?.width) { this.x[m] = clamp(b.left + b.width / 2, 3, this.W - 3); this.y[m] = clamp(b.top + b.height / 2, 3, this.H - 3); this.vx[m] = this.vy[m] = 0; }
    k.seat?.classList.remove('on'); k.seated = false;
  }
  private ring(x: number, y: number, c: number): void { this.waves.push({ x, y, c, t: 0 }); }

  // ---- Loop ----
  private wake(): void { if (!this.raf && this.started && !this.away && this.stamps && !document.hidden) this.raf = requestAnimationFrame(this.frame); }
  /** For a change of `working` or `reduced`. */
  go(): void { this.wake(); }
  private frame = (now: number): void => this.safely(() => this.next(now));
  private safely(draws: () => void): void { try { draws(); } catch (error) { this.leaveOff(); this.broken(error); } }
  private next(now: number): void {
    this.raf = 0; if (document.hidden || this.away) return;
    const gap = this.last ? now - this.last : 16.7, calm = this.hurry <= 0 && !this.waves.length && this.fade >= 1;
    const active = !this.reduced && this.working && SCENES[this.scene].live, live = active || (!this.reduced && this.tasks.length > 0);
    if (calm && this.last && gap < 1000 / (live && !active ? MOTION.skyFps : MOTION.calmFps) - 4) { this.raf = requestAnimationFrame(this.frame); return; }
    this.last = now;
    const dt = Math.min(0.1, gap / 1000); this.hurry -= dt;
    if (active) this.clock += dt;
    if (live) this.sky += dt * (active ? 1 : MOTION.skyPace);
    if (live || this.tasks.some((k) => !k.seated && k.seat)) this.aim();
    const busy = this.move(dt); this.sit(); this.draw();
    if (live || busy || this.waves.length || this.fade < 1) this.wake(); else this.last = 0;
  }
  private move(dt: number): boolean {
    let busy = false;
    for (let i = 0; i < COUNT; i++) {
      if (this.wait[i] > 0) { this.wait[i] -= dt; busy = true; continue; }
      const w = i < FIRST ? MOTION.speed : MOTION.carrier, e = Math.exp(-w * dt); // a spring with no bounce, exact for any frame time
      let d = this.x[i] - this.tx[i], q = (this.vx[i] + w * d) * dt; this.x[i] = clamp(this.tx[i] + (d + q) * e, 3, this.W - 3); this.vx[i] = (this.vx[i] - w * q) * e;
      const dx = d; d = this.y[i] - this.ty[i]; q = (this.vy[i] + w * d) * dt; this.y[i] = clamp(this.ty[i] + (d + q) * e, 3, this.H - 3); this.vy[i] = (this.vy[i] - w * q) * e;
      const z = 1 - Math.exp(-7 * dt); this.a[i] += (this.ta[i] - this.a[i]) * z; this.s[i] += (this.ts[i] - this.s[i]) * (1 - Math.exp(-4 * dt));
      if (Math.abs(dx) + Math.abs(d) > 1.5 || Math.abs(this.ta[i] - this.a[i]) > 0.03) busy = true;
    }
    for (const k of this.tasks) if (k.flying && Math.hypot(this.tx[k.light] - this.x[k.light], this.ty[k.light] - this.y[k.light]) < 7) { k.flying = false; if (k.loud) this.ring(this.x[k.light], this.y[k.light], k.land); }
    for (const v of this.waves) v.t += dt; this.waves = this.waves.filter((v) => v.t < MOTION.waveLife);
    if (this.fade < 1) this.fade = Math.min(1, this.fade + dt / 0.24);
    return busy;
  }
  private draw(): void {
    const d = this.dpr, { pen, fore, stamps } = this; let drawn = 0, outside = 0, faint = 1;
    if (!stamps) return;
    pen.setTransform(d, 0, 0, d, 0, 0); pen.clearRect(0, 0, this.W, this.H);
    if (this.dirty) { fore.setTransform(d, 0, 0, d, 0, 0); fore.clearRect(0, 0, this.W, this.H); this.dirty = false; }
    const inRow = new Set<number>(), above = new Set<number>(), lit = new Set<number>();
    for (const k of this.tasks) { lit.add(k.light); if (k.seated) inRow.add(k.mark); else if (k.seat) { above.add(k.mark); lit.add(k.mark); } if (k.flying) above.add(k.light); }
    const put = (p: CanvasRenderingContext2D, i: number): void => {
      let x = this.x[i], y = this.y[i], c = this.c[i], a = this.a[i], s = this.s[i];
      if (i < FIRST) {
        for (const v of this.waves) { // the ring that runs out from where a light landed
          const dx = x - v.x, dy = y - v.y, r = Math.hypot(dx, dy), off = Math.abs(r - v.t * MOTION.waveSpeed); if (off > 34 || !r) continue;
          const f = (1 - off / 34) * (1 - v.t / MOTION.waveLife);
          if (!this.reduced) { x += (dx / r) * 7 * f; y += (dy / r) * 7 * f; }
          if (f > 0.1) { if (v.c) c = v.c; a = Math.max(a, 0.25 + f * 0.8); s += f * 0.6; }
        }
      }
      x = clamp(x, 2, this.W - 2); y = clamp(y, 2, this.H - 2); a = Math.max(MOTION.dim, Math.min(1, a) * this.fade);
      // Whatever brought it there, a dot behind words is dust: only a light on its way passes them in its colour.
      if (!lit.has(i) && this.behindWords(y)) { c = DUST; a = MOTION.dim; s = Math.min(s, 1.75); }
      p.globalAlpha = a; p.drawImage(stamps[c], x - s / 2, y - s / 2, s, s); drawn++;
      if (a < faint) faint = a; if (x < 0 || y < 0 || x > this.W || y > this.H) outside++;
    };
    for (let i = 0; i < FIRST; i++) put(pen, i);
    for (let i = FIRST; i < COUNT; i++) { if (inRow.has(i)) { drawn++; continue; } if (above.has(i)) { this.dirty = true; put(fore, i); } else put(pen, i); }
    const st = this.stats; st.frames++; st.min = Math.min(st.min, drawn); st.max = Math.max(st.max, drawn); st.outside = Math.max(st.outside, outside); st.faintest = Math.min(st.faintest, faint); st.now = drawn; st.inRows = inRow.size;
  }
  /** Counted while drawing, not assumed. pass = the same number in every frame since the page opened. */
  check(): { made: number; fewest: number; most: number; inRows: number; offScreen: number; frames: number; pass: boolean } {
    const s = this.stats;
    return { made: this.x.length, fewest: s.min, most: s.max, inRows: s.inRows, offScreen: s.outside, frames: s.frames, pass: s.min === COUNT && s.max === COUNT && s.outside === 0 && this.x.length === COUNT };
  }
}
