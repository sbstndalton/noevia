// The dots behind every page of the next front end.
// Switched off, nothing of the engine or canvas is loaded: only the switch is read here.
import { Component, lazy, Suspense, useEffect, useLayoutEffect, useRef, type ReactNode } from 'react';
import { useMovingBackground } from '../lib/moving-background';
import type { TaskRow } from '../data/novie-tasks';
import type { TaskItem } from '../lib/dots/engine';
import type { SceneName } from '../lib/dots/pictures';

/** `moon`: the Diary's alone. `last`: whatever stood on the page before. */
export type SkyPicture = SceneName | 'moon' | 'last';
export interface SkyProps {
  picture: SkyPicture;
  works?: boolean;
  /** It hardly moves: she writes. */
  calm?: boolean;
  /** Open task row: resolved inside SkyBehind so pages do not import dots/steps when dots are off. */
  task?: Pick<TaskRow, 'state' | 'why' | 'step'> | null;
  tasks?: readonly TaskItem[];
  done?: readonly string[];
  known?: boolean;
  asks?: boolean;
  /** Optional target key for agent-pushed outline pictures (e.g. a task id). */
  outlineKey?: string | null;
  /** Suppress thinking pictures, agent outlines, and animation (private round, sleep hour, Stop, locked, Diary). */
  suppressed?: boolean;
}

const SkyBehind = lazy(() => import('./SkyBehind'));

const TAU = Math.PI * 2;
const clamp = (v: number, a: number, b: number) => (v < a ? a : v > b ? b : v);
const skyHFor = (w: number, h: number) => (h <= 620 ? 170 : w >= 900 ? Math.round(clamp(h * 0.48, 240, 520)) : Math.round(clamp(h * 0.39, 190, 400)));
const startHFor = (w: number, h: number) => (h <= 620 ? 118 : w >= 900 ? Math.round(clamp(h * 0.35, 190, 380)) : Math.round(clamp(h * 0.285, 140, 300)));
const silhouetteEligible = (picture: SkyPicture, asks?: boolean): boolean => (picture === 'planet' || picture === 'last') && !asks;

/** Removes any reserved still silhouette atomically (called by SkyBehind right after the real canvas draws, or on teardown). */
export function clearSkySilhouette(root?: ParentNode | null): void {
  if (typeof document === 'undefined') return;
  const host = root ? root.querySelector(':scope > [data-sky-canvas]') : document.querySelector('[data-sky-canvas]');
  host?.querySelectorAll('[data-sky-silhouette]').forEach((n) => n.remove());
}

function visibleParts(el: HTMLElement, name: string): HTMLElement[] {
  return [...el.querySelectorAll<HTMLElement>(`[data-sky-${name}]`)].filter((node) => node.getClientRects().length > 0);
}

/** Element rect with active ancestor CSS translateX/translateY removed so entrance animations (e.g. .nv-route-in translateY(6px)) never offset the sky or cause a handoff jump. */
export function staticRect(el: HTMLElement, stopAt?: HTMLElement | null): { left: number; top: number; width: number; height: number } {
  const r = el.getBoundingClientRect();
  let dx = 0;
  let dy = 0;
  let cur: HTMLElement | null = el;
  while (cur && cur !== stopAt && cur !== document.documentElement) {
    const tr = getComputedStyle(cur).transform;
    if (tr && tr !== 'none' && typeof DOMMatrixReadOnly === 'function') {
      const m = new DOMMatrixReadOnly(tr);
      dx += m.e;
      dy += m.f;
    }
    cur = cur.parentElement;
  }
  return { left: r.left - dx, top: r.top - dy, width: r.width, height: r.height };
}

/** Paints the exact t=0 neutral Saturn dot geometry (matching engine.ts + pictures.ts) still, with zero task lights and zero half sun. */
function paintPlanetSilhouette(canvas: HTMLCanvasElement, w: number, h: number, stage: { x: number; y: number; w: number; h: number }): void {
  const pen = canvas.getContext('2d');
  if (!pen || w < 1 || h < 1 || stage.h < 40 || stage.w < 1) return;
  const cs = getComputedStyle(document.documentElement);
  const ink = cs.getPropertyValue('--text').trim();
  const accent = cs.getPropertyValue('--accent').trim() || ink;
  if (!ink) return;
  const dpr = Math.min(3, window.devicePixelRatio || 1);
  const cw = Math.round(w * dpr);
  const ch = Math.round(h * dpr);
  if (canvas.width !== cw || canvas.height !== ch) {
    canvas.width = cw;
    canvas.height = ch;
    canvas.style.width = `${w}px`;
    canvas.style.height = `${h}px`;
  }
  pen.setTransform(dpr, 0, 0, dpr, 0, 0);
  pen.clearRect(0, 0, w, h);

  const R = Math.min(stage.h * 0.4, stage.w / 3.7);
  const cx = stage.x + stage.w / 2;
  const cy = stage.y + stage.h * 0.42;
  const SAT = 0.8;
  const ra = 1.28;
  const rb = 0.3456;
  const tilt = (-20 * Math.PI) / 180;
  const ct = Math.cos(-tilt);
  const st = Math.sin(-tilt);
  const cTilt = Math.cos(tilt);
  const sTilt = Math.sin(tilt);
  const se = 0.27;
  const ce = Math.sqrt(1 - se * se);
  const lean = Math.asin(se);
  const M = [ct, -st, 0] as const;
  const P = [-st * ce, -ct * ce, se] as const;
  const D = [st * se, ct * se, ce] as const;
  const L = [-0.62, -0.55, 0.56] as const;
  const LP = L[0] * P[0] + L[1] * P[1] + L[2] * P[2];
  const BLUSH = new Set([3, 6, 7, 10, 14, 15]);
  const ROWS = 20;
  const lats = Array.from({ length: ROWS }, (_, j) => lean + Math.asin(1 - (2 * j + 1) / ROWS));
  const sum = lats.reduce((n, f) => n + Math.abs(Math.cos(f)), 0);

  const dot = (u: number, v: number, dPx: number, alpha: number, useAccent: boolean) => {
    if (alpha <= 0.02) return;
    const x = clamp(cx + u * R, 3, w - 3);
    const y = clamp(cy + v * R, 3, h - 3);
    const clampedD = clamp(dPx, 0.5, 6);
    const sprPx = Math.max(1, Math.min(18, Math.round(clampedD * dpr)));
    const radCss = sprPx <= 2 ? sprPx / (2 * dpr) : Math.max(0.8, sprPx / 2 - 0.15) / dpr;
    const drawX = (Math.round(x * dpr - sprPx / 2) + sprPx / 2) / dpr;
    const drawY = (Math.round(y * dpr - sprPx / 2) + sprPx / 2) / dpr;
    pen.globalAlpha = clamp(alpha, 0.12, 1);
    pen.fillStyle = useAccent ? accent : ink;
    if (sprPx <= 2) {
      const sCss = sprPx / dpr;
      pen.fillRect(Math.round(x * dpr - sprPx / 2) / dpr, Math.round(y * dpr - sprPx / 2) / dpr, sCss, sCss);
    } else {
      pen.beginPath();
      pen.arc(drawX, drawY, radCss, 0, TAU);
      pen.fill();
    }
  };

  let sphereDots = 0;
  lats.forEach((f, j) => {
    const n = Math.max(3, Math.round((560 * Math.abs(Math.cos(f))) / sum));
    const sinF = Math.sin(f);
    const cosF = Math.cos(f);
    const blush = BLUSH.has(j);
    for (let i = 0; i < n; i++) {
      const frac = (i + (j % 2) / 2) / n;
      const th = frac < 0.9 ? (frac / 0.9 - 0.5) * Math.PI : (0.5 + (frac - 0.9) / 0.1) * Math.PI;
      const a = cosF * Math.sin(th);
      const b = cosF * Math.cos(th);
      const x = sinF * P[0] + a * M[0] + b * D[0];
      const y = sinF * P[1] + a * M[1] + b * D[1];
      const z = sinF * P[2] + b * D[2];
      const u = x * ct - y * st;
      const v = x * st + y * ct;
      const ringW = Math.hypot((u * SAT) / ra, (v * SAT) / rb);
      sphereDots += 2;
      if (z < 0.06 || (v > 0 && ringW > 0.72 && ringW < 1.12)) continue;
      const day = Math.pow(clamp((x * L[0] + y * L[1] + z * L[2]) * 1.3 + 0.12, 0, 1), 0.8);
      const d = -sinF / LP;
      let shade = 1;
      if (d > 0) {
        const rr = Math.hypot(x + d * L[0], y + d * L[1], z + d * L[2]);
        if (rr > 1.24 && rr < 1.64) shade = 0.5;
      }
      const lit = day * shade;
      if (lit < 0.2) {
        dot(x * SAT, y * SAT, 2.9, 0.16, true);
        dot(x * SAT, y * SAT, 2.9, 0.16, true);
        continue;
      }
      const a2 = 0.3 + 0.7 * lit;
      const sz = 4 + 2.3 * lit * Math.sqrt(z);
      if (blush) {
        dot(x * SAT, y * SAT, sz * 0.88, a2 * 0.45, false);
        dot(x * SAT, y * SAT, sz * 0.88, a2 * 0.7, true);
      } else {
        const pairA = 1 - Math.sqrt(1 - Math.min(0.97, a2));
        dot(x * SAT, y * SAT, sz, pairA, false);
        dot(x * SAT, y * SAT, sz, pairA, false);
      }
    }
  });

  const Q = Math.floor((1600 - sphereDots) / 6);
  const rings: readonly [number, number][] = [[0.81, 0.85], [0.89, 1], [1, 0.82]];
  rings.forEach(([m, baseA], j) => {
    for (let i = 0; i < Q; i++) {
      const th = ((i + (j % 2) / 2) / Q) * TAU;
      const rx = ra * m * Math.cos(th);
      const ry = rb * m * Math.sin(th);
      const qu = rx * cTilt - ry * sTilt;
      const qv = rx * sTilt + ry * cTilt;
      const sn = Math.sin(th);
      if (sn < 0 && Math.hypot(qu, qv) < SAT + 0.05) continue;
      const r = (m * ra) / SAT;
      const X0 = r * (Math.cos(th) * M[0] + sn * D[0]);
      const X1 = r * (Math.cos(th) * M[1] + sn * D[1]);
      const X2 = r * sn * D[2];
      const l = X0 * L[0] + X1 * L[1] + X2 * L[2];
      const off = Math.hypot(X0 - l * L[0], X1 - l * L[1], X2 - l * L[2]);
      const singleA = baseA * (l < 0 && off < 1 ? 0.16 : 0.5 + 0.12 * sn);
      const sz = baseA === 1 ? 4.5 + sn : 3.3 + 0.6 * sn;
      dot(qu, qv, sz, singleA, true);
      dot(qu, qv, sz, singleA, true);
    }
  });
  pen.globalAlpha = 1;
}

/** Reserves exact sky room + neutral still Saturn silhouette on eligible cold-start routes until the real canvas paints. */
export function reserveSkyRoom(el: HTMLElement, picture: SkyPicture, asks: boolean): void {
  if (typeof window === 'undefined') return;
  const root = el.closest<HTMLElement>('[data-sky-ground]') ?? el;
  const whole = root.hasAttribute('data-sky-ground');
  const low = document.documentElement.hasAttribute('data-short-viewport');
  const letter = parseFloat(getComputedStyle(document.documentElement).fontSize) || 16;
  const skyH = low || letter > 20 ? 0 : skyHFor(window.innerWidth, window.innerHeight);
  const startH = low || letter > 20 ? 0 : startHFor(window.innerWidth, window.innerHeight);
  const stageEl = visibleParts(el, 'stage')[0] ?? visibleParts(el, 'cover')[0] ?? null;
  const scroll = stageEl?.closest<HTMLElement>('[data-sky-scroll]') ?? visibleParts(el, 'scroll').at(-1) ?? null;
  el.toggleAttribute('data-sky-on', startH > 0);
  el.style.setProperty('--sky-h', `${startH}px`);
  const above = stageEl && scroll ? staticRect(stageEl, root).top + scroll.scrollTop - staticRect(scroll, root).top : 0;
  el.style.setProperty('--sky-above', `${Math.max(0, Math.round(above))}px`);
  if (!whole || !silhouetteEligible(picture, asks) || startH <= 0 || skyH <= 0) {
    clearSkySilhouette(root);
    return;
  }
  if (typeof window.matchMedia === 'function' && window.matchMedia('(forced-colors: active)').matches) return;
  const existingHost = root.querySelector<HTMLDivElement>(':scope > [data-sky-canvas]');
  const liveBack = existingHost?.querySelector<HTMLCanvasElement>('canvas[data-dots="back"]');
  if (liveBack && liveBack.width > 0 && liveBack.height > 0) return;
  let host = existingHost;
  if (!host) {
    host = document.createElement('div');
    host.setAttribute('data-sky-canvas', '');
    host.setAttribute('aria-hidden', 'true');
    root.prepend(host);
  }
  host.hidden = false;
  host.removeAttribute('data-leaving');
  let sil = host.querySelector<HTMLCanvasElement>('canvas[data-sky-silhouette]');
  if (!sil) {
    sil = document.createElement('canvas');
    sil.setAttribute('data-sky-silhouette', '');
    sil.setAttribute('aria-hidden', 'true');
    host.append(sil);
  }
  const rr = root.getBoundingClientRect();
  const col = staticRect(scroll ?? stageEl ?? el, root);
  const sx = Math.round(col.left - rr.left);
  const sw = Math.round(col.width);
  const edge = Math.round(scroll ? staticRect(scroll, root).top - rr.top : Math.max(0, col.top - rr.top));
  const floor = Math.round(rr.height);
  let top = edge;
  let stageH = skyH;
  if (stageEl?.hasAttribute('data-sky-cover')) {
    const at = staticRect(stageEl, root);
    top = Math.round(at.top - rr.top);
    stageH = Math.round(at.height);
  } else if (stageEl) {
    const sr = staticRect(stageEl, root);
    top = Math.round(Math.max(0, scroll ? edge : sr.top - rr.top));
    stageH = Math.round(Math.max(0, Math.min(floor - top, skyH || sr.height)));
  }
  paintPlanetSilhouette(sil, Math.round(rr.width), floor, { x: sx, y: top, w: sw, h: stageH });
}

function SkyReserve({ picture, asks }: { picture: SkyPicture; asks?: boolean }) {
  const mark = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const el = mark.current?.parentElement;
    if (!el) return undefined;
    const sync = () => reserveSkyRoom(el, picture, !!asks);
    sync();
    if (typeof ResizeObserver === 'undefined') return undefined;
    const ro = new ResizeObserver(sync);
    const root = el.closest<HTMLElement>('[data-sky-ground]') ?? el;
    const top = root.querySelector<HTMLElement>('.top');
    const scroll = el.querySelector<HTMLElement>('[data-sky-scroll]');
    const stage = el.querySelector<HTMLElement>('[data-sky-stage]');
    ro.observe(root);
    if (el !== root) ro.observe(el);
    if (top) ro.observe(top);
    if (scroll) ro.observe(scroll);
    if (stage) ro.observe(stage);
    return () => ro.disconnect();
  }, [picture, asks]);
  return <div ref={mark} aria-hidden="true" data-sky-reserve="" />;
}

class OnlyForTheEye extends Component<{ children: ReactNode; onBroken?: () => void }, { broken: boolean }> {
  state = { broken: false };
  static getDerivedStateFromError(): { broken: boolean } { return { broken: true }; }
  componentDidCatch() { this.props.onBroken?.(); }
  render() { return this.state.broken ? null : this.props.children; }
}

export function Sky(props: SkyProps) {
  const on = useMovingBackground();
  useEffect(() => {
    if (!on || !silhouetteEligible(props.picture, props.asks)) clearSkySilhouette();
  }, [on, props.picture, props.asks]);
  useEffect(() => () => clearSkySilhouette(), []);
  if (!on) return null;
  return (
    <OnlyForTheEye onBroken={() => clearSkySilhouette()}>
      <Suspense fallback={<SkyReserve picture={props.picture} asks={props.asks} />}>
        <SkyBehind {...props} />
      </Suspense>
    </OnlyForTheEye>
  );
}
