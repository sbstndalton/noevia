// Result versions, "Not quite", and reopening a done task (piece G, contract: hub/lanes/ui/PLAN-TASKS-VERSIONS.md rev 2).
// Off unless the server advertises "versions": true on GET /tasks (or provides a "versions" array on GET /task).
// No DOM, no React, no browser storage: everything lives in memory and is wiped on lock or sign-out.
import { useSyncExternalStore } from 'react';
import { cleanFileName } from '../../data/novie-files';
import { LOOKS, type MadeType } from '../../data/novie-made';
import { sendable } from '../../data/novie-tasks';

const UUID = /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/;
const MADE_ID = /^[\w-]{1,64}$/;
export const MAX_VERSION_TEXT = 16 * 1024;
const RESULT_SUMMARY_MAX = 500;

export interface TaskVersionSummary {
  version: number;
  round: number;
  at: number;
  /** Often null after a restart until he opens that version; show version number + time then. */
  summary: string | null;
  cut: boolean;
  kept: boolean;
  fileCount: number | null;
}

export interface TaskVersionFile {
  made: string;
  name: string;
  type: MadeType;
  size: number;
}

export interface TaskVersionDetail {
  task: string;
  version: number;
  round: number;
  at: number;
  text: string | null;
  cut: boolean;
  kept: boolean;
  gone: boolean;
  /** Total count stored when the version finished (null when unknown). */
  fileCount: number | null;
  /** Files her door still returns; dropped files are never named or invented. */
  files: TaskVersionFile[];
}

export interface TaskVersionCan {
  notQuite: boolean;
  reopen: boolean;
}

export interface QueuedVersionResult {
  inLine: unknown;
  place: number | null;
}

export type VersionAct = 'not_quite' | 'reopen';
export type VersionError =
  | 'text_required'
  | 'bad_request'
  | 'not_found'
  | 'moved_on'
  | 'one_at_a_time'
  | 'line_full'
  | 'too_large'
  | 'locked'
  | 'not_kept'
  | 'busy'
  | 'too_many'
  | 'lost'
  | 'wrong';

export interface ActiveVersionView {
  task: string;
  version: number;
  how: 'loading' | 'here' | 'missing' | 'lost';
  detail: TaskVersionDetail | null;
}

export interface VersionsState {
  /** True only when the server explicitly advertised versions support. */
  supported: boolean;
  /** True only when the server advertised the waiting line ("line" on GET /tasks). */
  hasLine: boolean;
  /** Stored version summaries by task id, oldest-first. Never invented on the client. */
  byTask: Record<string, TaskVersionSummary[]>;
  /** Server-reported capabilities per task id (also gated on task state and not queued). */
  canByTask: Record<string, TaskVersionCan>;
  /** Task ids that currently have something waiting in line (blocks not_quite / reopen). */
  queuedTasks: Record<string, true>;
  /** Latest waiting-line place returned for a queued not_quite / reopen press. */
  queuedPlace: Record<string, number | null>;
  /** Currently opened version viewer, or null. */
  viewing: ActiveVersionView | null;
  /** Pending write per task id so duplicate taps stay disabled. */
  pending: Record<string, { act: VersionAct; write: string; text: string }>;
  /** Draft note per task id kept across refusals so his words are never lost. */
  drafts: Record<string, string>;
  /** Last refusal/error per task id. */
  errors: Record<string, VersionError>;
}

export interface VersionsDeps {
  ask: <T>(method: 'GET' | 'POST', path: string, body?: unknown) => Promise<T>;
  uuid: () => string;
  locked: () => void;
  /** Called after a successful POST /task act that started immediately. */
  onTaskUpdated?: (rawTask: unknown) => void;
  /** Called when a POST /task act with `line: true` answered `in_line`. */
  onQueued?: (taskId: string, queued: QueuedVersionResult) => void;
  /** Optional hook to notify Stop/error state. */
  onError?: (taskId: string, code: VersionError) => void;
}

const KNOWN_ERRORS = new Set<VersionError>([
  'text_required',
  'bad_request',
  'not_found',
  'moved_on',
  'one_at_a_time',
  'line_full',
  'too_large',
  'locked',
  'not_kept',
  'busy',
  'too_many',
  'lost',
  'wrong',
]);

const codeOf = (err: unknown): VersionError => {
  const raw = (err as { code?: unknown } | null)?.code;
  return typeof raw === 'string' && KNOWN_ERRORS.has(raw as VersionError) ? (raw as VersionError) : 'lost';
};

const nonEmpty = (v: unknown): string | null => (typeof v === 'string' && v.trim() ? v : null);
const posInt = (v: unknown): number | null => (typeof v === 'number' && Number.isSafeInteger(v) && v >= 1 ? v : null);
const nonNegInt = (v: unknown): number | null => (typeof v === 'number' && Number.isSafeInteger(v) && v >= 0 ? v : null);
const finiteTime = (v: unknown): number | null => (typeof v === 'number' && Number.isFinite(v) && v >= 0 ? v : null);
const without = <T>(rec: Record<string, T>, key: string): Record<string, T> => {
  if (!(key in rec)) return rec;
  const { [key]: _drop, ...rest } = rec;
  return rest;
};

/** Feature flag from GET /tasks. Absent or false means an older server: hide everything. */
export function hasVersionsCapability(rawList: unknown): boolean {
  return !!rawList && typeof rawList === 'object' && (rawList as Record<string, unknown>).versions === true;
}

/** Waiting-line capability from GET /tasks (`"line"` object present). */
export function hasLineCapability(rawList: unknown): boolean {
  return (
    !!rawList &&
    typeof rawList === 'object' &&
    Object.hasOwn(rawList, 'line') &&
    (rawList as Record<string, unknown>).line !== null &&
    typeof (rawList as Record<string, unknown>).line === 'object'
  );
}

/** Extracts task ids currently waiting in `GET /tasks.line.rows`. */
export function queuedTaskIdsOf(rawList: unknown): Record<string, true> {
  if (!hasLineCapability(rawList)) return {};
  const rows = ((rawList as Record<string, unknown>).line as Record<string, unknown>).rows;
  if (!Array.isArray(rows)) return {};
  const out: Record<string, true> = {};
  for (const row of rows) {
    const id = row && typeof row === 'object' ? (row as Record<string, unknown>).task : null;
    if (typeof id === 'string' && UUID.test(id)) out[id] = true;
  }
  return out;
}

/** Parses one stored version summary. Rejects invalid or unstored entries. */
export function parseVersionSummary(raw: unknown): TaskVersionSummary | null {
  if (!raw || typeof raw !== 'object') return null;
  const r = raw as Record<string, unknown>;
  const version = posInt(r.version);
  const round = nonNegInt(r.round);
  const at = finiteTime(r.at);
  if (version === null || round === null || at === null) return null;
  const rawSummary = nonEmpty(r.summary);
  const summary = rawSummary ? Array.from(rawSummary).slice(0, RESULT_SUMMARY_MAX).join('') : null;
  const cut = r.cut === true || (rawSummary !== null && Array.from(rawSummary).length > RESULT_SUMMARY_MAX);
  const fileCount = r.file_count === null || r.file_count === undefined ? null : nonNegInt(r.file_count);
  return {
    version,
    round,
    at,
    summary,
    cut,
    kept: r.kept === true,
    fileCount,
  };
}

/**
 * Parses `task.versions` from GET /task or POST /task.
 * Returns `null` when the `"versions"` field is absent (older server).
 * Returns a deduplicated, oldest-first array of stored versions otherwise (empty for pre-feature tasks).
 */
export function parseVersionsOfTask(rawTask: unknown): TaskVersionSummary[] | null {
  if (!rawTask || typeof rawTask !== 'object') return null;
  const r = rawTask as Record<string, unknown>;
  if (!Object.hasOwn(r, 'versions') || !Array.isArray(r.versions)) return null;
  const seen = new Map<number, TaskVersionSummary>();
  for (const item of r.versions) {
    const parsed = parseVersionSummary(item);
    if (parsed && !seen.has(parsed.version)) {
      seen.set(parsed.version, parsed);
    }
  }
  return [...seen.values()].sort((a, b) => a.version - b.version);
}

/** Parses `can.not_quite` and `can.reopen`, gated on actual task state as well as server capability. */
export function parseVersionCan(rawTask: unknown, isQueued = false): TaskVersionCan {
  if (isQueued || !rawTask || typeof rawTask !== 'object') return { notQuite: false, reopen: false };
  const r = rawTask as Record<string, unknown>;
  const can = r.can && typeof r.can === 'object' ? (r.can as Record<string, unknown>) : null;
  const state = typeof r.state === 'string' ? r.state : '';
  return {
    notQuite: state === 'ready' && can?.not_quite === true,
    reopen: state === 'done' && can?.reopen === true,
  };
}

/** Parses a file still returned by her door for one stored version (server never names dropped files). */
export function parseVersionFile(raw: unknown): TaskVersionFile | null {
  if (!raw || typeof raw !== 'object') return null;
  const f = raw as Record<string, unknown>;
  if (typeof f.made !== 'string' || !MADE_ID.test(f.made) || typeof f.name !== 'string') return null;
  const size = nonNegInt(f.size);
  if (size === null) return null;
  const type: MadeType = typeof f.type === 'string' && Object.hasOwn(LOOKS, f.type) ? (f.type as MadeType) : 'application/octet-stream';
  return {
    made: f.made,
    name: cleanFileName(f.name),
    type,
    size,
  };
}

/** Parses the payload of GET /task-version?task=<id>&version=<v>. */
export function parseVersionDetail(raw: unknown): TaskVersionDetail | null {
  if (!raw || typeof raw !== 'object') return null;
  const r = raw as Record<string, unknown>;
  if (typeof r.task !== 'string' || !UUID.test(r.task)) return null;
  const version = posInt(r.version);
  const round = nonNegInt(r.round);
  const at = finiteTime(r.at);
  if (version === null || round === null || at === null) return null;
  const gone = r.gone === true;
  const text = gone ? null : typeof r.text === 'string' ? r.text : null;
  const files = gone || !Array.isArray(r.files)
    ? []
    : r.files.map(parseVersionFile).filter((f): f is TaskVersionFile => f !== null);
  const fileCount = r.file_count === null || r.file_count === undefined ? null : nonNegInt(r.file_count);
  return {
    task: r.task,
    version,
    round,
    at,
    text,
    cut: !gone && r.cut === true,
    kept: r.kept === true,
    gone,
    fileCount,
    files,
  };
}

/** Number of files dropped by her door since this version finished (never names which ones). */
export function missingFileCount(detail: TaskVersionDetail): number {
  if (detail.gone || detail.fileCount === null) return 0;
  return detail.fileCount > detail.files.length ? detail.fileCount - detail.files.length : 0;
}

/** UTF-8 byte length for the 16 KB server limit check. */
export function utf8Bytes(text: string): number {
  return new TextEncoder().encode(text).length;
}

/**
 * Validates required note text for `not_quite` or `reopen`:
 * - Strips non-sendable control/surrogate characters via `sendable`.
 * - Missing or whitespace-only returns `{ ok: false, error: 'text_required' }` (server refuses blank text).
 * - Rejects text exceeding 16 KB UTF-8 with `{ ok: false, error: 'too_large' }`.
 */
export function requireVersionText(raw: string | null | undefined): { ok: true; text: string } | { ok: false; error: 'text_required' | 'too_large' } {
  if (typeof raw !== 'string') return { ok: false, error: 'text_required' };
  const cleaned = sendable(raw).trim();
  if (!cleaned) return { ok: false, error: 'text_required' };
  if (utf8Bytes(cleaned) > MAX_VERSION_TEXT) return { ok: false, error: 'too_large' };
  return { ok: true, text: cleaned };
}

const EMPTY_STATE: VersionsState = {
  supported: false,
  hasLine: false,
  byTask: {},
  canByTask: {},
  queuedTasks: {},
  queuedPlace: {},
  viewing: null,
  pending: {},
  drafts: {},
  errors: {},
};

/**
 * In-memory store for task result versions, "Not quite", and reopening done tasks.
 * Never persists any task text or version metadata in browser storage.
 */
export class TaskVersionsStore {
  private state: VersionsState = EMPTY_STATE;
  private readonly listeners = new Set<() => void>();
  private readonly lastLostWrite = new Map<string, { act: VersionAct; text: string; write: string; version: number; round: number }>();
  private openTurn = 0;
  private closed = false;

  constructor(private readonly deps: VersionsDeps) {}

  subscribe = (fn: () => void): (() => void) => {
    this.listeners.add(fn);
    return () => {
      this.listeners.delete(fn);
    };
  };

  snapshot = (): VersionsState => this.state;

  private set(next: Partial<VersionsState>): void {
    this.state = { ...this.state, ...next };
    for (const fn of [...this.listeners]) fn();
  }

  /** Enables or disables the feature (and waiting-line support) strictly from GET /tasks. */
  tellSupported(rawListOrFlag: unknown): void {
    if (this.closed) return;
    const supported = typeof rawListOrFlag === 'boolean' ? rawListOrFlag : hasVersionsCapability(rawListOrFlag);
    if (!supported) {
      this.openTurn += 1;
      this.set(EMPTY_STATE);
      return;
    }
    const hasLine = typeof rawListOrFlag === 'boolean' ? this.state.hasLine : hasLineCapability(rawListOrFlag);
    const queuedTasks = typeof rawListOrFlag === 'boolean' ? this.state.queuedTasks : queuedTaskIdsOf(rawListOrFlag);
    const nextCan = { ...this.state.canByTask };
    for (const id of Object.keys(queuedTasks)) {
      if (nextCan[id]) nextCan[id] = { notQuite: false, reopen: false };
    }
    const nextQueuedPlace = { ...this.state.queuedPlace };
    for (const id of Object.keys(nextQueuedPlace)) {
      if (!queuedTasks[id]) delete nextQueuedPlace[id];
    }
    this.set({
      supported: true,
      hasLine,
      queuedTasks,
      queuedPlace: nextQueuedPlace,
      canByTask: nextCan,
    });
  }

  /** Ingests a GET /task or POST /task response object. Older servers omit `versions` -> clears task entry. */
  ingestTask(rawTask: unknown): void {
    if (this.closed || !rawTask || typeof rawTask !== 'object') return;
    const r = rawTask as Record<string, unknown>;
    const taskId = typeof r.task === 'string' && UUID.test(r.task) ? r.task : null;
    if (!taskId) return;
    const versions = parseVersionsOfTask(rawTask);
    if (versions === null) {
      this.set({
        byTask: without(this.state.byTask, taskId),
        canByTask: without(this.state.canByTask, taskId),
        viewing: this.state.viewing?.task === taskId ? null : this.state.viewing,
      });
      return;
    }
    const isQueued = !!this.state.queuedTasks[taskId];
    const can = parseVersionCan(rawTask, isQueued);
    this.set({
      supported: true,
      byTask: { ...this.state.byTask, [taskId]: versions },
      canByTask: { ...this.state.canByTask, [taskId]: can },
    });
  }

  setDraft(taskId: string, text: string): void {
    if (this.closed) return;
    const nextDrafts = text ? { ...this.state.drafts, [taskId]: text } : without(this.state.drafts, taskId);
    this.set({ drafts: nextDrafts, errors: without(this.state.errors, taskId) });
  }

  clearError(taskId: string): void {
    if (this.closed) return;
    this.set({ errors: without(this.state.errors, taskId) });
  }

  /**
   * Loads one stored version from GET /task-version?task=<id>&version=<v>.
   * Refuses to request any version number that isn't present in `byTask[taskId]`.
   */
  async openVersion(taskId: string, version: number): Promise<void> {
    if (this.closed || !this.state.supported || !UUID.test(taskId)) return;
    const known = this.state.byTask[taskId] ?? [];
    if (!known.some((v) => v.version === version)) return;

    const mine = (this.openTurn += 1);
    this.set({
      viewing: { task: taskId, version, how: 'loading', detail: null },
    });
    try {
      const raw = await this.deps.ask<unknown>('GET', `/task-version?task=${encodeURIComponent(taskId)}&version=${version}`);
      if (this.closed || mine !== this.openTurn) return;
      const detail = parseVersionDetail(raw);
      if (!detail || detail.task !== taskId || detail.version !== version) {
        this.set({ viewing: { task: taskId, version, how: 'lost', detail: null } });
        return;
      }
      this.set({ viewing: { task: taskId, version, how: 'here', detail } });
    } catch (err) {
      if (this.closed || mine !== this.openTurn) return;
      const code = codeOf(err);
      if (code === 'locked') {
        this.clear();
        this.deps.locked();
        return;
      }
      this.set({
        viewing: {
          task: taskId,
          version,
          how: code === 'not_found' ? 'missing' : 'lost',
          detail: null,
        },
      });
    }
  }

  closeVersion(): void {
    if (this.closed) return;
    this.openTurn += 1;
    this.set({ viewing: null });
  }

  /** Sends `POST /task` `{ act: 'not_quite', write, task, text, ...(line ? { line: true } : {}) }`. Never marks done. */
  async notQuite(taskId: string, typed?: string | null): Promise<boolean> {
    return this.submit('not_quite', taskId, typed);
  }

  /** Sends `POST /task` `{ act: 'reopen', write, task, text, ...(line ? { line: true } : {}) }`. Never marks done. */
  async reopen(taskId: string, typed?: string | null): Promise<boolean> {
    return this.submit('reopen', taskId, typed);
  }

  /**
   * His Stop always wins: immediately drops any in-flight UI hint for `not_quite` or `reopen`
   * on this task without creating a version or marking it done.
   */
  stopWin(taskId: string): void {
    if (this.closed) return;
    this.set({
      pending: without(this.state.pending, taskId),
      errors: without(this.state.errors, taskId),
    });
  }

  private async submit(act: VersionAct, taskId: string, typed?: string | null): Promise<boolean> {
    if (this.closed || !this.state.supported || !UUID.test(taskId)) return false;
    if (this.state.pending[taskId]) return false;

    if (this.state.queuedTasks[taskId]) {
      this.recordError(taskId, 'moved_on');
      return false;
    }

    const can = this.state.canByTask[taskId];
    const allowed = act === 'not_quite' ? can?.notQuite === true : can?.reopen === true;
    if (!allowed) {
      this.recordError(taskId, 'moved_on');
      return false;
    }

    const rawInput = typed === undefined ? this.state.drafts[taskId] ?? null : typed;
    const prepared = requireVersionText(rawInput);
    if (!prepared.ok) {
      this.recordError(taskId, prepared.error);
      return false;
    }

    const list = this.state.byTask[taskId] ?? [];
    const latest = list[list.length - 1];
    const verStamp = latest?.version ?? 0;
    const roundStamp = latest?.round ?? 0;
    const prevLost = this.lastLostWrite.get(taskId);
    const write = prevLost && prevLost.act === act && prevLost.text === prepared.text && prevLost.version === verStamp && prevLost.round === roundStamp
      ? prevLost.write
      : this.deps.uuid();
    this.set({
      pending: { ...this.state.pending, [taskId]: { act, write, text: prepared.text } },
      errors: without(this.state.errors, taskId),
      viewing: this.state.viewing?.task === taskId ? null : this.state.viewing,
    });

    try {
      const payload: Record<string, unknown> = {
        act,
        write,
        task: taskId,
        text: prepared.text,
      };
      if (this.state.hasLine) payload.line = true;

      const res = await this.deps.ask<{ task?: unknown; in_line?: unknown; place?: unknown }>('POST', '/task', payload);
      if (this.closed) return false;
      // Only clear if Stop didn't already preempt this request.
      if ((this.state.pending as Record<string, { write: string } | undefined>)[taskId]?.write !== write) return false;

      if (res && Object.hasOwn(res, 'in_line') && res.in_line !== undefined) {
        this.lastLostWrite.delete(taskId);
        const place = posInt(res.place);
        this.set({
          pending: without(this.state.pending, taskId),
          drafts: without(this.state.drafts, taskId),
          errors: without(this.state.errors, taskId),
          queuedTasks: { ...this.state.queuedTasks, [taskId]: true },
          queuedPlace: { ...this.state.queuedPlace, [taskId]: place },
          canByTask: { ...this.state.canByTask, [taskId]: { notQuite: false, reopen: false } },
        });
        this.deps.onQueued?.(taskId, { inLine: res.in_line, place });
        return true;
      }

      this.lastLostWrite.delete(taskId);
      this.set({
        pending: without(this.state.pending, taskId),
        drafts: without(this.state.drafts, taskId),
        errors: without(this.state.errors, taskId),
      });
      if (res?.task) {
        this.ingestTask(res.task);
        this.deps.onTaskUpdated?.(res.task);
      }
      return true;
    } catch (err) {
      if (this.closed) return false;
      if ((this.state.pending as Record<string, { write: string } | undefined>)[taskId]?.write !== write) return false;
      const code = codeOf(err);
      if (code === 'locked') {
        this.clear({ ...this.state.drafts, [taskId]: prepared.text });
        this.deps.locked();
        return false;
      }
      if (code === 'lost' || code === 'busy' || code === 'too_many') {
        this.lastLostWrite.set(taskId, { act, text: prepared.text, write, version: verStamp, round: roundStamp });
      } else {
        this.lastLostWrite.delete(taskId);
      }
      // Keep his words in the draft box so a refusal never loses them.
      this.set({
        pending: without(this.state.pending, taskId),
        drafts: { ...this.state.drafts, [taskId]: prepared.text },
      });
      this.recordError(taskId, code);
      return false;
    }
  }

  private recordError(taskId: string, code: VersionError): void {
    this.set({ errors: { ...this.state.errors, [taskId]: code } });
    this.deps.onError?.(taskId, code);
  }

  /** Wipes all server-sourced version state from memory on lock. */
  clear(keepDrafts: Record<string, string> = {}): void {
    this.openTurn += 1;
    this.set({ ...EMPTY_STATE, drafts: keepDrafts });
  }

  /** Wipes everything including drafts on account switch or sign-out. */
  close(): void {
    this.closed = true;
    this.openTurn += 1;
    this.set(EMPTY_STATE);
  }
}

export const useVersionsOf = (store: TaskVersionsStore): VersionsState =>
  useSyncExternalStore(store.subscribe, store.snapshot, store.snapshot);
