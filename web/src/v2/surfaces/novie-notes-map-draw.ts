// Canvas renderer for "Her notes" map (`NovieNotesMap.tsx`).
// Every note is a calm round planet lit from the upper left (matching the logo's planet).
// Light themes: flat ink ball with one crisp crescent of shade, zero glow/stars.
// Kind sign sits small ON the planet from radius >= 9 px on. Zero amber anywhere.
// Labels attach ONLY directly beside their own planet (gap <= 8 px, own planet nearest) — never over another moon.
import type { MapEdge, MapNode, MapTransform } from './novie-notes-map-layout';
import { HUB_DEGREE_MIN, clipSunTitle, getSunIds, seedFromId } from './novie-notes-map-layout';

export const MAX_LABEL_GAP = 8;

export interface MapPalette {
  bg: string;
  surface: string;
  border: string;
  borderStrong: string;
  text: string;
  textMuted: string;
  textSubtle: string;
  accent: string;
  uiFont: string;
  titleFont: string;
  isLight: boolean;
  isTrueBlack: boolean;
}

export interface MapRenderState {
  nodes: readonly MapNode[];
  edges: readonly MapEdge[];
  transform: MapTransform;
  width: number;
  height: number;
  palette: MapPalette;
  laidIds?: ReadonlySet<string>;
  selectedId?: string | null;
  hoverId?: string | null;
  highlightIds?: ReadonlySet<string> | null;
  filterKind?: string | null;
  /** Optional deterministic callback receiving every placed label for layout invariants & tests. */
  onLabelsPlaced?: (labels: LabelPlacement[]) => void;
}

export interface LabelBox { x1: number; y1: number; x2: number; y2: number }

export interface LabelPlacement {
  id: string;
  title: string;
  box: LabelBox;
  gap: number;
  nearestId: string;
  x: number;
  y: number;
  align: CanvasTextAlign;
  lines: string[];
  fontSize: number;
  weight: number;
  isHub: boolean;
  isLaid: boolean;
  isSel: boolean;
}

interface RGB { r: number; g: number; b: number }

const rgbCache = new Map<string, RGB>();
// Matches web/src/v2/assets/logo/planet/ (16.svg / 48.svg): -20 deg tilt, 0.27 axis ratio.
const LOGO_RING_TILT = (-20 * Math.PI) / 180;
const LOGO_RING_RATIO = 0.27;
const SIGN_MIN_RADIUS = 9;

/** Parse hex or rgb(...) CSS color string into RGB bytes (cached per palette token). */
function parseRgb(color: string): RGB {
  const cached = rgbCache.get(color);
  if (cached) return cached;
  const s = color.trim();
  let rgb: RGB = { r: 128, g: 128, b: 128 };
  const hex = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(s);
  if (hex) {
    const h = hex[1]!;
    if (h.length === 3) {
      rgb = {
        r: parseInt(h[0]! + h[0]!, 16),
        g: parseInt(h[1]! + h[1]!, 16),
        b: parseInt(h[2]! + h[2]!, 16),
      };
    } else {
      rgb = {
        r: parseInt(h.slice(0, 2), 16),
        g: parseInt(h.slice(2, 4), 16),
        b: parseInt(h.slice(4, 6), 16),
      };
    }
  } else {
    const m = /rgba?\(\s*([\d.]+)[,\s]+([\d.]+)[,\s]+([\d.]+)/i.exec(s);
    if (m) {
      rgb = { r: Number(m[1]), g: Number(m[2]), b: Number(m[3]) };
    }
  }
  if (rgbCache.size > 64) rgbCache.clear();
  rgbCache.set(color, rgb);
  return rgb;
}

function withAlpha(color: string, alpha: number): string {
  const { r, g, b } = parseRgb(color);
  const a = Math.max(0, Math.min(1, alpha)).toFixed(3);
  return ['rgba', '(', Math.round(r), ', ', Math.round(g), ', ', Math.round(b), ', ', a, ')'].join('');
}

function mixHex(a: string, b: string, weightA: number): string {
  const ca = parseRgb(a);
  const cb = parseRgb(b);
  const w = Math.max(0, Math.min(1, weightA));
  return [
    'rgb', '(',
    Math.round(ca.r * w + cb.r * (1 - w)), ', ',
    Math.round(ca.g * w + cb.g * (1 - w)), ', ',
    Math.round(ca.b * w + cb.b * (1 - w)), ')',
  ].join('');
}

function luminance(color: string): number {
  const { r, g, b } = parseRgb(color);
  const lin = (v: number) => {
    const c = v / 255;
    return c <= 0.03928 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
  };
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
}

/** Read current CSS theme tokens and font tokens directly from the root element (no literal hexes). */
export function readMapPalette(root: HTMLElement): MapPalette {
  const cs = getComputedStyle(root);
  const get = (name: string) => cs.getPropertyValue(name).trim();
  const theme = root.getAttribute('data-theme') || 'dark';
  const isLight = theme === 'light';
  const isTrueBlack = !isLight && root.getAttribute('data-oled') === 'on';
  const bg = get('--bg');
  const uiFont = get('--ui-font') || 'system-ui, -apple-system, sans-serif';
  const titleFont = get('--title-font') || uiFont;
  return {
    bg,
    surface: get('--surface'),
    border: get('--border'),
    borderStrong: get('--border-strong'),
    text: get('--text'),
    textMuted: get('--text-muted'),
    textSubtle: get('--text-subtle'),
    accent: get('--accent'),
    uiFont,
    titleFont,
    isLight,
    isTrueBlack,
  };
}

/** Kind tones strictly derived from the theme's own tokens (never amber / --warning). */
export function kindTone(kind: string, p: MapPalette): string {
  switch (kind) {
    case 'project': return p.accent;
    case 'decision': return mixHex(p.accent, p.text, p.isLight ? 0.85 : 0.7);
    case 'idea': return mixHex(p.accent, p.textMuted, p.isLight ? 0.72 : 0.58);
    case 'person': return p.text;
    case 'concept': return mixHex(p.text, p.textMuted, 0.86);
    case 'question': return mixHex(p.text, p.accent, 0.74);
    case 'thing': return mixHex(p.text, p.textMuted, 0.68);
    case 'preference': return p.textMuted;
    case 'system': return mixHex(p.textMuted, p.accent, 0.78);
    case 'source': return p.textMuted;
    case 'lesson': return mixHex(p.textMuted, p.textSubtle, 0.65);
    default: return p.textSubtle;
  }
}

export function isHollowKind(kind: string): boolean {
  return kind === 'concept' || kind === 'source' || kind === 'question';
}

function roundedRectPath(ctx: CanvasRenderingContext2D, x: number, y: number, w: number, h: number, rx: number) {
  const r = Math.min(rx, w / 2, h / 2);
  ctx.beginPath();
  ctx.moveTo(x + r, y);
  ctx.lineTo(x + w - r, y);
  ctx.quadraticCurveTo(x + w, y, x + w, y + r);
  ctx.lineTo(x + w, y + h - r);
  ctx.quadraticCurveTo(x + w, y + h, x + w - r, y + h);
  ctx.lineTo(x + r, y + h);
  ctx.quadraticCurveTo(x, y + h, x, y + h - r);
  ctx.lineTo(x, y + r);
  ctx.quadraticCurveTo(x, y, x + r, y);
  ctx.closePath();
}

/** Trace the exact 12 KindMark shapes from NovieNotes.tsx centered at (cx, cy) with radius r. */
export function traceKindShape(ctx: CanvasRenderingContext2D, kind: string, cx: number, cy: number, r: number) {
  const s = r * 2;
  switch (kind) {
    case 'project':
      roundedRectPath(ctx, cx - r * 0.84, cy - r * 0.84, s * 0.84, s * 0.84, r * 0.34);
      break;
    case 'person':
      ctx.beginPath();
      ctx.arc(cx, cy, r * 0.9, 0, Math.PI * 2);
      break;
    case 'decision':
    case 'question':
      ctx.beginPath();
      ctx.moveTo(cx, cy - r * 1.02);
      ctx.lineTo(cx + r * 1.02, cy);
      ctx.lineTo(cx, cy + r * 1.02);
      ctx.lineTo(cx - r * 1.02, cy);
      ctx.closePath();
      break;
    case 'preference':
      ctx.beginPath();
      ctx.moveTo(cx, cy - r * 0.92);
      ctx.lineTo(cx + r * 0.98, cy + r * 0.76);
      ctx.lineTo(cx - r * 0.98, cy + r * 0.76);
      ctx.closePath();
      break;
    case 'lesson':
      ctx.beginPath();
      ctx.moveTo(cx - r * 0.98, cy - r * 0.74);
      ctx.lineTo(cx + r * 0.98, cy - r * 0.74);
      ctx.lineTo(cx, cy + r * 0.92);
      ctx.closePath();
      break;
    case 'system': {
      const k = r * 0.98;
      ctx.beginPath();
      ctx.moveTo(cx - k * 0.56, cy - k * 0.88);
      ctx.lineTo(cx + k * 0.56, cy - k * 0.88);
      ctx.lineTo(cx + k * 1.0, cy);
      ctx.lineTo(cx + k * 0.56, cy + k * 0.88);
      ctx.lineTo(cx - k * 0.56, cy + k * 0.88);
      ctx.lineTo(cx - k * 1.0, cy);
      ctx.closePath();
      break;
    }
    case 'concept':
      ctx.beginPath();
      ctx.arc(cx, cy, r * 0.84, 0, Math.PI * 2);
      break;
    case 'source':
      roundedRectPath(ctx, cx - r * 0.9, cy - r * 0.68, r * 1.8, r * 1.36, r * 0.22);
      break;
    case 'idea': {
      const outer = r * 1.06;
      const inner = r * 0.46;
      ctx.beginPath();
      for (let i = 0; i < 10; i += 1) {
        const a = -Math.PI / 2 + (i * Math.PI) / 5;
        const rad = i % 2 === 0 ? outer : inner;
        const px = cx + Math.cos(a) * rad;
        const py = cy + Math.sin(a) * rad;
        if (i === 0) ctx.moveTo(px, py);
        else ctx.lineTo(px, py);
      }
      ctx.closePath();
      break;
    }
    case 'thing':
      ctx.beginPath();
      ctx.rect(cx - r * 0.74, cy - r * 0.74, r * 1.48, r * 1.48);
      break;
    default:
      ctx.beginPath();
      ctx.arc(cx, cy, r * 0.64, 0, Math.PI * 2);
      break;
  }
}

/** Draw the thin tilted logo ring behind or in front of the note called "Novie". */
function drawLogoRingHalf(
  ctx: CanvasRenderingContext2D,
  cx: number,
  cy: number,
  r: number,
  color: string,
  half: 'back' | 'front',
  lineWidth: number,
) {
  const rx = r * 1.62;
  const ry = rx * LOGO_RING_RATIO;
  ctx.save();
  ctx.translate(cx, cy);
  ctx.rotate(LOGO_RING_TILT);
  ctx.beginPath();
  if (half === 'back') ctx.ellipse(0, 0, rx, ry, 0, Math.PI, Math.PI * 2);
  else ctx.ellipse(0, 0, rx, ry, 0, 0, Math.PI);
  ctx.strokeStyle = color;
  ctx.lineWidth = lineWidth;
  ctx.lineCap = 'round';
  ctx.stroke();
  ctx.restore();
}

/** Draw faint deterministic dust in three sizes on dark/true-black skies only (zero on light). */
function drawStarDust(ctx: CanvasRenderingContext2D, width: number, height: number, p: MapPalette) {
  if (p.isLight) return;
  let seed = 42197;
  const next = () => {
    seed = (seed * 16807) % 2147483647;
    return seed / 2147483647;
  };
  const count = Math.min(165, Math.round((width * height) / 6200));
  for (let i = 0; i < count; i += 1) {
    const x = next() * width;
    const y = next() * height;
    const tier = i % 15 === 0 ? 2 : i % 4 === 0 ? 1 : 0;
    const r = tier === 2 ? 1.25 : tier === 1 ? 0.78 : 0.44;
    const base = p.isTrueBlack
      ? (tier === 2 ? 0.24 : tier === 1 ? 0.16 : 0.1)
      : (tier === 2 ? 0.18 : tier === 1 ? 0.11 : 0.065);
    ctx.fillStyle = withAlpha(p.text, base + next() * 0.08);
    ctx.beginPath();
    ctx.arc(x, y, r, 0, Math.PI * 2);
    ctx.fill();
  }
}

/** Draw a soft, gently curved, tapered edge sliver — wider & brighter near the hub, thinning toward its moon. */
function drawCurvedTaperedEdge(
  ctx: CanvasRenderingContext2D,
  x1: number,
  y1: number,
  x2: number,
  y2: number,
  curveOffset: number,
  wStart: number,
  wEnd: number,
  grad: CanvasGradient,
) {
  const dx = x2 - x1;
  const dy = y2 - y1;
  const len = Math.hypot(dx, dy);
  if (len < 1) return;
  const nx = -dy / len;
  const ny = dx / len;
  const mx = (x1 + x2) / 2 + nx * curveOffset;
  const my = (y1 + y2) / 2 + ny * curveOffset;
  const s = wStart / 2;
  const e = wEnd / 2;
  const m = (s + e) / 2;
  ctx.beginPath();
  ctx.moveTo(x1 + nx * s, y1 + ny * s);
  ctx.quadraticCurveTo(mx + nx * m, my + ny * m, x2 + nx * e, y2 + ny * e);
  ctx.lineTo(x2 - nx * e, y2 - ny * e);
  ctx.quadraticCurveTo(mx - nx * m, my - ny * m, x1 - nx * s, y1 - ny * s);
  ctx.closePath();
  ctx.fillStyle = grad;
  ctx.fill();
}

/** Render one calm round planet ball lit from the upper left (logo's light). */
function drawPlanetBall(
  ctx: CanvasRenderingContext2D,
  n: MapNode,
  cx: number,
  cy: number,
  r: number,
  tone: string,
  p: MapPalette,
  isLaid: boolean,
  isSel: boolean,
) {
  const isNovie = n.title.trim().toLowerCase() === 'novie';
  const ringColor = isNovie ? withAlpha(p.accent, p.isLight ? 0.72 : 0.88) : '';
  const ringWidth = Math.max(0.9, r * 0.085);

  if (isNovie) drawLogoRingHalf(ctx, cx, cy, r, ringColor, 'back', ringWidth);

  if (p.isLight) {
    // Light theme: flat ink ball with ONE thin, clear crescent of shade, zero glow.
    ctx.save();
    ctx.beginPath();
    ctx.arc(cx, cy, r, 0, Math.PI * 2);
    ctx.fillStyle = tone;
    ctx.fill();
    ctx.clip();
    ctx.beginPath();
    ctx.arc(cx - r * 0.25, cy - r * 0.25, r * 0.92, 0, Math.PI * 2);
    ctx.arc(cx, cy, r * 1.05, 0, Math.PI * 2, true);
    ctx.fillStyle = withAlpha(mixHex(p.text, p.bg, 0.9), 0.34);
    ctx.fill('evenodd');
    ctx.restore();
  } else {
    // Dark / True black: quiet soft rim glow only on large hubs, selected, or laid notes.
    if (isLaid || isSel || (n.degree >= HUB_DEGREE_MIN && r >= 13)) {
      const hr = isLaid || isSel ? r * 1.95 : r * 1.6;
      const halo = ctx.createRadialGradient(cx, cy, r * 0.7, cx, cy, hr);
      halo.addColorStop(0, withAlpha(tone, isLaid || isSel ? 0.22 : 0.1));
      halo.addColorStop(1, withAlpha(tone, 0));
      ctx.fillStyle = halo;
      ctx.beginPath();
      ctx.arc(cx, cy, hr, 0, Math.PI * 2);
      ctx.fill();
    }

    // Velvety sphere lit from upper-left (no hard bubble edge).
    ctx.save();
    ctx.beginPath();
    ctx.arc(cx, cy, r, 0, Math.PI * 2);
    const bodyGrad = ctx.createRadialGradient(cx - r * 0.36, cy - r * 0.36, r * 0.06, cx + r * 0.08, cy + r * 0.08, r * 1.18);
    bodyGrad.addColorStop(0, mixHex(p.text, tone, 0.42));
    bodyGrad.addColorStop(0.32, tone);
    bodyGrad.addColorStop(0.76, mixHex(tone, p.bg, 0.42));
    bodyGrad.addColorStop(1, mixHex(tone, p.bg, 0.18));
    ctx.fillStyle = bodyGrad;
    ctx.fill();

    const specGrad = ctx.createRadialGradient(cx - r * 0.42, cy - r * 0.44, r * 0.04, cx - r * 0.18, cy - r * 0.18, r * 0.9);
    specGrad.addColorStop(0, withAlpha(p.text, 0.22));
    specGrad.addColorStop(0.55, withAlpha(p.text, 0.06));
    specGrad.addColorStop(1, withAlpha(p.text, 0));
    ctx.clip();
    ctx.fillStyle = specGrad;
    ctx.fillRect(cx - r, cy - r, r * 2, r * 2);
    ctx.restore();
  }

  // Small kind sign ON the ball when radius >= 9 px (below that: clean ball only).
  if (r >= SIGN_MIN_RADIUS) {
    const signR = Math.max(3.6, Math.min(7.8, r * 0.39));
    const lum = luminance(tone);
    const signInk = lum > 0.42
      ? withAlpha(p.bg, p.isLight ? 0.82 : 0.88)
      : withAlpha(p.isLight ? p.bg : p.text, 0.86);
    ctx.save();
    traceKindShape(ctx, n.kind, cx, cy, signR);
    if (isHollowKind(n.kind)) {
      ctx.strokeStyle = signInk;
      ctx.lineWidth = Math.max(1.25, signR * 0.3);
      ctx.lineJoin = 'round';
      ctx.stroke();
    } else {
      ctx.fillStyle = signInk;
      ctx.fill();
    }
    ctx.restore();
  }

  if (isNovie) drawLogoRingHalf(ctx, cx, cy, r, ringColor, 'front', ringWidth);
}

function wrapTitle(ctx: CanvasRenderingContext2D, text: string, maxWidth: number): string[] {
  const words = text.trim().split(/\s+/).filter(Boolean);
  if (!words.length) return [];
  if (ctx.measureText(text).width <= maxWidth) return [text];
  const lines: string[] = [];
  let cur = '';
  for (const w of words) {
    const next = cur ? `${cur} ${w}` : w;
    if (ctx.measureText(next).width <= maxWidth || !cur) cur = next;
    else {
      lines.push(cur);
      if (lines.length === 2) break;
      cur = w;
    }
  }
  if (lines.length < 2 && cur) lines.push(cur);
  const lastIdx = lines.length - 1;
  let last = lines[lastIdx]!;
  if ((lines.length === 2 && words.join(' ') !== lines.join(' ')) || ctx.measureText(last).width > maxWidth) {
    while (last.length > 2 && ctx.measureText(`${last}…`).width > maxWidth) last = last.slice(0, -1).trimEnd();
    lines[lastIdx] = `${last}…`;
  }
  return lines;
}

function intersects(a: LabelBox, b: LabelBox): boolean {
  return a.x1 < b.x2 && a.x2 > b.x1 && a.y1 < b.y2 && a.y2 > b.y1;
}

/** Euclidean distance from a circle's outer rim to a rectangle (0 if overlapping). */
export function rimDistanceToBox(cx: number, cy: number, r: number, b: LabelBox): number {
  const nearX = Math.max(b.x1, Math.min(cx, b.x2));
  const nearY = Math.max(b.y1, Math.min(cy, b.y2));
  return Math.max(0, Math.hypot(cx - nearX, cy - nearY) - r);
}

function circleHitsBox(cx: number, cy: number, r: number, b: LabelBox): boolean {
  return rimDistanceToBox(cx, cy, r, b) <= 0;
}

/**
 * Pure label placement rule (also directly testable without a canvas context):
 * - Hubs first, then laid/selected/hovered, then others while room remains.
 * - Every drawn name touches its OWN planet within MAX_LABEL_GAP (8 px).
 * - Its OWN planet is strictly the nearest planet to the label box.
 * - Never overlaps another planet or another placed label. If no tight slot fits, do NOT draw it.
 */
export function computeLabelPlacements(
  nodes: readonly MapNode[],
  sx: Float64Array,
  sy: Float64Array,
  sr: Float64Array,
  width: number,
  height: number,
  scale: number,
  measureWidth: (text: string, fontSize: number, weight: number, isHub: boolean) => number,
  wrapText: (text: string, maxWidth: number, fontSize: number, weight: number, isHub: boolean) => string[],
  opts: {
    laidIds?: ReadonlySet<string>;
    selectedId?: string | null;
    hoverId?: string | null;
  } = {},
): LabelPlacement[] {
  const laid = opts.laidIds ?? new Set<string>();
  const selectedId = opts.selectedId ?? null;
  const hoverId = opts.hoverId ?? null;
  const sunIds = getSunIds(nodes);
  const sparse = nodes.length <= 28;
  const compact = width < 500;
  const margin = 6;

  // ALL suns are placed FIRST (before any laid/selected/moon name), then selected/hover, then laid, then others.
  const order = nodes.map((n, i) => ({ n, i })).sort((a, b) => {
    const aSun = sunIds.has(a.n.id) ? 1 : 0;
    const bSun = sunIds.has(b.n.id) ? 1 : 0;
    if (aSun !== bSun) return bSun - aSun;
    if (aSun && bSun && a.n.degree !== b.n.degree) return b.n.degree - a.n.degree;
    const aSel = a.n.id === selectedId || a.n.id === hoverId ? 1 : 0;
    const bSel = b.n.id === selectedId || b.n.id === hoverId ? 1 : 0;
    if (aSel !== bSel) return bSel - aSel;
    const aLaid = laid.has(a.n.id) ? 1 : 0;
    const bLaid = laid.has(b.n.id) ? 1 : 0;
    if (aLaid !== bLaid) return bLaid - aLaid;
    if (a.n.degree !== b.n.degree) return b.n.degree - a.n.degree;
    return a.n.id < b.n.id ? -1 : 1;
  });

  const placed: LabelPlacement[] = [];
  const maxLabels = sparse ? nodes.length : compact ? Math.max(18, Math.round(20 * scale)) : Math.max(28, Math.round(32 * scale));

  for (const { n, i } of order) {
    const isSel = n.id === selectedId || n.id === hoverId;
    const isHub = sunIds.has(n.id);
    const isLaid = laid.has(n.id);
    const isPriority = isSel || isHub || isLaid;
    if (!isPriority && placed.length >= maxLabels) break;

    const cx = sx[i]!;
    const cy = sy[i]!;
    const r = sr[i]!;
    if (cx < 10 || cx > width - 10 || cy < 10 || cy > height - 10) continue;

    const displayTitle = isHub ? clipSunTitle(n.title, compact) : n.title;
    const fontSize = isHub || isSel
      ? (sparse ? 13 : compact ? 11.5 : 13.5)
      : isLaid
        ? (compact ? 11.5 : 12)
        : (sparse ? 11.5 : compact ? 10.5 : 11);
    const lineH = Math.round(fontSize * 1.24);
    const maxLabelW = isHub ? (compact ? 176 : 200) : sparse ? 132 : 112;
    const weight = isHub || isSel || isLaid ? 600 : 500;
    const lines = isHub ? [displayTitle] : wrapText(displayTitle, maxLabelW, fontSize, weight, isHub);
    if (!lines.length) continue;
    const tw = Math.max(...lines.map((l) => measureWidth(l, fontSize, weight, isHub)));
    const th = lines.length * lineH;

    // Every candidate stays STRICTLY within MAX_LABEL_GAP (8 px) of this planet's outer rim.
    // Visual text edge touches the planet gap (2..7 px) so the name unmistakably belongs to its own planet.
    // Suns ALWAYS place their title centered below (or above if needed) — never sideways into another system.
    const gap = Math.min(MAX_LABEL_GAP - 1, isLaid ? 6 : 4);
    const off = r + gap;
    const diag = r + Math.max(2, gap - 1);
    const clampedBelowX = Math.max(margin + tw / 2, Math.min(width - margin - tw / 2, cx));
    const clampedBelowShift = Math.abs(clampedBelowX - cx) <= Math.max(12, tw * 0.42);
    const candidates: { box: LabelBox; x: number; y: number; align: CanvasTextAlign }[] = isHub ? [
      { box: { x1: cx - tw / 2, y1: cy + off, x2: cx + tw / 2, y2: cy + off + th }, x: cx, y: cy + off, align: 'center' },
      ...(clampedBelowShift ? [
        { box: { x1: clampedBelowX - tw / 2, y1: cy + off, x2: clampedBelowX + tw / 2, y2: cy + off + th }, x: clampedBelowX, y: cy + off, align: 'center' as CanvasTextAlign },
      ] : []),
      { box: { x1: cx - tw / 2, y1: cy - off - th, x2: cx + tw / 2, y2: cy - off }, x: cx, y: cy - off - th, align: 'center' },
      ...(clampedBelowShift ? [
        { box: { x1: clampedBelowX - tw / 2, y1: cy - off - th, x2: clampedBelowX + tw / 2, y2: cy - off }, x: clampedBelowX, y: cy - off - th, align: 'center' as CanvasTextAlign },
      ] : []),
    ] : [
      // Below (strongly preferred)
      { box: { x1: cx - tw / 2, y1: cy + off, x2: cx + tw / 2, y2: cy + off + th }, x: cx, y: cy + off, align: 'center' },
      // Above
      { box: { x1: cx - tw / 2, y1: cy - off - th, x2: cx + tw / 2, y2: cy - off }, x: cx, y: cy - off - th, align: 'center' },
      // Right
      { box: { x1: cx + off, y1: cy - th / 2, x2: cx + off + tw, y2: cy + th / 2 }, x: cx + off, y: cy - th / 2, align: 'left' },
      // Left
      { box: { x1: cx - off - tw, y1: cy - th / 2, x2: cx - off, y2: cy + th / 2 }, x: cx - off, y: cy - th / 2, align: 'right' },
      // Slight diagonal offsets (still touching rim <= 8 px)
      { box: { x1: cx + diag * 0.72, y1: cy + diag * 0.72, x2: cx + diag * 0.72 + tw, y2: cy + diag * 0.72 + th }, x: cx + diag * 0.72, y: cy + diag * 0.72, align: 'left' },
      { box: { x1: cx - diag * 0.72 - tw, y1: cy + diag * 0.72, x2: cx - diag * 0.72, y2: cy + diag * 0.72 + th }, x: cx - diag * 0.72, y: cy + diag * 0.72, align: 'right' },
      { box: { x1: cx + diag * 0.72, y1: cy - diag * 0.72 - th, x2: cx + diag * 0.72 + tw, y2: cy - diag * 0.72 }, x: cx + diag * 0.72, y: cy - diag * 0.72 - th, align: 'left' },
      { box: { x1: cx - diag * 0.72 - tw, y1: cy - diag * 0.72 - th, x2: cx - diag * 0.72, y2: cy - diag * 0.72 }, x: cx - diag * 0.72, y: cy - diag * 0.72 - th, align: 'right' },
    ];

    let bestFallback: { cand: (typeof candidates)[number]; ownGap: number; minOther: number } | null = null;
    for (const cand of candidates) {
      const { box } = cand;
      if (box.x1 < margin || box.x2 > width - margin || box.y1 < margin || box.y2 > height - margin) continue;
      // Verify no overlap with another label (with 3 px breathing room).
      const padded: LabelBox = { x1: box.x1 - 3, y1: box.y1 - 2, x2: box.x2 + 3, y2: box.y2 + 2 };
      if (placed.some((pl) => intersects(padded, pl.box))) continue;
      // Verify own gap <= MAX_LABEL_GAP AND own planet is strictly the nearest planet!
      const ownGap = rimDistanceToBox(cx, cy, r, box);
      if (ownGap > MAX_LABEL_GAP) continue;
      let blocked = false;
      let nearestId = n.id;
      let nearestGap = ownGap;
      let minOther = Infinity;
      for (let j = 0; j < nodes.length; j += 1) {
        if (j === i) continue;
        const otherGap = rimDistanceToBox(sx[j]!, sy[j]!, sr[j]!, box);
        if (otherGap < minOther) minOther = otherGap;
        if (otherGap <= 3) { blocked = true; }
        if (otherGap < nearestGap - 0.1) { nearestGap = otherGap; nearestId = nodes[j]!.id; }
      }
      if (isHub && (!bestFallback || (cand.align === 'center' && bestFallback.cand.align !== 'center') || (cand.align === bestFallback.cand.align && minOther > bestFallback.minOther))) {
        bestFallback = { cand, ownGap, minOther };
      }
      if (nearestId !== n.id || blocked) continue;

      placed.push({
        id: n.id,
        title: n.title,
        box,
        gap: ownGap,
        nearestId,
        x: cand.x,
        y: cand.y,
        align: cand.align,
        lines,
        fontSize,
        weight,
        isHub,
        isLaid,
        isSel,
      });
      bestFallback = null;
      break;
    }
    if (bestFallback && !placed.some((pl) => pl.id === n.id)) {
      const { cand, ownGap } = bestFallback;
      placed.push({
        id: n.id,
        title: n.title,
        box: cand.box,
        gap: ownGap,
        nearestId: n.id,
        x: cand.x,
        y: cand.y,
        align: cand.align,
        lines,
        fontSize,
        weight,
        isHub,
        isLaid,
        isSel,
      });
    }
  }
  return placed;
}

/** Hit-test a pointer coordinate against planets in screen space (largest/nearest wins). */
export function hitTestPlanet(
  nodes: readonly MapNode[],
  transform: MapTransform,
  px: number,
  py: number,
  compact = false,
): MapNode | null {
  const minDrawR = compact ? 3 : 4;
  const maxDrawR = compact ? 24 : 32;
  let best: MapNode | null = null;
  let bestDist = Infinity;
  for (const n of nodes) {
    const cx = n.x * transform.k + transform.x;
    const cy = n.y * transform.k + transform.y;
    const rawR = n.radius * Math.pow(transform.k, 0.78);
    const r = Math.max(minDrawR, Math.min(maxDrawR * Math.max(1, transform.k * 0.75), rawR));
    const hitR = Math.max(compact ? 22 : 14, r + 6);
    const d = Math.hypot(px - cx, py - cy);
    if (d <= hitR && d < bestDist) {
      bestDist = d;
      best = n;
    }
  }
  return best;
}

/** Render one calm static frame onto a 2D canvas context. Zero timers, zero animation loop. */
export function drawNotesMap(ctx: CanvasRenderingContext2D, state: MapRenderState) {
  const { nodes, edges, transform: tr, width, height, palette: p } = state;
  const laid = state.laidIds ?? new Set<string>();
  const selectedId = state.selectedId ?? null;
  const hoverId = state.hoverId ?? null;
  const highlight = state.highlightIds ?? null;
  const filterKind = state.filterKind ?? null;
  const sparse = nodes.length <= 28;
  const compact = width < 500;

  ctx.save();
  ctx.fillStyle = p.bg;
  ctx.fillRect(0, 0, width, height);
  drawStarDust(ctx, width, height, p);

  // Project nodes to screen space once per frame.
  const sx = new Float64Array(nodes.length);
  const sy = new Float64Array(nodes.length);
  const sr = new Float64Array(nodes.length);
  const minDrawR = compact ? 3 : 4;
  const maxDrawR = compact ? 24 : 32;
  for (let i = 0; i < nodes.length; i += 1) {
    const n = nodes[i]!;
    sx[i] = n.x * tr.k + tr.x;
    sy[i] = n.y * tr.k + tr.y;
    const rawR = n.radius * Math.pow(tr.k, 0.78);
    let r = Math.max(minDrawR, Math.min(maxDrawR * Math.max(1, tr.k * 0.75), rawR));
    // Guarantee hubs on phone stay >= 11 px so they always carry their kind sign.
    if (compact && n.degree >= HUB_DEGREE_MIN) r = Math.max(11, r);
    sr[i] = r;
  }

  const isHighlighted = (n: MapNode) => {
    if (highlight !== null && !highlight.has(n.id)) return false;
    if (filterKind !== null && n.kind !== filterKind) return false;
    return true;
  };
  const anyDim = highlight !== null || filterKind !== null;

  // 2. Soft slightly-curved, tapered lines with extra breathing room right at the sun (no brush).
  const edgeInk = p.isLight ? p.borderStrong : p.textMuted;
  for (let i = 0; i < edges.length; i += 1) {
    const e = edges[i]!;
    const a = nodes[e.sourceIdx]!;
    const b = nodes[e.targetIdx]!;
    const aIsHub = a.degree >= b.degree;
    const hIdx = aIsHub ? e.sourceIdx : e.targetIdx;
    const mIdx = aIsHub ? e.targetIdx : e.sourceIdx;
    const hub = aIsHub ? a : b;
    const moon = aIsHub ? b : a;

    const x1 = sx[hIdx]!;
    const y1 = sy[hIdx]!;
    const x2 = sx[mIdx]!;
    const y2 = sy[mIdx]!;
    const dx = x2 - x1;
    const dy = y2 - y1;
    const dist = Math.hypot(dx, dy);
    const padA = sr[hIdx]! + (hub.degree >= HUB_DEGREE_MIN ? 9 : 3.5);
    const padB = sr[mIdx]! + 3;
    if (dist <= padA + padB + 2) continue;

    if (
      Math.max(x1, x2) < -40 || Math.min(x1, x2) > width + 40
      || Math.max(y1, y2) < -40 || Math.min(y1, y2) > height + 40
    ) continue;

    const ux = dx / dist;
    const uy = dy / dist;
    const px1 = x1 + ux * padA;
    const py1 = y1 + uy * padA;
    const px2 = x2 - ux * padB;
    const py2 = y2 - uy * padB;

    const isChosen = selectedId !== null && (hub.id === selectedId || moon.id === selectedId);
    const isDim = anyDim && (!isHighlighted(hub) || !isHighlighted(moon));
    const seed = seedFromId(`${hub.id}:${moon.id}`);
    const sign = (seed & 1) === 0 ? 1 : -1;
    const arcMag = 0.065 + ((seed >> 4) % 5) * 0.012;
    const curveOffset = sign * Math.min(28, dist * arcMag);

    const grad = ctx.createLinearGradient(px1, py1, px2, py2);
    if (isChosen) {
      grad.addColorStop(0, withAlpha(p.text, p.isLight ? 0.50 : 0.48));
      grad.addColorStop(1, withAlpha(p.text, p.isLight ? 0.16 : 0.16));
      drawCurvedTaperedEdge(ctx, px1, py1, px2, py2, curveOffset, sparse ? 1.85 : 1.4, sparse ? 0.65 : 0.45, grad);
    } else if (isDim) {
      grad.addColorStop(0, withAlpha(edgeInk, 0.05));
      grad.addColorStop(1, withAlpha(edgeInk, 0.012));
      drawCurvedTaperedEdge(ctx, px1, py1, px2, py2, curveOffset, 0.75, 0.25, grad);
    } else {
      const hubAlpha = p.isLight
        ? (sparse ? 0.34 : 0.22)
        : p.isTrueBlack
          ? (sparse ? 0.32 : 0.20)
          : (sparse ? 0.30 : 0.19);
      const endAlpha = p.isLight ? 0.07 : 0.035;
      grad.addColorStop(0, withAlpha(edgeInk, hubAlpha));
      grad.addColorStop(0.55, withAlpha(edgeInk, hubAlpha * 0.42));
      grad.addColorStop(1, withAlpha(edgeInk, endAlpha));
      drawCurvedTaperedEdge(ctx, px1, py1, px2, py2, curveOffset, sparse ? 1.55 : 1.05, sparse ? 0.45 : 0.28, grad);
    }
  }

  // 3. Draw round planets (smaller moons first, largest suns on top).
  const paintOrder = nodes.map((_, i) => i).sort((a, b) => nodes[a]!.degree - nodes[b]!.degree);
  for (const i of paintOrder) {
    const n = nodes[i]!;
    const cx = sx[i]!;
    const cy = sy[i]!;
    const r = sr[i]!;
    if (cx + r + 32 < 0 || cx - r - 32 > width || cy + r + 32 < 0 || cy - r - 32 > height) continue;

    const tone = kindTone(n.kind, p);
    const isLaid = laid.has(n.id);
    const isSel = selectedId === n.id || hoverId === n.id;
    const isDim = anyDim && !isHighlighted(n);
    const baseAlpha = n.replaced ? 0.44 : 1;

    ctx.save();
    ctx.globalAlpha = isDim ? baseAlpha * 0.22 : baseAlpha;

    if (isLaid || isSel) {
      ctx.save();
      ctx.strokeStyle = isSel ? p.text : p.accent;
      ctx.lineWidth = isSel ? 1.8 : 1.4;
      ctx.beginPath();
      ctx.arc(cx, cy, r + 5.5, 0, Math.PI * 2);
      ctx.stroke();
      if (isLaid && !isSel) {
        ctx.strokeStyle = withAlpha(p.accent, p.isLight ? 0.32 : 0.28);
        ctx.lineWidth = 1;
        ctx.beginPath();
        ctx.arc(cx, cy, r + 9.5, 0, Math.PI * 2);
        ctx.stroke();
      }
      ctx.restore();
    }

    if (n.replaced) {
      ctx.save();
      ctx.setLineDash([2.5, 2.5]);
      ctx.strokeStyle = withAlpha(p.textSubtle, p.isLight ? 0.65 : 0.52);
      ctx.lineWidth = 0.9;
      ctx.beginPath();
      ctx.arc(cx, cy, r + 3.2, 0, Math.PI * 2);
      ctx.stroke();
      ctx.restore();
    }

    drawPlanetBall(ctx, n, cx, cy, r, tone, p, isLaid, isSel);
    ctx.restore();
  }

  // 4. Labels strictly touching their OWN planet (gap <= 8 px, own planet nearest), using app font tokens.
  const setFont = (fontSize: number, weight: number, isHub: boolean) => {
    const fam = isHub ? p.titleFont : p.uiFont;
    ctx.font = `${weight} ${fontSize}px ${fam}`;
  };
  const labels = computeLabelPlacements(
    nodes,
    sx,
    sy,
    sr,
    width,
    height,
    tr.k,
    (text, fontSize, weight, isHub) => {
      setFont(fontSize, weight, isHub);
      return ctx.measureText(text).width;
    },
    (text, maxWidth, fontSize, weight, isHub) => {
      setFont(fontSize, weight, isHub);
      return wrapTitle(ctx, text, maxWidth);
    },
    { laidIds: laid, selectedId, hoverId },
  );

  const byId = new Map(nodes.map((n) => [n.id, n]));
  ctx.textBaseline = 'top';
  ctx.lineJoin = 'round';
  for (const l of labels) {
    const n = byId.get(l.id)!;
    const isDim = anyDim && !isHighlighted(n);
    const lineH = Math.round(l.fontSize * 1.24);
    ctx.save();
    ctx.globalAlpha = isDim ? 0.2 : n.replaced ? 0.56 : l.isHub || l.isSel || l.isLaid ? 1 : 0.86;
    setFont(l.fontSize, l.weight, l.isHub);
    ctx.textAlign = l.align;
    ctx.strokeStyle = p.bg;
    ctx.lineWidth = p.isLight ? 4.5 : 4.2;
    ctx.fillStyle = l.isHub || l.isSel || l.isLaid ? p.text : p.textMuted;
    l.lines.forEach((line, li) => {
      const ly = l.y + li * lineH;
      ctx.strokeText(line, l.x, ly);
      ctx.fillText(line, l.x, ly);
    });
    ctx.restore();
  }
  state.onLabelsPlaced?.(labels);

  ctx.restore();
}

// Keep unused-helper lint happy if referenced externally.
export { circleHitsBox };
