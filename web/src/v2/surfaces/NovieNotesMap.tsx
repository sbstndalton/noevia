// Lazy-loaded interactive sky map for "Her notes" (`#/agents/notes`).
// Uses d3-force (ISC) in <=8 ms slices for deterministic places, d3-zoom (ISC) for gestures,
// and one 2D canvas with zero running requestAnimationFrame at rest.
import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from 'react';
import { select } from 'd3-selection';
import { zoom, zoomIdentity, type D3ZoomEvent, type ZoomBehavior } from 'd3-zoom';
import { Maximize2, Search, X } from 'lucide-react';
import { useT, type V2Key } from '../i18n';
import {
  DEFAULT_NEIGHBOURHOOD_LIMIT,
  HUB_DEGREE_MIN,
  MAX_WHOLE_MAP_NOTES,
  NEIGHBOURHOOD_STEP,
  buildNeighbourhood,
  createSlicedLayout,
  findNearestInDirection,
  fitBoundsTransform,
  pickDefaultCenter,
  type MapEdge,
  type MapNode,
  type MapNoteInput,
  type MapTransform,
} from './novie-notes-map-layout';
import {
  clearMapDrawCaches,
  drawMapBackdrop,
  drawNotesMap,
  hitTestPlanet,
  isHollowKind,
  readMapPalette,
  type MapPalette,
} from './novie-notes-map-draw';
import './novie-notes-map.css';
import '../i18n/common';
import '../i18n/novie';

const KIND_GROUP_KEY = {
  project: 'novie.notes.kind.project',
  person: 'novie.notes.kind.person',
  decision: 'novie.notes.kind.decision',
  preference: 'novie.notes.kind.preference',
  system: 'novie.notes.kind.system',
  concept: 'novie.notes.kind.concept',
  source: 'novie.notes.kind.source',
  question: 'novie.notes.kind.question',
  idea: 'novie.notes.kind.idea',
  thing: 'novie.notes.kind.thing',
  lesson: 'novie.notes.kind.lesson',
  none: 'novie.notes.kind.none',
} satisfies Record<string, V2Key>;

type GroupKey = keyof typeof KIND_GROUP_KEY;

const KIND_ONE_KEY = {
  project: 'novie.notes.kindOne.project',
  person: 'novie.notes.kindOne.person',
  decision: 'novie.notes.kindOne.decision',
  preference: 'novie.notes.kindOne.preference',
  system: 'novie.notes.kindOne.system',
  concept: 'novie.notes.kindOne.concept',
  source: 'novie.notes.kindOne.source',
  question: 'novie.notes.kindOne.question',
  idea: 'novie.notes.kindOne.idea',
  thing: 'novie.notes.kindOne.thing',
  lesson: 'novie.notes.kindOne.lesson',
  none: 'novie.notes.kindOne.none',
} satisfies Record<GroupKey, V2Key>;

const fold = (s: string) => s.toLowerCase().replace(/\s+/g, ' ').trim();

function asGroupKey(k: string | null): GroupKey {
  if (!k) return 'none';
  return Object.prototype.hasOwnProperty.call(KIND_GROUP_KEY, k) ? (k as GroupKey) : 'none';
}

function LegendPlanet({ kind }: { kind: GroupKey }) {
  const hollow = isHollowKind(kind);
  return (
    <span className="nn-legend-ball" data-kind={kind} aria-hidden="true">
      <svg width="9" height="9" viewBox="0 0 12 12">
        {kind === 'project' && <rect x="1.8" y="1.8" width="8.4" height="8.4" rx="2" fill="currentColor" />}
        {kind === 'person' && <circle cx="6" cy="6" r="3.8" fill="currentColor" />}
        {kind === 'decision' && <polygon points="6,1.2 10.8,6 6,10.8 1.2,6" fill="currentColor" />}
        {kind === 'preference' && <polygon points="6,1.8 10.6,9.8 1.4,9.8" fill="currentColor" />}
        {kind === 'system' && <polygon points="3.3,1.4 8.7,1.4 10.8,6 8.7,10.6 3.3,10.6 1.2,6" fill="currentColor" />}
        {kind === 'concept' && <circle cx="6" cy="6" r="3.6" fill="none" stroke="currentColor" strokeWidth="2.1" />}
        {kind === 'source' && <rect x="1.6" y="2.6" width="8.8" height="6.8" rx="1" fill="none" stroke="currentColor" strokeWidth="1.9" />}
        {kind === 'question' && <polygon points="6,1.4 10.6,6 6,10.6 1.4,6" fill="none" stroke="currentColor" strokeWidth="1.9" />}
        {kind === 'idea' && <polygon points="6,1 7.4,4.2 11,4.6 8.3,7 9.1,10.6 6,8.7 2.9,10.6 3.7,7 1,4.6 4.6,4.2" fill="currentColor" />}
        {kind === 'thing' && <rect x="2.4" y="2.4" width="7.2" height="7.2" fill="currentColor" />}
        {kind === 'lesson' && <polygon points="1.4,2.2 10.6,2.2 6,10.2" fill="currentColor" />}
        {kind === 'none' && <circle cx="6" cy="6" r="2.6" fill={hollow ? 'none' : 'currentColor'} />}
      </svg>
    </span>
  );
}

const SNAP_MARGIN_FRAC = 0.25; // 25% margin on each side (1.5w × 1.5h total)
const MAX_SNAPSHOT_BYTES = 28 * 1024 * 1024; // <= ~28 MB even at 3x phone pixels
const SETTLE_DELAY_MS = 120;

interface MapSnapshot {
  canvas: HTMLCanvasElement;
  tr: MapTransform;
  padX: number;
  padY: number;
  viewW: number;
  viewH: number;
  cssW: number;
  cssH: number;
  dpr: number;
  bytes: number;
  sceneKey: string;
}

function calcSnapshotMarginFrac(w: number, h: number, dpr: number): number {
  const baseBytes = w * h * dpr * dpr * 4;
  if (baseBytes <= 0) return 0;
  const maxScale = Math.sqrt(MAX_SNAPSHOT_BYTES / baseBytes);
  return Math.max(0, Math.min(SNAP_MARGIN_FRAC, (maxScale - 1) / 2));
}

function getCanvasDpr(): number {
  return typeof window !== 'undefined' ? Math.min(2, window.devicePixelRatio || 1) : 1;
}

export interface NovieNotesMapProps {
  notes: readonly MapNoteInput[];
  noteKinds: readonly string[];
  leftOut: number;
  loading: boolean;
  errorText: string | null;
  onRetry: (force?: boolean) => void;
  laidIds: readonly string[];
  query: string;
  onQueryChange: (q: string) => void;
  routeNoteId: string | null;
  onSelectNote: (id: string) => void;
  notePane: ReactNode;
  isMobile: boolean;
  resetKey: unknown;
  at: string;
  onFallbackToList: () => void;
}

export default function NovieNotesMap({
  notes,
  noteKinds,
  leftOut,
  loading,
  errorText,
  onRetry,
  laidIds,
  query,
  onQueryChange,
  routeNoteId,
  onSelectNote,
  notePane,
  isMobile,
  resetKey,
  at,
  onFallbackToList,
}: NovieNotesMapProps) {
  const t = useT();
  const stageRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const zoomRef = useRef<ZoomBehavior<HTMLCanvasElement, unknown> | null>(null);
  const transformRef = useRef<MapTransform>({ x: 0, y: 0, k: 1 });
  const nodesRef = useRef<MapNode[]>([]);
  const edgesRef = useRef<MapEdge[]>([]);
  const priorPlacesRef = useRef<Map<string, { x: number; y: number }>>(new Map());
  const layoutRafRef = useRef<number | null>(null);
  const flyRafRef = useRef<number | null>(null);
  const settleTimerRef = useRef<number | null>(null);
  const snapshotRef = useRef<MapSnapshot | null>(null);
  const layoutDoneRef = useRef<boolean>(false);
  const dragBlitsRef = useRef<number>(0);
  const fullRedrawsRef = useRef<number>(0);
  const lastRedrawMsRef = useRef<number>(0);
  const [size, setSize] = useState<{ w: number; h: number }>({ w: 0, h: 0 });
  const [palette, setPalette] = useState<MapPalette>(() => (
    typeof document !== 'undefined'
      ? readMapPalette(document.documentElement)
      : {
          bg: '', surface: '', border: '', borderStrong: '',
          text: '', textMuted: '', textSubtle: '', accent: '',
          uiFont: 'system-ui, sans-serif', titleFont: 'system-ui, sans-serif',
          isLight: false, isTrueBlack: false,
        }
  ));
  const [filterKind, setFilterKind] = useState<GroupKey | null>(null);
  const [focusedId, setFocusedId] = useState<string | null>(routeNoteId);
  const [hoverId, setHoverId] = useState<string | null>(null);
  const [neighbourhoodLimit, setNeighbourhoodLimit] = useState(DEFAULT_NEIGHBOURHOOD_LIMIT);
  const [neighbourhoodExpanded, setNeighbourhoodExpanded] = useState(false);
  const [centerId, setCenterId] = useState<string | null>(null);
  const [phoneSearchOpen, setPhoneSearchOpen] = useState(false);
  const [layoutRev, setLayoutRev] = useState(0);
  const layoutKeyRef = useRef<string>('');
  const layoutTopoRef = useRef<string>('');
  const routeNoteRef = useRef<string | null>(routeNoteId);
  routeNoteRef.current = routeNoteId;

  const reducedMotion = useMemo(() => (
    typeof window !== 'undefined' && typeof window.matchMedia === 'function'
      ? window.matchMedia('(prefers-reduced-motion: reduce)').matches
      : false
  ), []);

  const laidSet = useMemo(() => new Set(laidIds), [laidIds]);
  const needle = fold(query);

  const releaseSnapshot = useCallback(() => {
    if (settleTimerRef.current !== null) {
      window.clearTimeout(settleTimerRef.current);
      settleTimerRef.current = null;
    }
    const snap = snapshotRef.current;
    if (snap) {
      snap.canvas.width = 0;
      snap.canvas.height = 0;
      snapshotRef.current = null;
    }
    if (canvasRef.current) {
      canvasRef.current.dataset.mapSnapBytes = '0';
    }
  }, []);

  // Clear all in-memory map places, cached picture & focus on lock or account switch.
  useEffect(() => {
    priorPlacesRef.current.clear();
    nodesRef.current = [];
    edgesRef.current = [];
    layoutKeyRef.current = '';
    layoutTopoRef.current = '';
    layoutDoneRef.current = false;
    releaseSnapshot();
    clearMapDrawCaches();
    setFocusedId(null);
    setHoverId(null);
    setFilterKind(null);
    setCenterId(null);
    setNeighbourhoodLimit(DEFAULT_NEIGHBOURHOOD_LIMIT);
    setNeighbourhoodExpanded(false);
  }, [resetKey, releaseSnapshot]);

  useEffect(() => {
    if (at === 'locked') {
      priorPlacesRef.current.clear();
      nodesRef.current = [];
      edgesRef.current = [];
      layoutKeyRef.current = '';
      layoutTopoRef.current = '';
      layoutDoneRef.current = false;
      releaseSnapshot();
      clearMapDrawCaches();
      setFocusedId(null);
      setHoverId(null);
      setFilterKind(null);
      setCenterId(null);
      setNeighbourhoodLimit(DEFAULT_NEIGHBOURHOOD_LIMIT);
      setNeighbourhoodExpanded(false);
    }
  }, [at, releaseSnapshot]);

  // Free snapshot backing buffer and draw caches whenever the map closes/unmounts.
  useEffect(() => () => {
    releaseSnapshot();
    clearMapDrawCaches();
  }, [releaseSnapshot]);

  // Keep focused node synced when routeNoteId changes (e.g. clicking a link inside a note).
  useEffect(() => {
    if (routeNoteId) {
      setFocusedId(routeNoteId);
      if (notes.length > MAX_WHOLE_MAP_NOTES) {
        const visible = nodesRef.current.some((n) => n.id === routeNoteId);
        if (!visible) setCenterId(routeNoteId);
      }
    }
  }, [routeNoteId, notes.length]);

  // Choose initial centre for >150-note neighbourhoods.
  const effectiveCenterId = useMemo(() => {
    if (notes.length <= MAX_WHOLE_MAP_NOTES) return null;
    if (centerId && notes.some((n) => n.id === centerId)) return centerId;
    if (routeNoteId && notes.some((n) => n.id === routeNoteId)) return routeNoteId;
    if (typeof performance !== 'undefined' && performance.mark) {
      performance.clearMarks('nn-map:pick-s');
      performance.clearMeasures('nn-map:pick');
      performance.mark('nn-map:pick-s');
    }
    const id = pickDefaultCenter(notes, laidSet);
    if (typeof performance !== 'undefined' && performance.measure) {
      try { performance.measure('nn-map:pick', 'nn-map:pick-s'); } catch { /* ignore */ }
    }
    return id;
  }, [notes, centerId, routeNoteId, laidSet]);

  const neighbourhood = useMemo(() => {
    if (notes.length <= MAX_WHOLE_MAP_NOTES || !effectiveCenterId) {
      return { notes: [...notes], hasMore: false, total: notes.length };
    }
    if (typeof performance !== 'undefined' && performance.mark) {
      performance.clearMarks('nn-map:nb-s');
      performance.clearMeasures('nn-map:nb');
      performance.mark('nn-map:nb-s');
    }
    const res = buildNeighbourhood(notes, effectiveCenterId, 2, neighbourhoodLimit, neighbourhoodExpanded);
    if (typeof performance !== 'undefined' && performance.measure) {
      try { performance.measure('nn-map:nb', 'nn-map:nb-s'); } catch { /* ignore */ }
    }
    return res;
  }, [notes, effectiveCenterId, neighbourhoodLimit, neighbourhoodExpanded]);

  const searchHits = useMemo(() => {
    if (!needle) return null;
    const hits = new Set<string>();
    for (const n of neighbourhood.notes) {
      if (fold(n.title).includes(needle) || (n.line && fold(n.line).includes(needle))) hits.add(n.id);
    }
    return hits;
  }, [neighbourhood.notes, needle]);

  const allKinds = useMemo<GroupKey[]>(
    () => [...noteKinds.map(asGroupKey), 'none'],
    [noteKinds],
  );

  const presentKinds = useMemo(() => {
    const present = new Set<GroupKey>();
    for (const n of neighbourhood.notes) present.add(asGroupKey(n.kind));
    return allKinds.filter((k) => present.has(k));
  }, [neighbourhood.notes, allKinds]);

  const anyLaidVisible = useMemo(
    () => neighbourhood.notes.some((n) => laidSet.has(n.id)),
    [neighbourhood.notes, laidSet],
  );

  const sceneKey = useMemo(() => (
    [
      layoutRev,
      size.w,
      size.h,
      palette.bg,
      palette.surface,
      palette.border,
      palette.borderStrong,
      palette.text,
      palette.textMuted,
      palette.textSubtle,
      palette.accent,
      palette.uiFont,
      palette.titleFont,
      palette.isLight ? 1 : 0,
      palette.isTrueBlack ? 1 : 0,
      focusedId ?? routeNoteId ?? '',
      hoverId ?? '',
      filterKind ?? '',
      searchHits ? [...searchHits].join(',') : '*',
      laidIds.join(','),
    ].join('|')
  ), [layoutRev, size.w, size.h, palette, focusedId, routeNoteId, hoverId, filterKind, searchHits, laidIds]);

  const syncDiag = useCallback((canvas: HTMLCanvasElement, snap: MapSnapshot | null) => {
    canvas.dataset.mapSnapBytes = String(snap ? snap.bytes : 0);
    canvas.dataset.mapSnapDpr = String(snap ? snap.dpr : 0);
    canvas.dataset.mapLastRedrawMs = lastRedrawMsRef.current.toFixed(1);
    canvas.dataset.mapDragBlits = String(dragBlitsRef.current);
    canvas.dataset.mapFullRedraws = String(fullRedrawsRef.current);
    const nodes = nodesRef.current;
    if (nodes.length > 0) {
      let hub = nodes[0]!;
      for (let i = 1; i < nodes.length; i += 1) {
        if (nodes[i]!.degree > hub.degree || (nodes[i]!.degree === hub.degree && nodes[i]!.id < hub.id)) {
          hub = nodes[i]!;
        }
      }
      const tr = transformRef.current;
      const compact = size.w < 500;
      const rawR = hub.radius * Math.pow(tr.k, 0.78);
      let r = Math.max(compact ? 3 : 4, Math.min((compact ? 24 : 32) * Math.max(1, tr.k * 0.75), rawR));
      if (compact && hub.degree >= HUB_DEGREE_MIN) r = Math.max(11, r);
      canvas.dataset.mapProbe = `${Math.round(hub.x * tr.k + tr.x)},${Math.round(hub.y * tr.k + tr.y)},${Math.round(r)}`;
    } else {
      delete canvas.dataset.mapProbe;
    }
  }, [size.w]);

  const ensureMainCtx = useCallback((canvas: HTMLCanvasElement, dpr: number) => {
    const ctx = canvas.getContext('2d');
    if (!ctx) {
      onFallbackToList();
      return null;
    }
    const needW = Math.round(size.w * dpr);
    const needH = Math.round(size.h * dpr);
    if (canvas.width !== needW || canvas.height !== needH) {
      canvas.width = needW;
      canvas.height = needH;
    }
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    return ctx;
  }, [size.w, size.h, onFallbackToList]);

  const blitSnapshot = useCallback((canvas: HTMLCanvasElement, ctx: CanvasRenderingContext2D, snap: MapSnapshot, tr: MapTransform) => {
    drawMapBackdrop(ctx, size.w, size.h, palette);
    const s = tr.k / snap.tr.k;
    const dx = tr.x - (snap.tr.x + snap.padX) * s;
    const dy = tr.y - (snap.tr.y + snap.padY) * s;
    const dw = snap.cssW * s;
    const dh = snap.cssH * s;
    ctx.drawImage(snap.canvas, dx, dy, dw, dh);
    syncDiag(canvas, snap);
    return { s, dx, dy, dw, dh };
  }, [size.w, size.h, palette, syncDiag]);

  const renderDirect = useCallback((tr: MapTransform) => {
    const canvas = canvasRef.current;
    if (!canvas || size.w <= 0 || size.h <= 0) return;
    const dpr = getCanvasDpr();
    const ctx = ensureMainCtx(canvas, dpr);
    if (!ctx) return;
    const t0 = performance.now();
    drawNotesMap(ctx, {
      nodes: nodesRef.current,
      edges: edgesRef.current,
      transform: tr,
      width: size.w,
      height: size.h,
      viewWidth: size.w,
      palette,
      laidIds: laidSet,
      selectedId: focusedId ?? routeNoteId,
      hoverId,
      highlightIds: searchHits,
      filterKind,
    });
    lastRedrawMsRef.current = performance.now() - t0;
    fullRedrawsRef.current += 1;
    syncDiag(canvas, snapshotRef.current);
  }, [size, palette, laidSet, focusedId, routeNoteId, hoverId, searchHits, filterKind, ensureMainCtx, syncDiag]);

  const renderFullSnapshot = useCallback((tr: MapTransform) => {
    const canvas = canvasRef.current;
    if (!canvas || size.w <= 0 || size.h <= 0) return;
    const dpr = getCanvasDpr();
    const ctx = ensureMainCtx(canvas, dpr);
    if (!ctx) return;
    const frac = calcSnapshotMarginFrac(size.w, size.h, dpr);
    const padX = Math.round(size.w * frac);
    const padY = Math.round(size.h * frac);
    const cssW = size.w + padX * 2;
    const cssH = size.h + padY * 2;
    const needW = Math.round(cssW * dpr);
    const needH = Math.round(cssH * dpr);

    let snap = snapshotRef.current;
    if (!snap) {
      const off = document.createElement('canvas');
      off.width = needW;
      off.height = needH;
      snap = {
        canvas: off, tr, padX, padY, viewW: size.w, viewH: size.h,
        cssW, cssH, dpr, bytes: needW * needH * 4, sceneKey,
      };
      snapshotRef.current = snap;
    } else if (snap.canvas.width !== needW || snap.canvas.height !== needH) {
      snap.canvas.width = needW;
      snap.canvas.height = needH;
    }

    const snapCtx = snap.canvas.getContext('2d');
    if (!snapCtx) {
      renderDirect(tr);
      return;
    }
    snapCtx.setTransform(dpr, 0, 0, dpr, 0, 0);
    const t0 = performance.now();
    drawNotesMap(snapCtx, {
      nodes: nodesRef.current,
      edges: edgesRef.current,
      transform: { x: tr.x + padX, y: tr.y + padY, k: tr.k },
      width: cssW,
      height: cssH,
      viewWidth: size.w,
      transparentBg: true,
      palette,
      laidIds: laidSet,
      selectedId: focusedId ?? routeNoteId,
      hoverId,
      highlightIds: searchHits,
      filterKind,
    });
    lastRedrawMsRef.current = performance.now() - t0;
    fullRedrawsRef.current += 1;

    snap.tr = { x: tr.x, y: tr.y, k: tr.k };
    snap.padX = padX;
    snap.padY = padY;
    snap.viewW = size.w;
    snap.viewH = size.h;
    snap.cssW = cssW;
    snap.cssH = cssH;
    snap.dpr = dpr;
    snap.bytes = needW * needH * 4;
    snap.sceneKey = sceneKey;

    blitSnapshot(canvas, ctx, snap, tr);
  }, [size, palette, laidSet, focusedId, routeNoteId, hoverId, searchHits, filterKind, sceneKey, ensureMainCtx, blitSnapshot, renderDirect]);

  const paintDirectRef = useRef<(tr: MapTransform) => void>(() => {});
  const paintSnapRef = useRef<(tr: MapTransform) => void>(() => {});
  const paintFastRef = useRef<(tr: MapTransform, allowRebuildOnEdge: boolean) => void>(() => {});
  const settleRef = useRef<() => void>(() => {});

  const paintFast = useCallback((tr: MapTransform, allowRebuildOnEdge: boolean) => {
    const canvas = canvasRef.current;
    if (!canvas || size.w <= 0 || size.h <= 0) return;
    const snap = snapshotRef.current;
    const dpr = getCanvasDpr();
    if (!snap || snap.sceneKey !== sceneKey || snap.viewW !== size.w || snap.viewH !== size.h || snap.dpr !== dpr) {
      renderFullSnapshot(tr);
      return;
    }
    const ctx = ensureMainCtx(canvas, dpr);
    if (!ctx) return;
    const s = tr.k / snap.tr.k;
    const dx = tr.x - (snap.tr.x + snap.padX) * s;
    const dy = tr.y - (snap.tr.y + snap.padY) * s;
    const dw = snap.cssW * s;
    const dh = snap.cssH * s;
    const outOfMargin = dx > 0 || dy > 0 || dx + dw < size.w || dy + dh < size.h;
    const extremeScale = s > 2.2 || s < 0.45;
    if (allowRebuildOnEdge && (outOfMargin || extremeScale)) {
      renderFullSnapshot(tr);
      return;
    }
    dragBlitsRef.current += 1;
    blitSnapshot(canvas, ctx, snap, tr);
  }, [size.w, size.h, sceneKey, ensureMainCtx, blitSnapshot, renderFullSnapshot]);

  const settleSnapshot = useCallback(() => {
    if (settleTimerRef.current !== null) {
      window.clearTimeout(settleTimerRef.current);
      settleTimerRef.current = null;
    }
    const canvas = canvasRef.current;
    if (!canvas || size.w <= 0 || size.h <= 0 || !layoutDoneRef.current) return;
    const tr = transformRef.current;
    const snap = snapshotRef.current;
    const dpr = getCanvasDpr();
    if (!snap || snap.sceneKey !== sceneKey || snap.viewW !== size.w || snap.viewH !== size.h || snap.dpr !== dpr) {
      renderFullSnapshot(tr);
      return;
    }
    // Pure pan fully inside the 1:1 DPR snapshot margin is already pixel-sharp — zero redraw, zero jump.
    const sameScale = Math.abs(tr.k - snap.tr.k) < 1e-4;
    const dx = tr.x - (snap.tr.x + snap.padX);
    const dy = tr.y - (snap.tr.y + snap.padY);
    const coversView = dx <= 0 && dy <= 0 && dx + snap.cssW >= size.w && dy + snap.cssH >= size.h;
    if (sameScale && coversView) return;
    renderFullSnapshot(tr);
  }, [size.w, size.h, sceneKey, renderFullSnapshot]);

  const paintRef = useRef<() => void>(() => {});
  const paint = useCallback(() => {
    if (!nodesRef.current.length) {
      releaseSnapshot();
      return;
    }
    if (!layoutDoneRef.current) {
      renderDirect(transformRef.current);
      return;
    }
    renderFullSnapshot(transformRef.current);
  }, [releaseSnapshot, renderDirect, renderFullSnapshot]);
  paintRef.current = paint;
  paintDirectRef.current = renderDirect;
  paintSnapRef.current = renderFullSnapshot;
  paintFastRef.current = paintFast;
  settleRef.current = settleSnapshot;

  // Keep stage size synced cleanly via ResizeObserver.
  useEffect(() => {
    const el = stageRef.current;
    if (!el) return;
    const update = () => {
      const r = el.getBoundingClientRect();
      setSize((prev) => (prev.w === Math.round(r.width) && prev.h === Math.round(r.height) ? prev : { w: Math.round(r.width), h: Math.round(r.height) }));
    };
    update();
    if (typeof ResizeObserver === 'undefined') return;
    const ro = new ResizeObserver(update);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // Re-read CSS theme tokens & fonts whenever theme, preset, true-black, custom or font changes.
  useEffect(() => {
    if (typeof document === 'undefined') return;
    const root = document.documentElement;
    const refresh = () => setPalette(readMapPalette(root));
    refresh();
    const obs = new MutationObserver(refresh);
    obs.observe(root, {
      attributes: true,
      attributeFilter: ['data-theme', 'data-preset', 'data-oled', 'data-custom', 'data-font-ui', 'data-font-display', 'style'],
    });
    return () => obs.disconnect();
  }, []);

  // Redraw sharply whenever devicePixelRatio changes (e.g. window dragged between 1x/2x monitors or browser zoom).
  useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return;
    let mql: MediaQueryList | null = null;
    const listen = () => {
      if (mql) mql.removeEventListener('change', onChange);
      mql = window.matchMedia(`(resolution: ${window.devicePixelRatio || 1}dppx)`);
      mql.addEventListener('change', onChange);
    };
    const onChange = () => {
      listen();
      paintRef.current();
    };
    listen();
    return () => {
      if (mql) mql.removeEventListener('change', onChange);
    };
  }, []);

  // Apply d3-zoom transform cleanly (instant when reducedMotion or direct drag).
  const applyTransform = useCallback((tr: MapTransform, animate = false) => {
    if (settleTimerRef.current !== null) {
      window.clearTimeout(settleTimerRef.current);
      settleTimerRef.current = null;
    }
    if (flyRafRef.current !== null) {
      cancelAnimationFrame(flyRafRef.current);
      flyRafRef.current = null;
    }
    const canvas = canvasRef.current;
    const zb = zoomRef.current;
    const setInstant = (next: MapTransform, isFinal: boolean) => {
      transformRef.current = next;
      if (canvas && zb) {
        select(canvas).property('__zoom', zoomIdentity.translate(next.x, next.y).scale(next.k));
      }
      if (isFinal) settleRef.current();
      else paintFastRef.current(next, false);
    };
    if (!animate || reducedMotion) {
      setInstant(tr, true);
      return;
    }
    const from = transformRef.current;
    const dur = 240;
    const t0 = performance.now();
    const step = (now: number) => {
      const u = Math.min(1, (now - t0) / dur);
      const e = 1 - Math.pow(1 - u, 3);
      setInstant({
        x: from.x + (tr.x - from.x) * e,
        y: from.y + (tr.y - from.y) * e,
        k: from.k + (tr.k - from.k) * e,
      }, u >= 1);
      if (u < 1) flyRafRef.current = requestAnimationFrame(step);
      else flyRafRef.current = null;
    };
    flyRafRef.current = requestAnimationFrame(step);
  }, [reducedMotion]);

  const flyToNode = useCallback((id: string) => {
    const n = nodesRef.current.find((x) => x.id === id);
    if (!n || size.w <= 0 || size.h <= 0) return;
    const k = Math.max(transformRef.current.k, 1.05);
    applyTransform({ k, x: size.w / 2 - n.x * k, y: size.h / 2 - n.y * k }, true);
  }, [applyTransform, size]);

  const wholeMap = useCallback(() => {
    if (!nodesRef.current.length || size.w <= 0 || size.h <= 0) return;
    applyTransform(fitBoundsTransform(nodesRef.current, size.w, size.h), true);
  }, [applyTransform, size]);

  // Run deterministic solar-system layout ONLY when the note set or phone/desktop mode changes.
  // Resizing (e.g. opening/closing the desktop note split pane) KEEPS every planet's place and only pans/zooms!
  useEffect(() => {
    if (size.w <= 0 || size.h <= 0) return;
    if (layoutRafRef.current !== null) {
      cancelAnimationFrame(layoutRafRef.current);
      layoutRafRef.current = null;
    }
    if (!neighbourhood.notes.length) {
      layoutKeyRef.current = '';
      layoutTopoRef.current = '';
      layoutDoneRef.current = false;
      nodesRef.current = [];
      edgesRef.current = [];
      releaseSnapshot();
      paintRef.current();
      return;
    }

    const topoKey = `${isMobile ? 'm' : 'd'}|${neighbourhood.notes.map((n) => `${n.id}:${n.links.join(',')}`).join('|')}`;
    const fullKey = `${topoKey}#${neighbourhood.notes.map((n) => `${n.title}\0${n.kind ?? ''}\0${n.line ?? ''}\0${n.replaced_by ?? ''}`).join('\n')}`;
    if (layoutTopoRef.current === topoKey && nodesRef.current.length > 0) {
      // Same graph topology (same IDs & links): update metadata in place if edited, keep every planet's place!
      if (layoutKeyRef.current !== fullKey) {
        const byId = new Map<string, MapNoteInput>();
        for (const n of neighbourhood.notes) {
          if (!byId.has(n.id)) byId.set(n.id, n);
        }
        // Replace updated node objects immutably so React memos (e.g. focusedAnnouncement) never bail out.
        nodesRef.current = nodesRef.current.map((node) => {
          const fresh = byId.get(node.id);
          if (!fresh) return node;
          const kind = fresh.kind ?? 'none';
          const replaced = Boolean(fresh.replaced_by);
          if (node.title === fresh.title && node.kind === kind && node.line === fresh.line && node.replaced === replaced) {
            return node;
          }
          return { ...node, title: fresh.title, kind, line: fresh.line, replaced };
        });
        layoutKeyRef.current = fullKey;
        setLayoutRev((r) => r + 1);
        if (layoutDoneRef.current) paintSnapRef.current(transformRef.current);
        else paintDirectRef.current(transformRef.current);
        return;
      }
      // Split pane opened or closed: keep all places identical and gently center chosen note (or fit).
      if (routeNoteRef.current) {
        const n = nodesRef.current.find((x) => x.id === routeNoteRef.current);
        if (n) {
          const k = Math.max(transformRef.current.k, 0.85);
          applyTransform({ k, x: size.w / 2 - n.x * k, y: size.h / 2 - n.y * k }, false);
          return;
        }
      }
      applyTransform(fitBoundsTransform(nodesRef.current, size.w, size.h), false);
      return;
    }

    layoutTopoRef.current = topoKey;
    layoutKeyRef.current = fullKey;
    layoutDoneRef.current = false;
    if (typeof performance !== 'undefined' && performance.mark) {
      performance.clearMarks('nn-map:layout-s');
      performance.clearMeasures('nn-map:layout');
      performance.mark('nn-map:layout-s');
    }
    const runner = createSlicedLayout(neighbourhood.notes, size.w, size.h, {
      priorPlaces: priorPlacesRef.current,
    });
    nodesRef.current = runner.nodes;
    edgesRef.current = runner.edges;
    setLayoutRev((r) => r + 1);

    const tick = () => {
      const res = runner.step(8);
      transformRef.current = res.transform;
      if (canvasRef.current && zoomRef.current) {
        select(canvasRef.current).property('__zoom', zoomIdentity.translate(res.transform.x, res.transform.y).scale(res.transform.k));
      }
      if (!res.done) {
        paintDirectRef.current(res.transform);
        layoutRafRef.current = requestAnimationFrame(tick);
      } else {
        layoutRafRef.current = null;
        layoutDoneRef.current = true;
        paintSnapRef.current(res.transform);
        if (typeof performance !== 'undefined' && performance.measure) {
          try { performance.measure('nn-map:layout', 'nn-map:layout-s'); } catch { /* ignore */ }
        }
        // Cache final places in memory so a newly added note moves others minimally.
        const nextPrior = new Map<string, { x: number; y: number }>();
        for (const n of runner.nodes) nextPrior.set(n.id, { x: n.x, y: n.y });
        priorPlacesRef.current = nextPrior;
      }
    };
    tick();

    return () => {
      if (layoutRafRef.current !== null) {
        cancelAnimationFrame(layoutRafRef.current);
        layoutRafRef.current = null;
      }
    };
  }, [neighbourhood.notes, size.w, size.h, isMobile, applyTransform]);

  // Redraw when visual state changes (no idle animation loop).
  useEffect(() => {
    paint();
  }, [palette, focusedId, routeNoteId, hoverId, searchHits, filterKind, laidSet, paint]);

  // Wire d3-zoom (drag pan, wheel, pinch, double tap/click) once per mounted canvas.
  const hasCanvas = notes.length > 0 && !(loading && !notes.length);
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || !hasCanvas) return;
    const zb = zoom<HTMLCanvasElement, unknown>()
      .scaleExtent([0.12, 4.5])
      .on('zoom', (event: D3ZoomEvent<HTMLCanvasElement, unknown>) => {
        const next = { x: event.transform.x, y: event.transform.y, k: event.transform.k };
        transformRef.current = next;
        paintFastRef.current(next, true);
        if (settleTimerRef.current !== null) window.clearTimeout(settleTimerRef.current);
        settleTimerRef.current = window.setTimeout(() => {
          settleTimerRef.current = null;
          settleRef.current();
        }, SETTLE_DELAY_MS);
      })
      .on('end', () => {
        settleRef.current();
      });
    zoomRef.current = zb;
    const sel = select(canvas);
    sel.call(zb);
    const cur = transformRef.current;
    sel.property('__zoom', zoomIdentity.translate(cur.x, cur.y).scale(cur.k));
    return () => {
      sel.on('.zoom', null);
      if (settleTimerRef.current !== null) {
        window.clearTimeout(settleTimerRef.current);
        settleTimerRef.current = null;
      }
      if (flyRafRef.current !== null) {
        cancelAnimationFrame(flyRafRef.current);
        flyRafRef.current = null;
      }
    };
  }, [hasCanvas]);

  // Fly smoothly to newly selected note when clicked inside a note view.
  useEffect(() => {
    if (routeNoteId && nodesRef.current.some((n) => n.id === routeNoteId)) {
      const n = nodesRef.current.find((x) => x.id === routeNoteId)!;
      const sx = n.x * transformRef.current.k + transformRef.current.x;
      const sy = n.y * transformRef.current.k + transformRef.current.y;
      if (sx < 40 || sx > size.w - 40 || sy < 40 || sy > size.h - 40) {
        flyToNode(routeNoteId);
      }
    }
  }, [routeNoteId, size.w, size.h, flyToNode]);

  const handleCanvasClick = useCallback((e: React.MouseEvent<HTMLCanvasElement>) => {
    const rect = e.currentTarget.getBoundingClientRect();
    const hit = hitTestPlanet(nodesRef.current, transformRef.current, e.clientX - rect.left, e.clientY - rect.top, size.w < 500);
    if (hit) {
      setFocusedId(hit.id);
      onSelectNote(hit.id);
    }
  }, [size.w, onSelectNote]);

  const handlePointerMove = useCallback((e: React.PointerEvent<HTMLCanvasElement>) => {
    if (e.pointerType !== 'mouse') return;
    const rect = e.currentTarget.getBoundingClientRect();
    const hit = hitTestPlanet(nodesRef.current, transformRef.current, e.clientX - rect.left, e.clientY - rect.top, size.w < 500);
    const nextId = hit?.id ?? null;
    setHoverId((prev) => (prev === nextId ? prev : nextId));
    e.currentTarget.style.cursor = hit ? 'pointer' : 'grab';
  }, [size.w]);

  const handleKeyDown = useCallback((e: KeyboardEvent<HTMLDivElement>) => {
    // Never hijack keys typed in or pressed on descendant controls (search input, FABs, Show more, Try again, legend).
    if (e.target !== e.currentTarget) return;
    const dir = e.key === 'ArrowLeft' ? 'left'
      : e.key === 'ArrowRight' ? 'right'
        : e.key === 'ArrowUp' ? 'up'
          : e.key === 'ArrowDown' ? 'down'
            : null;
    if (dir) {
      e.preventDefault();
      const target = findNearestInDirection(nodesRef.current, focusedId, dir);
      if (target) {
        setFocusedId(target.id);
        flyToNode(target.id);
      }
      return;
    }
    if ((e.key === 'Enter' || e.key === ' ') && focusedId) {
      e.preventDefault();
      onSelectNote(focusedId);
    }
  }, [focusedId, flyToNode, onSelectNote]);

  const focusedNode = useMemo(
    () => (focusedId ? nodesRef.current.find((n) => n.id === focusedId) ?? null : null),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [focusedId, neighbourhood.notes, layoutRev],
  );

  const focusedAnnouncement = useMemo(() => {
    if (!focusedNode) return '';
    const kind = t(KIND_ONE_KEY[asGroupKey(focusedNode.kind)]);
    const links = focusedNode.degree >= 100
      ? t('novie.notes.links.many')
      : focusedNode.degree === 0
        ? t('novie.notes.links.zero')
        : t.plural('novie.notes.links', focusedNode.degree);
    return t('novie.notes.map.selected', { title: focusedNode.title, kind, links });
  }, [focusedNode, t]);

  const isNeighbourhood = notes.length > MAX_WHOLE_MAP_NOTES;

  return (
    <div className="nn-map-layout" data-novie-notes-map="" data-has-open={routeNoteId ? '' : undefined} data-mobile-map={isMobile ? '' : undefined}>
      <div className="nn-map-pane">
        {!isMobile && (
          <>
            <div className="nn-map-top">
              <div className="nn-map-search">
                <div className="nn-search-box">
                  <Search aria-hidden className="nn-search-icon size-4" />
                  <input
                    type="search"
                    value={query}
                    onChange={(e) => onQueryChange(e.target.value)}
                    placeholder={t('novie.notes.search')}
                    aria-label={t('novie.notes.search')}
                    aria-describedby="nn-map-search-hint"
                    data-notes-search=""
                    autoComplete="off"
                  />
                  {query && (
                    <button type="button" className="nn-clear" aria-label={t('novie.notes.clearSearch')} onClick={() => onQueryChange('')}>
                      <X aria-hidden className="size-4" />
                    </button>
                  )}
                </div>
              </div>
              <div className="nn-map-controls">
                <button type="button" className="nn-map-edge-btn" data-map-whole="" onClick={wholeMap}>
                  <Maximize2 aria-hidden className="size-3.5" />
                  <span>{t('novie.notes.map.whole')}</span>
                </button>
              </div>
            </div>

            <div className="nn-map-meta-bar">
              <span id="nn-map-search-hint" className="nn-map-hint-phone">{t('novie.notes.searchHint')}</span>
              <span className="nn-map-near">{t('novie.notes.map.nearMeans')}</span>
              {isNeighbourhood && (
                <span role="status" data-map-showing="">
                  {t('novie.notes.map.showing', { shown: String(neighbourhood.notes.length), total: String(neighbourhood.total) })}
                </span>
              )}
              {leftOut > 0 && (
                <span role="status" data-notes-count="" data-left-out={leftOut}>
                  {t.plural('novie.notes.leftOut', leftOut, { shown: String(notes.length) })}
                </span>
              )}
              {searchHits && (
                <span role="status" data-map-matches="">
                  {t('novie.notes.matches', { shown: String(searchHits.size), total: String(neighbourhood.notes.length) })}
                </span>
              )}
              {anyLaidVisible && (
                <span className="nn-map-laid-key" data-map-laid-key="">
                  <span className="nn-map-laid-ring" aria-hidden="true" />
                  {t('novie.notes.map.laidNewest')}
                </span>
              )}
            </div>
          </>
        )}

        {loading && !notes.length ? (
          <div className="nn-state" role="status"><p>{t('novie.notes.loading')}</p></div>
        ) : errorText && !notes.length ? (
          <div className="nn-state" data-novie-notes-state="error">
            <p role="alert">{errorText}</p>
            <button type="button" className="nn-map-edge-btn" onClick={() => onRetry(true)}>{t('common.tryAgain')}</button>
          </div>
        ) : !notes.length ? (
          leftOut === 0
            ? <div className="nn-state" data-novie-notes-state="empty"><p>{t('novie.notes.empty')}</p></div>
            : (
              <div className="nn-state" data-novie-notes-state="empty">
                {isMobile && (
                  <p role="status" data-notes-count="" data-left-out={leftOut}>
                    {t.plural('novie.notes.leftOut', leftOut, { shown: String(notes.length) })}
                  </p>
                )}
              </div>
            )
        ) : (
          <div
            ref={stageRef}
            className="nn-map-stage"
            role="region"
            aria-label={t('novie.notes.map.aria')}
            tabIndex={0}
            onKeyDown={handleKeyDown}
            data-map-stage=""
          >
            <canvas
              ref={canvasRef}
              className="nn-map-canvas"
              data-map-canvas=""
              data-map-layout-rev={layoutRev}
              onClick={handleCanvasClick}
              onPointerMove={handlePointerMove}
              onPointerLeave={() => setHoverId(null)}
            />
            {isMobile && (
              <>
                {phoneSearchOpen ? (
                  <div className="nn-map-float-search" data-map-search-overlay="">
                    <div className="nn-search-box">
                      <Search aria-hidden className="nn-search-icon size-4" />
                      <input
                        type="search"
                        value={query}
                        onChange={(e) => onQueryChange(e.target.value)}
                        placeholder={t('novie.notes.search')}
                        aria-label={t('novie.notes.search')}
                        aria-describedby="nn-map-search-hint-m"
                        data-notes-search=""
                        autoComplete="off"
                        autoFocus
                      />
                      <button
                        type="button"
                        className="nn-clear"
                        aria-label={t('novie.notes.clearSearch')}
                        onClick={() => { if (query) onQueryChange(''); else setPhoneSearchOpen(false); }}
                      >
                        <X aria-hidden className="size-4" />
                      </button>
                    </div>
                    <p id="nn-map-search-hint-m" className="nn-map-float-hint">
                      {t('novie.notes.searchHint')}
                      {searchHits && (
                        <>
                          {' · '}
                          <span role="status" data-map-matches="">
                            {t('novie.notes.matches', { shown: String(searchHits.size), total: String(neighbourhood.notes.length) })}
                          </span>
                        </>
                      )}
                    </p>
                  </div>
                ) : (
                  <div className="nn-map-float-controls">
                    <button
                      type="button"
                      className="nn-map-fab"
                      aria-label={t('novie.notes.search')}
                      data-map-search-toggle=""
                      onClick={() => setPhoneSearchOpen(true)}
                    >
                      <Search aria-hidden className="size-4" />
                    </button>
                    <button
                      type="button"
                      className="nn-map-fab"
                      aria-label={t('novie.notes.map.whole')}
                      data-map-whole=""
                      onClick={wholeMap}
                    >
                      <Maximize2 aria-hidden className="size-4" />
                    </button>
                  </div>
                )}
                {(isNeighbourhood || leftOut > 0 || anyLaidVisible) && !phoneSearchOpen && (
                  <div className="nn-map-float-meta">
                    {isNeighbourhood && (
                      <span role="status" data-map-showing="">
                        {t('novie.notes.map.showing', { shown: String(neighbourhood.notes.length), total: String(neighbourhood.total) })}
                      </span>
                    )}
                    {leftOut > 0 && (
                      <span role="status" data-notes-count="" data-left-out={leftOut}>
                        {t.plural('novie.notes.leftOut', leftOut, { shown: String(notes.length) })}
                      </span>
                    )}
                    {anyLaidVisible && (
                      <span className="nn-map-laid-key" data-map-laid-key="">
                        <span className="nn-map-laid-ring" aria-hidden="true" />
                        {t('novie.notes.map.laidNewest')}
                      </span>
                    )}
                  </div>
                )}
              </>
            )}
            {errorText && (
              <p role="alert" className="nn-inline-error nn-map-error">
                {errorText}{' '}
                <button type="button" className="nn-inline-retry" onClick={() => onRetry()}>{t('common.tryAgain')}</button>
              </p>
            )}
            {neighbourhood.hasMore && (
              <div className={isMobile ? 'nn-map-edge-actions nn-map-edge-actions-phone' : 'nn-map-edge-actions'}>
                <button
                  type="button"
                  className="nn-map-edge-btn"
                  data-map-show-more=""
                  onClick={() => {
                    setNeighbourhoodExpanded(true);
                    setNeighbourhoodLimit(neighbourhood.notes.length + NEIGHBOURHOOD_STEP);
                  }}
                >
                  {t('novie.notes.map.showMore')}
                </button>
              </div>
            )}
            {isMobile && presentKinds.length > 0 && (
              <div className="nn-map-legend nn-map-legend-overlay" role="group" aria-label={t('novie.notes.map.filterAll')} data-map-legend="">
                {presentKinds.map((kind) => (
                  <button
                    key={kind}
                    type="button"
                    className="nn-legend-btn"
                    aria-pressed={filterKind === kind}
                    data-map-kind={kind}
                    onClick={() => setFilterKind((prev) => (prev === kind ? null : kind))}
                  >
                    <LegendPlanet kind={kind} />
                    <span>{t(KIND_GROUP_KEY[kind])}</span>
                  </button>
                ))}
                <span className="nn-legend-near">{t('novie.notes.map.nearMeans')}</span>
              </div>
            )}
            <span className="sr-only" role="status" aria-live="polite" data-map-announce="">
              {focusedAnnouncement}
            </span>
          </div>
        )}

        {!isMobile && presentKinds.length > 0 && (
          <div className="nn-map-legend" role="group" aria-label={t('novie.notes.map.filterAll')} data-map-legend="">
            {presentKinds.map((kind) => (
              <button
                key={kind}
                type="button"
                className="nn-legend-btn"
                aria-pressed={filterKind === kind}
                data-map-kind={kind}
                onClick={() => setFilterKind((prev) => (prev === kind ? null : kind))}
              >
                <LegendPlanet kind={kind} />
                <span>{t(KIND_GROUP_KEY[kind])}</span>
              </button>
            ))}
          </div>
        )}
      </div>

      {!isMobile && routeNoteId && <aside className="nn-detail-pane">{notePane}</aside>}
    </div>
  );
}
