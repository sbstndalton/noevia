// Pure rules for the per-place side bar (next/side). Zero React/DOM imports so Node tests load it directly.
import { isDayId } from '../../lib/diary-model';
import type { TaskRow } from '../../data/novie-tasks';

export const SIDE_SLIM_KEY = 'noevia.v2.sideSlim';
export const SIDE_WIDTH_KEY = 'noevia.v2.sideWidth';
export const SIDE_WIDTH_DEFAULT = 252;
export const SIDE_WIDTH_MIN = 216;
export const SIDE_WIDTH_MAX = 360;
export const SIDE_SLIM_WIDTH = 72;

/** Clamp desktop sidebar width to safe drag-resize bounds (216–360 px, default 252 px). */
export function clampSideWidth(px: number): number {
  if (!Number.isFinite(px)) return SIDE_WIDTH_DEFAULT;
  return Math.round(Math.max(SIDE_WIDTH_MIN, Math.min(SIDE_WIDTH_MAX, px)));
}

export type SidePlace = 'diary' | 'chat' | 'novie' | 'tasks' | 'code' | 'settings' | 'search';
export const SIDE_PLACES: readonly SidePlace[] = ['diary', 'chat', 'novie', 'tasks', 'code', 'settings', 'search'];

/** Every data-next-line id that existed in HerMenu.tsx before next/side (used to assert 0 lost). */
export const EVERY_TODAY_LINE: readonly string[] = [
  'search', 'screen', 'made', 'place', 'our-talk', 'channels', 'earlier',
  'projects', 'spaces', 'assistants', 'model', 'make', 'opens', 'models', 'settings', 'today',
];

/** Map the current route to which place's side bar content is shown. */
export function sidePlaceOf(
  page: string | null,
  sub: readonly string[],
  app: string | null,
  _hers: boolean,
): SidePlace {
  if (!app && page === 'settings') return 'settings';
  if (!app && page === 'agents' && sub[0] === 'more' && sub[1] === 'search') return 'search';
  if (!app && page === 'diary') return 'diary';
  if (!app && (page === 'code' || (page === 'agents' && sub[0] === 'more' && sub[1] === 'code'))) return 'code';
  if (!app && page === 'agents' && sub[0] === 'our-tasks') return 'tasks';
  if (
    app === 'novie-computer'
    || app === 'novies-place'
    || (!app && page === 'agents' && (
      !sub[0]
      || sub[0] === 'channels'
      || sub[0] === 'tasks'
      || (sub[0] === 'more' && (sub[1] === 'made' || sub[1] === 'opens' || sub[1] === 'earlier' || sub[1] === 'channels'))
    ))
  ) {
    return 'novie';
  }
  return 'chat';
}

/** Case-insensitive NFC substring check for local side-bar filtering. */
export function matchesQuery(text: string, query: string, locale?: string): boolean {
  const q = query.trim().normalize('NFC').toLocaleLowerCase(locale);
  if (!q) return true;
  return text.normalize('NFC').toLocaleLowerCase(locale).includes(q);
}

/** Strict Diary guard: only valid ISO YYYY-MM-DD dates pass. Any word, title, count or text is dropped. */
export function diaryDatesOnly(candidates: readonly string[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const raw of candidates) {
    if (typeof raw !== 'string') continue;
    const d = raw.trim();
    if (!/^\d{4}-\d{2}-\d{2}$/.test(d) || !isDayId(d) || seen.has(d)) continue;
    seen.add(d);
    out.push(d);
  }
  return out.sort((a, b) => b.localeCompare(a));
}

export interface ChatDayBuckets<T> {
  pinned: T[];
  today: T[];
  yesterday: T[];
  earlier: T[];
}

/** Group non-archived chats into Pinned, Today, Yesterday, Earlier using local calendar day. */
export function groupChatsByDay<T extends { pinned?: boolean; archived?: boolean; updatedAt?: number }>(
  chats: readonly T[],
  nowMs = Date.now(),
): ChatDayBuckets<T> {
  const startOfDay = (ms: number): number => {
    const d = new Date(ms);
    d.setHours(0, 0, 0, 0);
    return d.getTime();
  };
  const todayStart = startOfDay(nowMs);
  const yesterdayStart = todayStart - 86_400_000;
  const out: ChatDayBuckets<T> = { pinned: [], today: [], yesterday: [], earlier: [] };
  for (const c of chats) {
    if (c.archived) continue;
    if (c.pinned) { out.pinned.push(c); continue; }
    const at = typeof c.updatedAt === 'number' && Number.isFinite(c.updatedAt) ? c.updatedAt : 0;
    if (at >= todayStart) out.today.push(c);
    else if (at >= yesterdayStart) out.yesterday.push(c);
    else out.earlier.push(c);
  }
  return out;
}

export type ChannelWorkType = 'code' | 'tasks' | 'chat' | 'novie' | 'general';

export const CHANNEL_WORK_ORDER: readonly ChannelWorkType[] = ['code', 'tasks', 'chat', 'novie', 'general'];

export interface ChannelLike {
  id?: string;
  name: string;
  personaPrompt?: string;
  /** Optional explicit typed channel metadata (e.g. Harness H30). */
  kind?: string;
  type?: string;
  channelType?: string;
  topic?: string;
}

export interface ChannelTypeGroup<T extends ChannelLike = ChannelLike> {
  type: ChannelWorkType;
  channels: T[];
}

const DIARY_CHANNEL_NAME_RE = /(?:^|[-_./\s:])diary(?:$|[-_./\s:])/i;
const DIARY_TAG_RE = /(?:\[diary\]|(?:^|\s)(?:type|kind)\s*:\s*diary\b)/i;
const EXPLICIT_TAG_RE = /^(?:\[(code|tasks?|chat|novie|general)\]|(?:type|kind)\s*:\s*(code|tasks?|chat|novie|general)\b)/i;

const EXPLICIT_TYPE_MAP: Record<string, ChannelWorkType> = {
  code: 'code',
  coding: 'code',
  dev: 'code',
  repo: 'code',
  engineering: 'code',
  pr: 'code',
  git: 'code',
  tasks: 'tasks',
  task: 'tasks',
  ops: 'tasks',
  infra: 'tasks',
  jobs: 'tasks',
  schedule: 'tasks',
  automation: 'tasks',
  workflow: 'tasks',
  monitor: 'tasks',
  chat: 'chat',
  discussion: 'chat',
  talk: 'chat',
  social: 'chat',
  messages: 'chat',
  thread: 'chat',
  novie: 'novie',
  her: 'novie',
  personal: 'novie',
  home: 'novie',
  companion: 'novie',
  duet: 'novie',
  general: 'general',
  misc: 'general',
  default: 'general',
};

const NAME_SEGMENT_TYPE_MAP: Record<string, ChannelWorkType> = {
  code: 'code',
  coding: 'code',
  dev: 'code',
  eng: 'code',
  repo: 'code',
  pr: 'code',
  bugs: 'code',
  build: 'code',
  ci: 'code',
  backend: 'code',
  frontend: 'code',
  ui: 'code',
  api: 'code',
  web: 'code',
  rs: 'code',
  rust: 'code',
  ts: 'code',
  task: 'tasks',
  tasks: 'tasks',
  ops: 'tasks',
  infra: 'tasks',
  deploy: 'tasks',
  alert: 'tasks',
  alerts: 'tasks',
  jobs: 'tasks',
  cron: 'tasks',
  schedule: 'tasks',
  monitor: 'tasks',
  watch: 'tasks',
  inbox: 'tasks',
  triage: 'tasks',
  todo: 'tasks',
  chat: 'chat',
  talk: 'chat',
  discuss: 'chat',
  questions: 'chat',
  ask: 'chat',
  brainstorm: 'chat',
  ideas: 'chat',
  notes: 'chat',
  random: 'chat',
  novie: 'novie',
  her: 'novie',
  home: 'novie',
  life: 'novie',
  duet: 'novie',
  screen: 'novie',
  made: 'novie',
};

/** Hard sealed-Diary wall: never surface any Diary-typed, Diary-tagged, or Diary-named channel in the side bar. */
export function isDiaryChannel(channel: ChannelLike | null | undefined): boolean {
  if (!channel || typeof channel.name !== 'string') return true;
  const name = channel.name.trim();
  if (!name) return true;
  for (const raw of [channel.channelType, channel.type, channel.kind]) {
    if (typeof raw === 'string' && raw.trim().toLowerCase() === 'diary') return true;
  }
  for (const text of [channel.topic, channel.personaPrompt]) {
    if (typeof text === 'string' && DIARY_TAG_RE.test(text.trim())) return true;
  }
  return DIARY_CHANNEL_NAME_RE.test(name);
}

/** Determine the work type of a channel from explicit metadata, name segments, or topic tag. */
export function classifyChannelType(channel: ChannelLike): ChannelWorkType {
  for (const raw of [channel.channelType, channel.type, channel.kind]) {
    if (typeof raw === 'string') {
      const hit = EXPLICIT_TYPE_MAP[raw.trim().toLowerCase()];
      if (hit) return hit;
    }
  }
  const segments = channel.name.trim().toLowerCase().split(/[-_\s./:]+/).filter(Boolean);
  for (const seg of segments) {
    const hit = NAME_SEGMENT_TYPE_MAP[seg];
    if (hit) return hit;
  }
  for (const text of [channel.topic, channel.personaPrompt]) {
    if (typeof text !== 'string') continue;
    const m = text.trim().match(EXPLICIT_TAG_RE);
    const key = (m?.[1] || m?.[2] || '').toLowerCase();
    const hit = EXPLICIT_TYPE_MAP[key];
    if (hit) return hit;
  }
  return 'general';
}

/**
 * Group channels by type of work (`code`, `tasks`, `chat`, `novie`, `general`).
 * Strictly excludes sealed Diary channels and omits empty groups (never invents fake channels).
 */
export function groupChannelsByType<T extends ChannelLike>(channels: readonly T[]): ChannelTypeGroup<T>[] {
  const buckets = new Map<ChannelWorkType, T[]>();
  for (const ch of channels) {
    if (isDiaryChannel(ch)) continue;
    const type = classifyChannelType(ch);
    const list = buckets.get(type);
    if (list) list.push(ch);
    else buckets.set(type, [ch]);
  }
  const out: ChannelTypeGroup<T>[] = [];
  for (const type of CHANNEL_WORK_ORDER) {
    const list = buckets.get(type);
    if (!list || list.length === 0) continue;
    list.sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: 'base' }));
    out.push({ type, channels: list });
  }
  return out;
}

export interface TaskCounts {
  needsYou: number;
  working: number;
  waiting: number;
  ready: number;
  done: number;
}

/**
 * True counts for Tasks side bar.
 * Returns null whenever state is unknown (locked, off, lost, unloaded, or list missing) so no number is shown.
 */
export function taskCountsOf(input: {
  locked: boolean;
  on: boolean;
  lost: boolean;
  unloaded: boolean;
  rows: readonly Pick<TaskRow, 'state'>[] | null | undefined;
}): TaskCounts | null {
  if (input.locked || !input.on || input.lost || input.unloaded || !Array.isArray(input.rows)) return null;
  const out: TaskCounts = { needsYou: 0, working: 0, waiting: 0, ready: 0, done: 0 };
  for (const r of input.rows) {
    if (r.state === 'needs_you') out.needsYou += 1;
    else if (r.state === 'working' || r.state === 'checking') out.working += 1;
    else if (r.state === 'waiting') out.waiting += 1;
    else if (r.state === 'ready') out.ready += 1;
    else if (r.state === 'done') out.done += 1;
  }
  return out;
}

// Per-place scroll memory (in memory for this tab session).
const scrollByPlace = new Map<SidePlace, number>();
export function getSideScroll(place: SidePlace): number { return scrollByPlace.get(place) ?? 0; }
export function setSideScroll(place: SidePlace, top: number): void {
  scrollByPlace.set(place, Number.isFinite(top) && top > 0 ? top : 0);
}
export function resetSideScroll(): void { scrollByPlace.clear(); }

// Remembers the last non-Settings hash so "Back" in Settings returns to the place he came from.
let lastNonSettingsHash = '#/chat';
export function rememberNonSettingsHash(hash: string): void {
  if (typeof hash !== 'string' || !hash.startsWith('#/')) return;
  if (/^#\/settings(?:[/?#]|$)/.test(hash)) return;
  lastNonSettingsHash = hash;
}
export function getSettingsBackHash(fallback = '#/chat'): string {
  return lastNonSettingsHash && !/^#\/settings(?:[/?#]|$)/.test(lastNonSettingsHash) ? lastNonSettingsHash : fallback;
}
export function resetSettingsBackHash(initial = '#/chat'): void {
  lastNonSettingsHash = initial;
}

// Pure WCAG 2.1 contrast helpers for tests and verification.
export function parseHexRgb(hex: string): [number, number, number] {
  const clean = hex.trim().replace(/^#/, '');
  const full = clean.length === 3 ? clean.split('').map((c) => c + c).join('') : clean;
  if (!/^[0-9a-f]{6}$/i.test(full)) throw new Error(`Invalid hex colour: ${hex}`);
  return [
    parseInt(full.slice(0, 2), 16),
    parseInt(full.slice(2, 4), 16),
    parseInt(full.slice(4, 6), 16),
  ];
}

export function relativeLuminance([r, g, b]: readonly [number, number, number]): number {
  const chan = (v: number): number => {
    const s = v / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * chan(r) + 0.7152 * chan(g) + 0.0722 * chan(b);
}

export function blendRgb(
  fg: readonly [number, number, number],
  bg: readonly [number, number, number],
  alpha: number,
): [number, number, number] {
  const a = Math.max(0, Math.min(1, alpha));
  return [
    Math.round(fg[0] * a + bg[0] * (1 - a)),
    Math.round(fg[1] * a + bg[1] * (1 - a)),
    Math.round(fg[2] * a + bg[2] * (1 - a)),
  ];
}

export function contrastRatio(
  a: readonly [number, number, number],
  b: readonly [number, number, number],
): number {
  const l1 = relativeLuminance(a);
  const l2 = relativeLuminance(b);
  const hi = Math.max(l1, l2);
  const lo = Math.min(l1, l2);
  return (hi + 0.05) / (lo + 0.05);
}
