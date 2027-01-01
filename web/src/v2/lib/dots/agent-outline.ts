// Pure TypeScript, zero DOM/React/eval: strict bounded data-only 2D outline contract for agent-pushed thinking pictures.
// Enforces outline-only dots (solid = false, fill = 0) and rejects executable/HTML/SVG/prototype-pollution payloads.
import { toPlaces } from './draw-scene';
import { clamp, sound, type Picture } from './pictures';

export const AGENT_OUTLINE_MAX_PARTS = 48;
export const AGENT_OUTLINE_MAX_POINTS = 80;
export const AGENT_OUTLINE_MAX_COORD_X = 155;
export const AGENT_OUTLINE_MAX_COORD_Y = 95;
export const AGENT_OUTLINE_MAX_RADIUS_X = 150;
export const AGENT_OUTLINE_MAX_RADIUS_Y = 90;
export const AGENT_OUTLINE_MAX_TARGET_LEN = 120;
export const AGENT_OUTLINE_MAX_TARGETS = 64;

export type AgentOutlineMove = '' | 'sway' | 'bob' | 'spin';

export interface ValidatedOutlinePart {
  p?: [number, number][];
  o?: [number, number, number] | [number, number, number, number];
  curve: boolean;
  close: boolean;
  solid: false;
  fill: 0;
  a: number;
  move: AgentOutlineMove;
  at: [number, number] | null;
}

export interface ValidatedAgentOutline {
  parts: ValidatedOutlinePart[];
}

const ALLOWED_TOP_KEYS = new Set(['parts']);
const ALLOWED_PART_KEYS = new Set(['p', 'o', 'curve', 'close', 'a', 'move', 'at', 'solid', 'fill']);
const ALLOWED_MOVES = new Set<string>(['', 'sway', 'bob', 'spin']);
const SAFE_TARGET_RE = /^[A-Za-z0-9:._-]{1,120}$/;
const UNSAFE_STRING_RE = /<|>|javascript:|vbscript:|data:|eval\s*\(|function\s*\(|alert\s*\(|\bon[a-z]+\s*=/i;

const isPlainObject = (v: unknown): v is Record<string, unknown> => {
  if (!v || typeof v !== 'object' || Array.isArray(v)) return false;
  const proto = Object.getPrototypeOf(v);
  return proto === Object.prototype || proto === null;
};

const hasForbiddenKey = (obj: Record<string, unknown>, allowed: ReadonlySet<string>): boolean => {
  const keys = Object.getOwnPropertyNames(obj);
  for (const key of keys) {
    if (key === '__proto__' || key === 'constructor' || key === 'prototype') return true;
    if (!allowed.has(key)) return true;
  }
  return Object.getOwnPropertySymbols(obj).length > 0;
};

const isFiniteNumber = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v);

const parsePoint = (raw: unknown): [number, number] | null => {
  if (!Array.isArray(raw) || raw.length !== 2) return null;
  const x = raw[0], y = raw[1];
  if (!isFiniteNumber(x) || !isFiniteNumber(y)) return null;
  return [
    clamp(x, -AGENT_OUTLINE_MAX_COORD_X, AGENT_OUTLINE_MAX_COORD_X),
    clamp(y, -AGENT_OUTLINE_MAX_COORD_Y, AGENT_OUTLINE_MAX_COORD_Y),
  ];
};

const parseOval = (raw: unknown): [number, number, number] | [number, number, number, number] | null => {
  if (!Array.isArray(raw) || (raw.length !== 3 && raw.length !== 4)) return null;
  const cx = raw[0], cy = raw[1], rx = raw[2], ry = raw.length === 4 ? raw[3] : raw[2];
  if (!isFiniteNumber(cx) || !isFiniteNumber(cy) || !isFiniteNumber(rx) || !isFiniteNumber(ry)) return null;
  const clampedRx = clamp(Math.abs(rx), 0, AGENT_OUTLINE_MAX_RADIUS_X);
  const clampedRy = clamp(Math.abs(ry), 0, AGENT_OUTLINE_MAX_RADIUS_Y);
  if (clampedRx < 0.5 && clampedRy < 0.5) return null;
  const clampedCx = clamp(cx, -AGENT_OUTLINE_MAX_COORD_X, AGENT_OUTLINE_MAX_COORD_X);
  const clampedCy = clamp(cy, -AGENT_OUTLINE_MAX_COORD_Y, AGENT_OUTLINE_MAX_COORD_Y);
  return raw.length === 4
    ? [clampedCx, clampedCy, clampedRx, clampedRy]
    : [clampedCx, clampedCy, clampedRx];
};

const isSafeMove = (raw: unknown): raw is AgentOutlineMove => {
  if (typeof raw !== 'string') return false;
  if (UNSAFE_STRING_RE.test(raw)) return false;
  return ALLOWED_MOVES.has(raw);
};

/**
 * Strictly validates an untrusted agent-pushed 2D outline payload.
 * Returns a sanitized, bounded outline with `solid: false` and `fill: 0`, or `null` if invalid/unsafe.
 */
export function validateAgentOutline(raw: unknown): ValidatedAgentOutline | null {
  if (!isPlainObject(raw)) return null;
  if (hasForbiddenKey(raw, ALLOWED_TOP_KEYS)) return null;
  if (!Object.prototype.hasOwnProperty.call(raw, 'parts')) return null;
  const rawParts = raw.parts;
  if (!Array.isArray(rawParts) || rawParts.length === 0 || rawParts.length > AGENT_OUTLINE_MAX_PARTS) return null;

  const parts: ValidatedOutlinePart[] = [];
  for (const item of rawParts) {
    if (!isPlainObject(item)) return null;
    if (hasForbiddenKey(item, ALLOWED_PART_KEYS)) return null;

    // Reject non-boolean solid or non-finite-number fill (e.g. strings/functions/objects).
    // Valid types are strictly stripped to outline-only (solid: false, fill: 0).
    if (Object.prototype.hasOwnProperty.call(item, 'solid') && item.solid !== undefined && typeof item.solid !== 'boolean') {
      return null;
    }
    if (Object.prototype.hasOwnProperty.call(item, 'fill') && item.fill !== undefined && !isFiniteNumber(item.fill)) {
      return null;
    }

    const hasP = Object.prototype.hasOwnProperty.call(item, 'p') && item.p !== undefined;
    const hasO = Object.prototype.hasOwnProperty.call(item, 'o') && item.o !== undefined;
    if (hasP === hasO) return null;

    const curveRaw = Object.prototype.hasOwnProperty.call(item, 'curve') ? item.curve : undefined;
    if (curveRaw !== undefined && typeof curveRaw !== 'boolean') return null;

    const closeRaw = Object.prototype.hasOwnProperty.call(item, 'close') ? item.close : undefined;
    if (closeRaw !== undefined && typeof closeRaw !== 'boolean') return null;

    const aRaw = Object.prototype.hasOwnProperty.call(item, 'a') ? item.a : undefined;
    if (aRaw !== undefined && !isFiniteNumber(aRaw)) return null;

    const moveRaw = Object.prototype.hasOwnProperty.call(item, 'move') ? item.move : undefined;
    if (moveRaw !== undefined && !isSafeMove(moveRaw)) return null;

    const atRaw = Object.prototype.hasOwnProperty.call(item, 'at') ? item.at : undefined;
    let at: [number, number] | null = null;
    if (atRaw !== undefined && atRaw !== null) {
      at = parsePoint(atRaw);
      if (!at) return null;
    }

    if (hasO) {
      const o = parseOval(item.o);
      if (!o) return null;
      parts.push({
        o,
        curve: false,
        close: true,
        solid: false,
        fill: 0,
        a: clamp(aRaw ?? 1, 0.25, 1),
        move: moveRaw ?? '',
        at,
      });
    } else {
      const rawP = item.p;
      if (!Array.isArray(rawP) || rawP.length < 2 || rawP.length > AGENT_OUTLINE_MAX_POINTS) return null;
      const p: [number, number][] = [];
      for (const ptRaw of rawP) {
        const pt = parsePoint(ptRaw);
        if (!pt) return null;
        p.push(pt);
      }
      parts.push({
        p,
        curve: curveRaw ?? false,
        close: closeRaw ?? false,
        solid: false,
        fill: 0,
        a: clamp(aRaw ?? 1, 0.25, 1),
        move: moveRaw ?? '',
        at,
      });
    }
  }

  return parts.length > 0 ? { parts } : null;
}

/**
 * Parses an untrusted agent-pushed 2D outline payload directly into a validated, outline-only 1,600-dot Picture.
 * Never evaluates code, never touches the DOM, and never permits solid/fill dots.
 */
export function parseAgentOutline(raw: unknown): Picture | null {
  const validated = validateAgentOutline(raw);
  if (!validated) return null;
  const pic = toPlaces(validated, { outlineOnly: true });
  return pic && sound(pic) ? pic : null;
}

/** Safe optional reader for a task/round object that may carry an `outline` field. */
export function readTaskOutline(row: unknown): Picture | null {
  if (!isPlainObject(row)) return null;
  if (!Object.prototype.hasOwnProperty.call(row, 'outline')) return null;
  return parseAgentOutline(row.outline);
}

// ── In-memory outline bus (per target key, e.g. 'novie' or a task id) ──────────────────────

const isSafeTarget = (target: unknown): target is string =>
  typeof target === 'string' &&
  target.length > 0 &&
  target.length <= AGENT_OUTLINE_MAX_TARGET_LEN &&
  target !== '__proto__' &&
  target !== 'constructor' &&
  target !== 'prototype' &&
  SAFE_TARGET_RE.test(target);

const outlines = new Map<string, Picture>();
const targetBlocks = new Map<string, Set<symbol>>();
const listeners = new Set<() => void>();

const notify = (): void => {
  for (const fn of [...listeners]) fn();
};

const storeOutline = (target: string, pic: Picture): void => {
  if (outlines.has(target)) outlines.delete(target);
  outlines.set(target, pic);
  while (outlines.size > AGENT_OUTLINE_MAX_TARGETS) {
    const oldest = outlines.keys().next().value;
    if (oldest !== undefined) outlines.delete(oldest);
    else break;
  }
  notify();
};

/** Returns true when pushes for `target` are currently suppressed (either directly or via global '*' block). */
export function isAgentOutlineBlocked(target: string): boolean {
  if (!isSafeTarget(target)) return true;
  if ((targetBlocks.get('*')?.size ?? 0) > 0) return true;
  return (targetBlocks.get(target)?.size ?? 0) > 0;
}

/**
 * Registers a ref-counted block for `target` (or `'*'` for a global privacy block covering all targets).
 * Immediately clears any stored outline for the blocked scope. Returns an idempotent release function.
 */
export function blockAgentOutline(target: string): () => void {
  if (target !== '*' && !isSafeTarget(target)) return () => {};
  const token = Symbol('outline-block');
  let set = targetBlocks.get(target);
  if (!set) {
    set = new Set();
    targetBlocks.set(target, set);
  }
  set.add(token);
  if (target === '*') clearAllAgentOutlines();
  else clearAgentOutline(target);
  return () => {
    const cur = targetBlocks.get(target);
    if (!cur) return;
    cur.delete(token);
    if (cur.size === 0) targetBlocks.delete(target);
  };
}

/** Number of targets currently stored in the bounded outline map. */
export function getAgentOutlineCount(): number {
  return outlines.size;
}

/**
 * Pushes a live 2D outline for a target key (e.g. 'novie' or a task id).
 * Passing `null` clears the target. Invalid/unsafe payloads or pushes while blocked are rejected and return `false`.
 */
export function pushAgentOutline(target: string, raw: unknown, opts?: { blocked?: boolean }): boolean {
  if (!isSafeTarget(target)) return false;
  if (opts?.blocked || isAgentOutlineBlocked(target)) {
    clearAgentOutline(target);
    return false;
  }
  if (raw === null) {
    if (outlines.delete(target)) notify();
    return true;
  }
  const pic = parseAgentOutline(raw);
  if (!pic) return false;
  storeOutline(target, pic);
  return true;
}

/**
 * Reads an optional data-only `outline` field from a task/round update via `readTaskOutline` and pushes/clears it.
 * Rejects and clears while blocked; never stores or executes non-data payloads.
 */
export function pushOutlineFromRow(target: string, row: unknown, opts?: { blocked?: boolean }): boolean {
  if (!isSafeTarget(target)) return false;
  if (opts?.blocked || isAgentOutlineBlocked(target)) {
    clearAgentOutline(target);
    return false;
  }
  if (!isPlainObject(row) || !Object.prototype.hasOwnProperty.call(row, 'outline')) return false;
  if (row.outline === null) {
    if (outlines.delete(target)) notify();
    return true;
  }
  const pic = readTaskOutline(row);
  if (!pic) return false;
  storeOutline(target, pic);
  return true;
}

export function getAgentOutline(target: string | null | undefined): Picture | null {
  if (!isSafeTarget(target) || isAgentOutlineBlocked(target)) return null;
  return outlines.get(target) ?? null;
}

export function clearAgentOutline(target: string | null | undefined): void {
  if (target === '*') {
    clearAllAgentOutlines();
    return;
  }
  if (!isSafeTarget(target)) return;
  if (outlines.delete(target)) notify();
}

export function clearAllAgentOutlines(): void {
  if (outlines.size === 0) return;
  outlines.clear();
  notify();
}

export function subscribeAgentOutline(listener: () => void): () => void {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}
