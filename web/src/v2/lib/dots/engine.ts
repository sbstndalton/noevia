// One fixed set of dots draws the moving background. COUNT dots are made once, in the constructor, and no picture adds or removes one: another picture only gives the same
// dots new places. What waits for his answer brings one yellow dot of its own, which goes out when it is answered. Canvas 2D in flat colours of the page. A picture moves only while
// she works. While something waits, its dot wanders like a star and the dust drifts with it, slowly. Otherwise all is still and nothing is drawn; a hidden page draws nothing either.
//   PICTURE  what she is doing    HORIZON  the one calm line under every picture    FIELD  quiet dust over the whole page
import { clamp, COUNT, FIELD, hill, HORIZON, PICTURE, PICTURES, rng, sound, type Dot, type Picture } from './pictures';
import { fresh, type Counted } from './count';

export { COUNT };
const TAU = Math.PI * 2;
/** The dot of what waits: the last place in every list, after the COUNT of the picture. */
const STAR = COUNT;

/** Motion, all in one place. */
export const MOTION = {
  speed: 8.5, // spring rate of a dot on its way (1/s): about 0.7 s to arrive, never overshoots
  sweep: 0.24, // s between the first and the last dot leaving, left to right
  arc: 1.5, // how far the path bends; every dot bends the same way
  star: 7, // spring rate of the dot of what waits
  goes: 0.8, // s until it has gone out
  waveSpeed: 330, // px/s of the ring that runs out from it when it comes
  waveLife: 1.15, // s
  calmFps: 30, // while only the picture moves
  skyFps: 15, // while only the sky does
  skyPace: 0.45, // and how fast it turns then
  dim: 0.12, // no dot of the picture is ever fainter than this, and dust behind words never brighter
};

/** Flat colours of the page. `dust` is for dots behind words; null: no colour leaves the words readable, and the dust stays inside the picture's box. */
export interface Colours { ink: string; dust: string | null; yellow: string }
export interface Rect { x: number; y: number; w: number; h: number }
const INK = 0, DUST = 1, YELLOW = 2;

export class NoeviaDots {
  readonly x = new Float32Array(COUNT + 1); readonly y = new Float32Array(COUNT + 1);
  private vx = new Float32Array(COUNT + 1); private vy = new Float32Array(COUNT + 1); private a = new Float32Array(COUNT + 1); private s = new Float32Array(COUNT + 1);
  private tx = new Float32Array(COUNT + 1); private ty = new Float32Array(COUNT + 1); private ta = new Float32Array(COUNT + 1); private ts = new Float32Array(COUNT + 1); private wait = new Float32Array(COUNT + 1);
  private slot = Uint16Array.from({ length: PICTURE }, (_, i) => i);
  /** Where each dot of dust lives: [across, down (0 to 1 beside the picture, 1 to 2 below it), brightness, size]. */
  private lives: [number, number, number, number][] = [];
  /** What waits for his answer, and for how long its dot has been going out; null: there is none. */
  private waits: { id: string; gone: number | null } | null = null;
  private waves: { x: number; y: number; t: number }[] = [];
  private stamps: HTMLCanvasElement[] | null = null;
  private picture: Picture = PICTURES.rest;
  private stage: Rect = { x: 0, y: 0, w: 1, h: 1 };
  private W = 0; private H = 0; private floor = 0; private R = 1; private cx = 0; private cy = 0; private dpr = 1;
  /** The picture's time, and the sky's: the star and the dust move on also while the picture stands still. */
  private clock = 0; private sky = 0; private last = 0; private fade = 1; private raf = 0;
  /** For so many seconds dots are on their way to a new place: those are drawn as often as the screen can. */
  private hurry = 0;
  private inside = false; private started = false; private known = false; private away = false;
  private o: Dot = { u: 0, v: 0, s: 1.75, a: 1 };
  private readonly pen: CanvasRenderingContext2D;
  private readonly back: HTMLCanvasElement;
  /** She is at something: only then does a picture move. */
  working = false;
  reduced: boolean;
  /** Told once when a picture could not be drawn; nothing is drawn after that. */
  broken: (error: unknown) => void = () => undefined;
  readonly stats: Counted;

  /** back: the canvas behind the page. */
  constructor({ back, reduced = false, stats = fresh() }: { back: HTMLCanvasElement; reduced?: boolean; stats?: Counted }) {
    this.back = back; this.pen = back.getContext('2d')!; this.reduced = reduced; this.stats = stats;
    const r = rng(7);
    for (let i = 0; i < FIELD; i++) this.lives.push([r(), i % 5 < 3 ? Math.pow(r(), 0.9) : 1 + r(), 0.16 + r() * 0.3, 0.9 + r() * 0.7]);
    document.addEventListener('visibilitychange', () => { this.last = 0; this.wake(); });
  }

  /** The page's own colours; nothing is mixed here. */
  paint(colours: Colours): void {
    this.stamps = [colours.ink, colours.dust ?? colours.ink, colours.yellow].map((col) => {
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
    const d = this.dpr = Math.min(2, window.devicePixelRatio || 1), wide = Math.round(w * d), high = Math.round(h * d), emptied = this.back.width !== wide || this.back.height !== high;
    if (emptied) { this.back.width = wide; this.back.height = high; this.back.style.width = `${w}px`; this.back.style.height = `${h}px`; }
    this.started = true; this.away = false;
    this.aim();
    if (first) this.jump(); else this.leave(0);
    this.wake();
    if (emptied && !document.hidden) this.safely(() => this.draw()); // another size empties a canvas: not one picture without the dots
  }
  /** There is no room for the picture, or her page is closed: nothing is drawn until `place`. The dots stay as they are. */
  leaveOff(): void { this.away = true; this.known = false; this.last = 0; this.waves = []; if (this.waits?.gone != null) this.waits = null; if (this.raf) cancelAnimationFrame(this.raf); this.raf = 0; }

  private horizon(x: number): number { const l = this.picture.line, s = this.stage, k = (x - s.x) / s.w; return s.y + s.h - 6 - l[0] * hill((k - l[1]) / l[2]); }
  /** Where dot k of a picture is now. */
  private spot(p: Picture, k: number): Dot { const o = this.o, d = p.dots[k]; o.u = d.u; o.v = d.v; o.s = d.s; o.a = d.a; p.move?.(k, this.clock, o); return o; }

  /** Give every dot its place in the present picture. The only place where targets are set. */
  private aim(): void {
    const { x: sx, y: sy, w: sw, h: sh } = this.stage, t = this.sky;
    for (let i = 0; i < PICTURE; i++) {
      const o = this.spot(this.picture, this.slot[i]);
      this.tx[i] = this.cx + o.u * this.R; this.ty[i] = clamp(this.cy + o.v * this.R, sy, sy + sh); this.ta[i] = Math.max(MOTION.dim, o.a); this.ts[i] = clamp(o.s, 0.5, 4);
    }
    for (let k = 0; k < HORIZON; k++) { const i = PICTURE + k, x = sx + ((k + 0.5) / HORIZON) * sw; this.tx[i] = x; this.ty[i] = this.horizon(x); this.ta[i] = 0.2 + 0.5 * hill(((k + 0.5) / HORIZON) * 2 - 1); this.ts[i] = 1.4; }
    for (let k = 0; k < FIELD; k++) this.rest(PICTURE + HORIZON + k, k);
    // A star among the stars: it has a region of the sky and wanders there.
    this.tx[STAR] = sx + sw * (0.07 + 0.86 * 0.17) + 30 * Math.sin(t * 0.13) + 9 * Math.sin(t * 0.31); this.ty[STAR] = sy + sh * (0.07 + 0.62 * 0.13) + 15 * Math.cos(t * 0.11); this.ta[STAR] = 0.95; this.ts[STAR] = 3;
    // Nothing may leave the page: a dot off the screen is a dot taken away.
    for (let i = 0; i <= STAR; i++) { this.tx[i] = clamp(this.tx[i], 3, this.W - 3); this.ty[i] = clamp(this.ty[i], 3, this.H - 3); }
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
  private jump(): void { for (let i = 0; i <= STAR; i++) { this.x[i] = this.tx[i]; this.y[i] = this.ty[i]; this.a[i] = this.ta[i]; this.s[i] = this.ts[i]; this.vx[i] = this.vy[i] = this.wait[i] = 0; } }

  /** Another picture, same dots. Neighbours travel together. The one way in for a picture: a list that isn't whole or holds something else than numbers is the sun. */
  show(given: Picture | undefined): void {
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
    this.picture = next;
    const U = new Float32Array(PICTURE), V = new Float32Array(PICTURE);
    for (let k = 0; k < PICTURE; k++) { const o = this.spot(next, k); U[k] = this.cx + o.u * this.R; V[k] = this.cy + o.v * this.R; }
    const to = order((i) => U[i], (i) => V[i]);
    for (let k = 0; k < PICTURE; k++) this.slot[from[k]] = to[k];
    this.aim();
    if (this.reduced) { this.fade = 0.25; this.jump(); } else this.leave(MOTION.sweep); // reduced motion: nothing travels, the picture dims, changes, and comes back
    this.wake();
  }
  /** Every dot sets off, left to right, all bending the same way. A dot already moving just turns. */
  private leave(sweep: number): void {
    if (this.reduced) return this.jump();
    this.hurry = 1.5;
    for (let i = 0; i < COUNT; i++) {
      const dx = this.tx[i] - this.x[i], dy = this.ty[i] - this.y[i]; if (dx * dx + dy * dy < 9) continue;
      this.wait[i] = sweep * clamp((this.x[i] - this.stage.x) / this.stage.w, 0, 1); this.vx[i] += -dy * MOTION.arc; this.vy[i] += dx * MOTION.arc;
    }
  }

  /** What waits for his answer: one yellow dot of its own until then. null: nothing does, and the dot goes out. What waited already when the page opened makes no fuss. */
  asks(id: string | null): void {
    const known = this.known; this.known = true;
    if (id === null) {
      if (!this.waits || this.waits.gone !== null) return;
      if (this.reduced || !this.started || this.away) this.waits = null; else { this.waits.gone = 0; this.hurry = 1.5; }
      this.wake(); return;
    }
    if (this.waits?.id === id && this.waits.gone === null) return;
    this.waits = { id, gone: null };
    if (!this.started) return;
    this.aim();
    this.x[STAR] = this.tx[STAR]; this.y[STAR] = this.ty[STAR]; this.a[STAR] = this.ta[STAR]; this.s[STAR] = this.ts[STAR]; this.vx[STAR] = this.vy[STAR] = 0;
    if (known && !this.away) { this.waves.push({ x: this.x[STAR], y: this.y[STAR], t: 0 }); this.hurry = 1.5; if (!this.reduced) this.s[STAR] = 5.5; }
    this.wake();
  }

  // ---- Loop ----
  private wake(): void { if (!this.raf && this.started && !this.away && this.stamps && !document.hidden) this.raf = requestAnimationFrame(this.frame); }
  /** For a change of `working` or `reduced`. */
  go(): void { this.wake(); }
  private frame = (now: number): void => this.safely(() => this.next(now));
  private safely(draws: () => void): void { try { draws(); } catch (error) { this.leaveOff(); this.broken(error); } }
  private next(now: number): void {
    this.raf = 0; if (document.hidden || this.away) return;
    const gap = this.last ? now - this.last : 16.7, calm = this.hurry <= 0 && !this.waves.length && this.fade >= 1;
    const active = !this.reduced && this.working && !!this.picture.move, live = active || (!this.reduced && !!this.waits);
    if (calm && this.last && gap < 1000 / (live && !active ? MOTION.skyFps : MOTION.calmFps) - 4) { this.raf = requestAnimationFrame(this.frame); return; }
    this.last = now;
    const dt = Math.min(0.1, gap / 1000); this.hurry -= dt;
    if (active) this.clock += dt;
    if (live) { this.sky += dt * (active ? 1 : MOTION.skyPace); this.aim(); }
    const busy = this.move(dt); this.draw();
    if (live || busy || this.waves.length || this.waits?.gone != null || this.fade < 1) this.wake(); else this.last = 0;
  }
  private move(dt: number): boolean {
    let busy = false; const going = this.waits !== null && this.waits.gone !== null;
    for (let i = 0; i < COUNT + (this.waits ? 1 : 0); i++) {
      if (this.wait[i] > 0) { this.wait[i] -= dt; busy = true; continue; }
      const w = i === STAR ? MOTION.star : MOTION.speed, e = Math.exp(-w * dt), out = i === STAR && going; // a spring with no bounce, exact for any frame time
      let d = this.x[i] - this.tx[i], q = (this.vx[i] + w * d) * dt; this.x[i] = clamp(this.tx[i] + (d + q) * e, 3, this.W - 3); this.vx[i] = (this.vx[i] - w * q) * e;
      const dx = d; d = this.y[i] - this.ty[i]; q = (this.vy[i] + w * d) * dt; this.y[i] = clamp(this.ty[i] + (d + q) * e, 3, this.H - 3); this.vy[i] = (this.vy[i] - w * q) * e;
      const z = 1 - Math.exp(-7 * dt); this.a[i] += ((out ? 0 : this.ta[i]) - this.a[i]) * z; this.s[i] += ((out ? 0 : this.ts[i]) - this.s[i]) * (1 - Math.exp(-4 * dt));
      if (Math.abs(dx) + Math.abs(d) > 1.5 || (!out && Math.abs(this.ta[i] - this.a[i]) > 0.03)) busy = true;
    }
    if (this.waits && this.waits.gone !== null) { this.waits.gone += dt; if (this.waits.gone > MOTION.goes) { this.waits = null; busy = true; } } // one more drawing, without it
    for (const v of this.waves) v.t += dt; this.waves = this.waves.filter((v) => v.t < MOTION.waveLife);
    if (this.fade < 1) this.fade = Math.min(1, this.fade + dt / 0.24);
    return busy;
  }
  private draw(): void {
    const d = this.dpr, { pen, stamps, stats: st } = this; let drawn = 0, extra = 0;
    if (!stamps) return;
    pen.setTransform(d, 0, 0, d, 0, 0); pen.clearRect(0, 0, this.W, this.H);
    for (let i = 0; i < COUNT + (this.waits ? 1 : 0); i++) {
      let x = this.x[i], y = this.y[i], a = this.a[i], s = this.s[i], c = i === STAR ? YELLOW : INK;
      if (i < COUNT) for (const v of this.waves) { // the ring that runs out where the dot of a question has come
        const dx = x - v.x, dy = y - v.y, r = Math.hypot(dx, dy), off = Math.abs(r - v.t * MOTION.waveSpeed); if (off > 34 || !r) continue;
        const f = (1 - off / 34) * (1 - v.t / MOTION.waveLife);
        if (!this.reduced) { x += (dx / r) * 7 * f; y += (dy / r) * 7 * f; }
        if (f > 0.1) { c = YELLOW; a = Math.max(a, 0.25 + f * 0.8); s += f * 0.6; }
      }
      x = clamp(x, 2, this.W - 2); y = clamp(y, 2, this.H - 2); a = Math.min(1, a) * this.fade;
      if (i < COUNT) {
        a = Math.max(MOTION.dim, a);
        // Whatever brought it there, a dot behind words is dust.
        if (this.behindWords(y)) { c = DUST; a = MOTION.dim; s = Math.min(s, 1.75); }
        drawn++; if (a < st.faintest) st.faintest = a;
      } else extra++;
      if (!(x >= 0 && y >= 0 && x <= this.W && y <= this.H)) st.outside++;
      pen.globalAlpha = a; pen.drawImage(stamps[c], x - s / 2, y - s / 2, s, s);
    }
    st.frames++; st.min = Math.min(st.min, drawn); st.max = Math.max(st.max, drawn); st.extra = extra;
  }
  /** Counted while drawing, not assumed. pass = the picture had all its dots in every drawing since the page opened, and none was off the page. */
  check(): Counted & { pass: boolean } { const s = this.stats; return { ...s, pass: s.min === COUNT && s.max === COUNT && s.outside === 0 }; }
}
