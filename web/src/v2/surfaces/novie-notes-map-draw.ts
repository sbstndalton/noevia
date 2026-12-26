// Canvas renderer for "Her notes" map (`NovieNotesMap.tsx`).
// Exact same 12 shapes as KindMark in NovieNotes.tsx, theme tokens read dynamically,
// zero amber, true black ground on OLED, crisp ink-on-paper with zero glow on light.
import type { MapEdge, MapNode, MapTransform } from './novie-notes-map-layout';

export interface MapPalette {
  bg: string;
  surface: string;
  border: string;
  borderStrong: string;
  text: string;
  textMuted: string;
  textSubtle: string;
  accent: string;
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
  highlightIds?: ReadonlySet<string> | null;
  fontFamily?: string;
}

interface RGB { r: number; g: number; b: number }

const rgbCache = new Map<string, RGB>();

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

function rgba(color: string, alpha: number): string {
  const { r, g, b } = parseRgb(color);
  return `rgba(${Math.round(r)}, ${Math.round(g)}, ${Math.round(b)}, ${Math.max(0, Math.min(1, alpha)).toFixed(3)})`;
}

function mixHex(a: string, b: string, weightA: number): string {
  const ca = parseRgb(a);
  const cb = parseRgb(b);
  const w = Math.max(0, Math.min(1, weightA));
  const r = Math.round(ca.r * w + cb.r * (1 - w));
  const g = Math.round(ca.g * w + cb.g * (1 - w));
  const bl = Math.round(ca.b * w + cb.b * (1 - w));
  return `rgb(${r}, ${g}, ${bl})`;
}

/** Read current CSS theme tokens directly from the root element so every preset/mode carries over. */
export function readMapPalette(root: HTMLElement): MapPalette {
  const cs = getComputedStyle(root);
  const get = (name: string, fallback: string) => cs.getPropertyValue(name).trim() || fallback;
  const theme = root.getAttribute('data-theme') || 'dark';
  const isLight = theme === 'light';
  const isTrueBlack = !isLight && root.getAttribute('data-oled') === 'on';
  const bg = isTrueBlack ? '#000000' : get('--bg', isLight ? '#fff8f9' : '#2a1317');
  return {
    bg,
    surface: get('--surface', isLight ? '#fbdbe0' : '#3b1920'),
    border: get('--border', isLight ? '#e1aeb6' : '#5d2b36'),
    borderStrong: get('--border-strong', isLight ? '#9b747a' : '#956e75'),
    text: get('--text', isLight ? '#261c1e' : '#f7f2f3'),
    textMuted: get('--text-muted', isLight ? '#5b4b4d' : '#cbb8bb'),
    textSubtle: get('--text-subtle', isLight ? '#69575a' : '#b19d9f'),
    accent: get('--accent', isLight ? '#881f38' : '#df7b90'),
    isLight,
    isTrueBlack,
  };
}

/** Kind tones strictly derived from the theme's own tokens (never amber / --warning). */
export function kindTone(kind: string, p: MapPalette): string {
  switch (kind) {
    case 'project': return p.accent;
    case 'decision': return mixHex(p.accent, p.text, p.isLight ? 0.85 : 0.72);
    case 'idea': return mixHex(p.accent, p.textMuted, p.isLight ? 0.72 : 0.62);
    case 'person': return p.text;
    case 'concept': return p.text;
    case 'question': return mixHex(p.text, p.accent, 0.78);
    case 'thing': return mixHex(p.text, p.textMuted, 0.74);
    case 'preference': return p.textMuted;
    case 'system': return mixHex(p.textMuted, p.accent, 0.82);
    case 'source': return p.textMuted;
    case 'lesson': return mixHex(p.textMuted, p.textSubtle, 0.7);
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
      roundedRectPath(ctx, cx - r * 0.88, cy - r * 0.88, s * 0.88, s * 0.88, r * 0.36);
      break;
    case 'person':
      ctx.beginPath();
      ctx.arc(cx, cy, r * 0.94, 0, Math.PI * 2);
      break;
    case 'decision':
    case 'question':
      ctx.beginPath();
      ctx.moveTo(cx, cy - r * 1.06);
      ctx.lineTo(cx + r * 1.06, cy);
      ctx.lineTo(cx, cy + r * 1.06);
      ctx.lineTo(cx - r * 1.06, cy);
      ctx.closePath();
      break;
    case 'preference':
      ctx.beginPath();
      ctx.moveTo(cx, cy - r * 0.98);
      ctx.lineTo(cx + r * 1.04, cy + r * 0.82);
      ctx.lineTo(cx - r * 1.04, cy + r * 0.82);
      ctx.closePath();
      break;
    case 'lesson':
      ctx.beginPath();
      ctx.moveTo(cx - r * 1.04, cy - r * 0.78);
      ctx.lineTo(cx + r * 1.04, cy - r * 0.78);
      ctx.lineTo(cx, cy + r * 0.98);
      ctx.closePath();
      break;
    case 'system': {
      const k = r * 1.02;
      ctx.beginPath();
      ctx.moveTo(cx - k * 0.56, cy - k * 0.9);
      ctx.lineTo(cx + k * 0.56, cy - k * 0.9);
      ctx.lineTo(cx + k * 1.02, cy);
      ctx.lineTo(cx + k * 0.56, cy + k * 0.9);
      ctx.lineTo(cx - k * 0.56, cy + k * 0.9);
      ctx.lineTo(cx - k * 1.02, cy);
      ctx.closePath();
      break;
    }
    case 'concept':
      ctx.beginPath();
      ctx.arc(cx, cy, r * 0.86, 0, Math.PI * 2);
      break;
    case 'source':
      roundedRectPath(ctx, cx - r * 0.94, cy - r * 0.72, r * 1.88, r * 1.44, r * 0.24);
      break;
    case 'idea': {
      const outer = r * 1.1;
      const inner = r * 0.48;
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
      ctx.rect(cx - r * 0.78, cy - r * 0.78, r * 1.56, r * 1.56);
      break;
    default:
      ctx.beginPath();
      ctx.arc(cx, cy, r * 0.68, 0, Math.PI * 2);
      break;
  }
}

function wrapTitle(ctx: CanvasRenderingContext2D, text: string, maxWidth: number): string[] {
  const words = text.trim().split(/\s+/).filter(Boolean);
  if (!words.length) return [];
  if (ctx.measureText(text).width <= maxWidth) return [text];
  const lines: string[] = [];
  let cur = '';
  for (const w of words) {
    const next = cur ? `${cur} ${w}` : w;
    if (ctx.measureText(next).width <= maxWidth || !cur) {
      cur = next;
    } else {
      lines.push(cur);
      if (lines.length === 2) break;
      cur = w;
    }
  }
  if (lines.length < 2 && cur) lines.push(cur);
  // Ellipsize last line if still overflowing.
  const lastIdx = lines.length - 1;
  let last = lines[lastIdx]!;
  if (lines.length === 2 && words.join(' ') !== lines.join(' ')) {
    while (last.length > 2 && ctx.measureText(`${last}…`).width > maxWidth) {
      last = last.slice(0, -1).trimEnd();
    }
    lines[lastIdx] = `${last}…`;
  } else if (ctx.measureText(last).width > maxWidth) {
    while (last.length > 2 && ctx.measureText(`${last}…`).width > maxWidth) {
      last = last.slice(0, -1).trimEnd();
    }
    lines[lastIdx] = `${last}…`;
  }
  return lines;
}

interface Box { x1: number; y1: number; x2: number; y2: number }

function intersects(a: Box, b: Box): boolean {
  return a.x1 < b.x2 && a.x2 > b.x1 && a.y1 < b.y2 && a.y2 > b.y1;
}

function circleHitsBox(cx: number, cy: number, r: number, b: Box): boolean {
  const nearX = Math.max(b.x1, Math.min(cx, b.x2));
  const nearY = Math.max(b.y1, Math.min(cy, b.y2));
  const dx = cx - nearX;
  const dy = cy - nearY;
  return dx * dx + dy * dy < r * r;
}

/** Draw subtle deterministic star dust on dark/true-black skies only (never on light). */
function drawStarDust(ctx: CanvasRenderingContext2D, width: number, height: number, p: MapPalette) {
  if (p.isLight) return;
  let seed = 42197;
  const next = () => {
    seed = (seed * 16807) % 2147483647;
    return seed / 2147483647;
  };
  const count = Math.min(110, Math.round((width * height) / 9200));
  for (let i = 0; i < count; i += 1) {
    const x = next() * width;
    const y = next() * height;
    const r = i % 11 === 0 ? 1.05 : i % 4 === 0 ? 0.72 : 0.48;
    const alpha = p.isTrueBlack ? 0.1 + next() * 0.18 : 0.06 + next() * 0.11;
    ctx.fillStyle = rgba(p.text, alpha);
    ctx.beginPath();
    ctx.arc(x, y, r, 0, Math.PI * 2);
    ctx.fill();
  }
}

/** Render one calm static frame onto a 2D canvas context. Zero timers, zero animation loop. */
export function drawNotesMap(ctx: CanvasRenderingContext2D, state: MapRenderState) {
  const { nodes, edges, transform: tr, width, height, palette: p } = state;
  const laid = state.laidIds ?? new Set<string>();
  const selectedId = state.selectedId ?? null;
  const highlight = state.highlightIds ?? null;
  const fontFamily = state.fontFamily || 'system-ui, -apple-system, sans-serif';
  const sparse = nodes.length <= 28;

  ctx.save();
  // 1. Solid theme ground (exact #000000 on True black, warm paper on Light).
  ctx.fillStyle = p.bg;
  ctx.fillRect(0, 0, width, height);
  drawStarDust(ctx, width, height, p);

  // Project nodes to screen space once per frame.
  const sx = new Float64Array(nodes.length);
  const sy = new Float64Array(nodes.length);
  const sr = new Float64Array(nodes.length);
  for (let i = 0; i < nodes.length; i += 1) {
    const n = nodes[i]!;
    sx[i] = n.x * tr.k + tr.x;
    sy[i] = n.y * tr.k + tr.y;
    const rawR = n.radius * Math.pow(tr.k, 0.72);
    sr[i] = Math.max(3.2, Math.min(26, rawR));
  }

  // Build adjacency for selected/laid edge emphasis.
  const focusNodes = new Set<string>();
  if (selectedId) focusNodes.add(selectedId);
  for (const id of laid) focusNodes.add(id);

  // 2. Thin link lines — clipped outside each planet so hollow shapes stay razor clean.
  const baseEdgeColor = p.isLight ? p.borderStrong : p.textMuted;
  const baseEdgeAlpha = p.isLight
    ? (sparse ? 0.34 : 0.24)
    : p.isTrueBlack
      ? (sparse ? 0.26 : 0.17)
      : (sparse ? 0.28 : 0.19);
  const edgeWidth = sparse ? 1.05 : 0.78;

  for (let i = 0; i < edges.length; i += 1) {
    const e = edges[i]!;
    const a = nodes[e.sourceIdx]!;
    const b = nodes[e.targetIdx]!;
    const x1 = sx[e.sourceIdx]!;
    const y1 = sy[e.sourceIdx]!;
    const x2 = sx[e.targetIdx]!;
    const y2 = sy[e.targetIdx]!;
    const dx = x2 - x1;
    const dy = y2 - y1;
    const dist = Math.hypot(dx, dy);
    const padA = sr[e.sourceIdx]! + (isHollowKind(a.kind) ? 3.5 : 2);
    const padB = sr[e.targetIdx]! + (isHollowKind(b.kind) ? 3.5 : 2);
    if (dist <= padA + padB + 2) continue;

    // Cull lines completely outside the viewport.
    if (
      Math.max(x1, x2) < -20 ||
      Math.min(x1, x2) > width + 20 ||
      Math.max(y1, y2) < -20 ||
      Math.min(y1, y2) > height + 20
    ) {
      continue;
    }

    const ux = dx / dist;
    const uy = dy / dist;
    const isFocus =
      (selectedId !== null && (a.id === selectedId || b.id === selectedId)) ||
      (laid.has(a.id) && laid.has(b.id));
    const isDim = highlight !== null && (!highlight.has(a.id) || !highlight.has(b.id));

    ctx.beginPath();
    ctx.moveTo(x1 + ux * padA, y1 + uy * padA);
    ctx.lineTo(x2 - ux * padB, y2 - uy * padB);
    if (isFocus && !isDim) {
      ctx.strokeStyle = rgba(p.accent, p.isLight ? 0.65 : 0.58);
      ctx.lineWidth = sparse ? 1.5 : 1.2;
    } else if (isDim) {
      ctx.strokeStyle = rgba(baseEdgeColor, baseEdgeAlpha * 0.28);
      ctx.lineWidth = edgeWidth * 0.8;
    } else {
      ctx.strokeStyle = rgba(baseEdgeColor, baseEdgeAlpha);
      ctx.lineWidth = edgeWidth;
    }
    ctx.stroke();
  }

  // 3. Planets (calm atmospheric shading on dark/true-black; crisp ink on paper with zero glow on light).
  for (let i = 0; i < nodes.length; i += 1) {
    const n = nodes[i]!;
    const cx = sx[i]!;
    const cy = sy[i]!;
    const r = sr[i]!;
    if (cx + r + 24 < 0 || cx - r - 24 > width || cy + r + 24 < 0 || cy - r - 24 > height) continue;

    const tone = kindTone(n.kind, p);
    const hollow = isHollowKind(n.kind);
    const isLaid = laid.has(n.id);
    const isSel = selectedId === n.id;
    const isDim = highlight !== null && !highlight.has(n.id);
    const baseAlpha = n.replaced ? 0.44 : 1;

    ctx.save();
    ctx.globalAlpha = isDim ? baseAlpha * 0.24 : baseAlpha;

    // Quiet soft halo on dark/true-black ONLY for hubs, selected, or laid notes (zero glow on light).
    if (!p.isLight && (isLaid || isSel || (n.degree >= 6 && r >= 10))) {
      const hr = isLaid || isSel ? r * 2.4 : r * 2.0;
      const g = ctx.createRadialGradient(cx, cy, r * 0.4, cx, cy, hr);
      const peak = isLaid || isSel ? 0.26 : 0.14;
      g.addColorStop(0, rgba(tone, peak));
      g.addColorStop(1, rgba(tone, 0));
      ctx.fillStyle = g;
      ctx.beginPath();
      ctx.arc(cx, cy, hr, 0, Math.PI * 2);
      ctx.fill();
    }

    // Quiet ring for notes laid beside his newest message (or selected).
    if (isLaid || isSel) {
      ctx.save();
      ctx.strokeStyle = isSel ? p.text : p.accent;
      ctx.lineWidth = isSel ? 1.8 : 1.4;
      ctx.beginPath();
      ctx.arc(cx, cy, r + 5.5, 0, Math.PI * 2);
      ctx.stroke();
      if (isLaid && !isSel) {
        ctx.strokeStyle = rgba(p.accent, p.isLight ? 0.34 : 0.3);
        ctx.lineWidth = 1;
        ctx.beginPath();
        ctx.arc(cx, cy, r + 9.5, 0, Math.PI * 2);
        ctx.stroke();
      }
      ctx.restore();
    }

    // Subtle dashed hairline halo around replaced notes so status reads even without color.
    if (n.replaced) {
      ctx.save();
      ctx.setLineDash([2.5, 2.5]);
      ctx.strokeStyle = rgba(p.textSubtle, p.isLight ? 0.65 : 0.55);
      ctx.lineWidth = 1;
      ctx.beginPath();
      ctx.arc(cx, cy, r + 3.2, 0, Math.PI * 2);
      ctx.stroke();
      ctx.restore();
    }

    traceKindShape(ctx, n.kind, cx, cy, r);
    if (hollow) {
      ctx.fillStyle = p.bg;
      ctx.fill();
      ctx.strokeStyle = tone;
      ctx.lineWidth = Math.max(1.8, r * 0.34);
      ctx.lineJoin = 'round';
      ctx.stroke();
    } else if (p.isLight) {
      // Crisp ink on paper — no radial highlight or glow.
      ctx.fillStyle = tone;
      ctx.fill();
      if (n.kind === 'person' || n.kind === 'thing') {
        ctx.strokeStyle = rgba(p.bg, 0.7);
        ctx.lineWidth = 0.8;
        ctx.stroke();
      }
    } else {
      // Gentle celestial top-left tone lift on dark/true-black skies.
      const grad = ctx.createRadialGradient(
        cx - r * 0.32,
        cy - r * 0.34,
        r * 0.08,
        cx,
        cy,
        r * 1.15,
      );
      grad.addColorStop(0, mixHex(p.text, tone, 0.34));
      grad.addColorStop(0.5, tone);
      grad.addColorStop(1, mixHex(tone, p.bg, 0.78));
      ctx.fillStyle = grad;
      ctx.fill();
    }

    ctx.restore();
  }

  // 4. Collision-free labels: laid & selected first, then biggest hubs, then alphabetical id.
  const order = nodes.map((n, i) => ({ n, i })).sort((a, b) => {
    const as = (a.n.id === selectedId ? 2 : 0) + (laid.has(a.n.id) ? 1 : 0);
    const bs = (b.n.id === selectedId ? 2 : 0) + (laid.has(b.n.id) ? 1 : 0);
    if (as !== bs) return bs - as;
    if (a.n.degree !== b.n.degree) return b.n.degree - a.n.degree;
    return a.n.id < b.n.id ? -1 : 1;
  });

  const fontSize = sparse ? 12 : width < 480 ? 11 : 11.5;
  const lineH = Math.round(fontSize * 1.24);
  const maxLabelW = sparse ? 132 : 114;
  const placed: Box[] = [];
  const margin = 6;
  ctx.font = `500 ${fontSize}px ${fontFamily}`;
  ctx.textAlign = 'center';
  ctx.textBaseline = 'top';
  ctx.lineJoin = 'round';

  const maxLabels = sparse ? nodes.length : width < 480 ? Math.max(14, Math.round(16 * tr.k)) : Math.max(24, Math.round(28 * tr.k));
  let drawnLabels = 0;

  for (const { n, i } of order) {
    const isPriority = n.id === selectedId || laid.has(n.id);
    if (!isPriority && drawnLabels >= maxLabels) break;
    const cx = sx[i]!;
    const cy = sy[i]!;
    const r = sr[i]!;
    if (cx < 18 || cx > width - 18 || cy < 18 || cy > height - 28) continue;

    const lines = wrapTitle(ctx, n.title, maxLabelW);
    if (!lines.length) continue;
    const tw = Math.max(...lines.map((l) => ctx.measureText(l).width));
    const th = lines.length * lineH;
    const gap = isPriority ? r + (laid.has(n.id) ? 12 : 8) : r + 5;
    const candidates: { box: Box; x: number; y: number; align: CanvasTextAlign }[] = [
      // Below (preferred)
      {
        box: { x1: cx - tw / 2 - 4, y1: cy + gap - 1, x2: cx + tw / 2 + 4, y2: cy + gap + th + 2 },
        x: cx,
        y: cy + gap,
        align: 'center',
      },
      // Above
      {
        box: { x1: cx - tw / 2 - 4, y1: cy - gap - th - 2, x2: cx + tw / 2 + 4, y2: cy - gap + 1 },
        x: cx,
        y: cy - gap - th,
        align: 'center',
      },
      // Right
      {
        box: { x1: cx + gap - 2, y1: cy - th / 2 - 2, x2: cx + gap + tw + 4, y2: cy + th / 2 + 2 },
        x: cx + gap,
        y: cy - th / 2,
        align: 'left',
      },
      // Left
      {
        box: { x1: cx - gap - tw - 4, y1: cy - th / 2 - 2, x2: cx - gap + 2, y2: cy + th / 2 + 2 },
        x: cx - gap,
        y: cy - th / 2,
        align: 'right',
      },
    ];

    let chosen: { box: Box; x: number; y: number; align: CanvasTextAlign } | null = null;
    for (const cand of candidates) {
      const { box } = cand;
      if (box.x1 < margin || box.x2 > width - margin || box.y1 < margin || box.y2 > height - margin) continue;
      if (placed.some((b) => intersects(box, b))) continue;
      let hitsPlanet = false;
      for (let j = 0; j < nodes.length; j += 1) {
        if (j === i) continue;
        if (circleHitsBox(sx[j]!, sy[j]!, sr[j]! + (laid.has(nodes[j]!.id) ? 10 : 3), box)) {
          hitsPlanet = true;
          break;
        }
      }
      if (!hitsPlanet) {
        chosen = cand;
        break;
      }
    }
    if (!chosen && isPriority) {
      // Fall back to the first in-bounds slot that doesn't collide with another label.
      chosen = candidates.find((c) => (
        c.box.x1 >= margin && c.box.x2 <= width - margin && c.box.y1 >= margin && c.box.y2 <= height - margin
        && !placed.some((b) => intersects(c.box, b))
      )) ?? candidates[0]!;
    }
    if (!chosen) continue;

    placed.push(chosen.box);
    drawnLabels += 1;
    const isDim = highlight !== null && !highlight.has(n.id);
    ctx.save();
    ctx.globalAlpha = isDim ? 0.25 : n.replaced ? 0.56 : isPriority ? 1 : 0.88;
    ctx.font = `${isPriority ? 600 : 500} ${fontSize}px ${fontFamily}`;
    ctx.textAlign = chosen.align;
    ctx.strokeStyle = p.bg;
    ctx.lineWidth = p.isLight ? 4.5 : 4;
    ctx.fillStyle = isPriority && laid.has(n.id) && !selectedId
      ? p.text
      : n.degree >= 5 || isPriority
        ? p.text
        : p.textMuted;
    lines.forEach((line, li) => {
      const ly = chosen!.y + li * lineH;
      ctx.strokeText(line, chosen!.x, ly);
      ctx.fillText(line, chosen!.x, ly);
    });
    ctx.restore();
  }

  ctx.restore();
}
