// Contract parser and per-spot waiting file bags for the Tasks box (row 10, PLAN-TASKS-FILES.md).
// Reuses upload/drop helpers, cleanFileName and isHeic from data/novie-files.ts.
// Off unless GET /tasks advertises `files` (true or capability object). Nothing is written to browser storage.
import { cleanFileName, isHeic, LARGEST, MOST_FILES, realFileDeps, type FileDeps } from '../../data/novie-files';

export const DEFAULT_MAX_FILES = MOST_FILES;
export const DEFAULT_MAX_BYTES = LARGEST;

/** What GET /tasks `files` advertises. Null means the server is older and file controls stay off. */
export interface TaskFilesCap {
  maxCount: number;
  maxBytes: number;
  accept: string[] | null;
}

/** Error codes shown in plain words for a file in a task box. */
export type TaskFileWhy =
  | 'too_large'
  | 'empty'
  | 'bad_type'
  | 'pdf_not_yet'
  | 'heic'
  | 'no_room'
  | 'no_folder'
  | 'file_broken'
  | 'locked'
  | 'lost'
  | 'wrong'
  | 'gone';

export interface TaskWaitingFile {
  key: string;
  name: string;
  size: number;
  part: number;
  id: string | null;
  why: TaskFileWhy | null;
  preview: string | null;
}

interface HeldTaskFile extends TaskWaitingFile {
  blob: Blob | null;
  type: string;
  stop: AbortController | null;
}

/** Attached file metadata returned on GET /task talk lines (never stored in novie-tasks.db).
 *  Accepts names alone (string) as well as { name, id?, size? }. `id` is used only as a render key. */
export interface TalkFile {
  key: string;
  name: string;
  id?: string;
  size?: number;
}

const UUID = /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i;
const HEIC_EXT = /\.(heic|heif)$/i;
const TRIES = 4;
const REST_MS = 2000;

/** Strictly parses `files` from GET /tasks. Missing, false or malformed => null (feature stays off). */
export function parseTaskFilesCap(raw: unknown): TaskFilesCap | null {
  if (raw === true) return { maxCount: DEFAULT_MAX_FILES, maxBytes: DEFAULT_MAX_BYTES, accept: null };
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null;
  const o = raw as Record<string, unknown>;
  const count = typeof o.max_count === 'number' && Number.isInteger(o.max_count) && o.max_count > 0 ? Math.min(o.max_count, DEFAULT_MAX_FILES) : DEFAULT_MAX_FILES;
  const bytes = typeof o.max_bytes === 'number' && Number.isInteger(o.max_bytes) && o.max_bytes > 0 ? Math.min(o.max_bytes, DEFAULT_MAX_BYTES) : DEFAULT_MAX_BYTES;
  const accept = Array.isArray(o.accept) ? o.accept.filter((x): x is string => typeof x === 'string' && x.trim().length > 0 && x.length <= 128) : null;
  return { maxCount: count, maxBytes: bytes, accept: accept && accept.length ? accept : null };
}

/** Strictly parses `talk[].files` from GET /task. Accepts both bare filename strings and { name, id?, size? } objects. */
export function parseTalkFiles(raw: unknown): TalkFile[] {
  if (!Array.isArray(raw)) return [];
  const out: TalkFile[] = [];
  for (let i = 0; i < Math.min(raw.length, DEFAULT_MAX_FILES); i += 1) {
    const item = raw[i];
    if (typeof item === 'string') {
      if (!item.trim()) continue;
      const name = cleanFileName(item);
      out.push({ key: `${i}:${name}`, name });
      continue;
    }
    if (!item || typeof item !== 'object') continue;
    const o = item as Record<string, unknown>;
    if (typeof o.name !== 'string' || !o.name.trim()) continue;
    const name = cleanFileName(o.name);
    const id = typeof o.id === 'string' && UUID.test(o.id) ? o.id : undefined;
    const size = typeof o.size === 'number' && Number.isFinite(o.size) && o.size >= 0 ? Math.floor(o.size) : undefined;
    out.push({ key: id ?? `${i}:${name}`, name, ...(id ? { id } : {}), ...(size !== undefined ? { size } : {}) });
  }
  return out;
}

const matchesPattern = (pattern: string, name: string, mime: string): boolean => {
  const p = pattern.trim().toLowerCase();
  const m = mime.trim().toLowerCase();
  const n = name.trim().toLowerCase();
  if (!p) return false;
  if (p.startsWith('.')) return n.endsWith(p);
  if (p.endsWith('/*')) return m.startsWith(p.slice(0, -1));
  return m === p;
};

const TEXT_EXT = /\.(txt|md|markdown|csv|json|log|tsv|ini|yaml|yml|toml)$/i;

/** Infers a safe MIME type for task uploads (server checks `type` alongside `for=task`). */
export function taskMimeOf(file: { name: string; type?: string }): string {
  const raw = (file.type ?? '').trim().toLowerCase().split(';')[0] ?? '';
  if (raw) return raw.slice(0, 128);
  if (TEXT_EXT.test(file.name)) return 'text/plain';
  if (/\.png$/i.test(file.name)) return 'image/png';
  if (/\.jpe?g$/i.test(file.name)) return 'image/jpeg';
  if (/\.gif$/i.test(file.name)) return 'image/gif';
  if (/\.webp$/i.test(file.name)) return 'image/webp';
  if (/\.pdf$/i.test(file.name)) return 'application/pdf';
  return '';
}

const TEXT_MIMES = new Set(['text/plain', 'text/markdown', 'text/x-markdown', 'text/csv', 'application/json', 'text/json']);

/** True when `cap.accept` is present and the file matches none of the accepted patterns.
 *  N7: `.md`, `.csv`, `.json` (with or without browser MIME `text/markdown`, `text/csv`, `application/json`) count as `text/plain` when `text/plain` is accepted; the upload header still sends the real type. */
export function isRefusedType(file: { name: string; type?: string }, cap: TaskFilesCap): boolean {
  if (!cap.accept || !cap.accept.length) return false;
  const realMime = taskMimeOf(file);
  if (!realMime && !file.name.includes('.')) return false;
  const checkMime = TEXT_MIMES.has(realMime) || TEXT_EXT.test(file.name) ? 'text/plain' : realMime;
  return !cap.accept.some((pat) => matchesPattern(pat, file.name, realMime) || matchesPattern(pat, file.name, checkMime));
}

/** True when a file is a PDF (by MIME or extension). */
export const isPdfFile = (file: { name: string; type?: string }): boolean =>
  /^application\/pdf\b/i.test(file.type ?? '') || /\.pdf$/i.test(file.name);

const SERVER_CODES: Record<string, TaskFileWhy> = {
  too_large: 'too_large',
  bad_type: 'bad_type',
  pdf_not_yet: 'pdf_not_yet',
  no_room: 'no_room',
  no_folder: 'no_folder',
  file_broken: 'file_broken',
  locked: 'locked',
  lost: 'lost',
  unfinished: 'lost',
  away: 'lost',
  bad_request: 'wrong',
};

const toPublic = ({ blob: _, type: __, stop: ___, ...rest }: HeldTaskFile): TaskWaitingFile => rest;

export interface TaskBagsSnapshot {
  spots: Record<string, TaskWaitingFile[]>;
  tooMany: Record<string, boolean>;
}

/** Keeps one independent waiting bag per spot ("" = new task, or a task id). In memory only. */
export class TaskFileBags {
  private readonly held = new Map<string, HeldTaskFile[]>();
  private readonly overflow = new Map<string, boolean>();
  private readonly listeners = new Set<() => void>();
  private line: Promise<void> = Promise.resolve();
  private closed = false;
  private cap: TaskFilesCap | null = null;
  private drops = false;
  private snap: TaskBagsSnapshot = { spots: {}, tooMany: {} };

  constructor(private readonly deps: FileDeps = realFileDeps) {}

  subscribe = (fn: () => void): (() => void) => { this.listeners.add(fn); return () => { this.listeners.delete(fn); }; };
  snapshot = (): TaskBagsSnapshot => this.snap;

  /** Updates server capability and drop support. Turning off clears all waiting bags immediately. */
  configure(cap: TaskFilesCap | null, drops = true): void {
    this.cap = cap;
    this.drops = drops;
    if (!cap) this.clear();
  }

  private emit(): void {
    if (this.closed) return;
    const spots: Record<string, TaskWaitingFile[]> = {};
    for (const [spot, list] of this.held) if (list.length) spots[spot] = list.map(toPublic);
    const tooMany: Record<string, boolean> = {};
    for (const [spot, flag] of this.overflow) if (flag) tooMany[spot] = true;
    this.snap = { spots, tooMany };
    for (const fn of [...this.listeners]) fn();
  }

  filesOf(spot: string): TaskWaitingFile[] { return this.snap.spots[spot] ?? []; }
  tooManyOf(spot: string): boolean { return this.snap.tooMany[spot] === true; }
  readyOf(spot: string): boolean { return (this.held.get(spot) ?? []).every((h) => h.id !== null); }
  idsOf(spot: string): string[] { return (this.held.get(spot) ?? []).filter((h) => h.id !== null).map((h) => h.id!); }

  /** Adds picked files into one spot only. Returns true when all fit within cap.maxCount. */
  add(spot: string, files: File[]): boolean {
    if (this.closed || !this.cap || !files.length) return true;
    const cap = this.cap;
    const current = (this.held.get(spot) ?? []).filter((h) => !(h.why === 'gone' && files.some((f) => cleanFileName(f.name) === h.name)));
    const room = files.slice(0, Math.max(0, cap.maxCount - current.length));
    const allFit = room.length === files.length;
    this.overflow.set(spot, !allFit);
    for (const file of room) {
      const h: HeldTaskFile = {
        key: this.deps.uuid(),
        name: cleanFileName(file.name || 'file'),
        size: file.size,
        part: 0,
        id: null,
        why: null,
        preview: null,
        blob: file,
        type: file.type ?? '',
        stop: null,
      };
      current.push(h);
      this.start(spot, h, isHeic(file), cap);
    }
    this.held.set(spot, current);
    this.emit();
    return allFit;
  }

  private start(spot: string, h: HeldTaskFile, heic: boolean, cap: TaskFilesCap): void {
    this.line = this.line.then(() => this.carry(spot, h, heic, cap)).catch(() => {});
  }

  private update(spot: string, h: HeldTaskFile, next: Partial<HeldTaskFile>): void {
    if (this.closed || !this.held.get(spot)?.includes(h)) return;
    Object.assign(h, next);
    this.emit();
  }

  private async carry(spot: string, h: HeldTaskFile, heic: boolean, cap: TaskFilesCap): Promise<void> {
    const gone = () => this.closed || !this.held.get(spot)?.includes(h);
    if (gone() || !h.blob) return;
    let blob = h.blob;
    if (heic) {
      try {
        blob = await this.deps.toJpeg(blob);
        this.update(spot, h, { blob, size: blob.size, type: 'image/jpeg', name: cleanFileName(h.name.replace(HEIC_EXT, ''), '.jpg') });
      } catch {
        this.update(spot, h, { why: 'heic' });
        return;
      }
    }
    if (h.size === 0) { this.update(spot, h, { why: 'empty' }); return; }
    if (h.size > cap.maxBytes) { this.update(spot, h, { why: 'too_large' }); return; }
    if (isRefusedType({ name: h.name, type: h.type || blob.type }, cap)) {
      this.update(spot, h, { why: isPdfFile({ name: h.name, type: h.type || blob.type }) ? 'pdf_not_yet' : 'bad_type' });
      return;
    }
    if (!h.preview && /^image\/(png|jpeg|gif|webp)$/.test(blob.type)) {
      const preview = await this.deps.preview(blob);
      if (preview) this.update(spot, h, { preview });
    }
    const sha256 = await this.deps.sha256(blob);
    let broken = false;
    for (let n = 1; !gone(); n += 1) {
      const stop = h.stop = new AbortController();
      try {
        const mime = taskMimeOf({ name: h.name, type: h.type || blob.type });
        const params: Record<string, string> = { name: h.name, size: String(h.size), sha256, for: 'task' };
        if (mime) params.type = mime;
        const said = new URLSearchParams(params).toString();
        const id = await this.deps.upload(blob, said, (part) => { if (!gone()) this.update(spot, h, { part: Math.min(part, 0.99) }); }, stop.signal);
        if (!gone()) this.update(spot, h, { id, part: 1, stop: null });
        return;
      } catch (e) {
        if (gone()) return;
        const why = SERVER_CODES[(e as { code?: string } | null)?.code ?? 'lost'] ?? 'wrong';
        if (n < TRIES && (why === 'lost' || (why === 'file_broken' && !broken))) {
          broken ||= why === 'file_broken';
          await this.deps.rest(REST_MS);
          continue;
        }
        this.update(spot, h, { why, stop: null });
        return;
      }
    }
  }

  /** Takes one file out of its spot only, and asks her door to drop it when already uploaded. */
  remove(spot: string, key: string): void {
    const list = this.held.get(spot) ?? [];
    const target = list.find((x) => x.key === key);
    if (!target) return;
    target.stop?.abort();
    const next = list.filter((x) => x !== target);
    if (next.length) this.held.set(spot, next);
    else this.held.delete(spot);
    this.overflow.set(spot, false);
    if (target.id && this.drops) void this.deps.drop([target.id]).catch(() => {});
    this.emit();
  }

  retry(spot: string, key: string): void {
    if (!this.cap) return;
    const h = (this.held.get(spot) ?? []).find((x) => x.key === key);
    if (!h?.why || ['heic', 'empty', 'too_large', 'bad_type', 'pdf_not_yet', 'gone'].includes(h.why) || !h.blob) return;
    this.update(spot, h, { why: null, part: 0 });
    this.start(spot, h, false, this.cap);
  }

  /** Removes and returns the waiting files of one spot when a task message is sent. */
  take(spot: string): HeldTaskFile[] {
    const list = this.held.get(spot) ?? [];
    this.held.delete(spot);
    this.overflow.set(spot, false);
    this.emit();
    return list;
  }

  /** Restores files to the exact spot they came from when sending failed or was refused. */
  giveBack(spot: string, files: HeldTaskFile[], spent = false): void {
    if (this.closed || !files.length || !this.cap) return;
    const cap = this.cap;
    const existing = this.held.get(spot) ?? [];
    const merged = [...files, ...existing].slice(0, cap.maxCount);
    if (spent) {
      for (const h of files) {
        if (!merged.includes(h)) continue;
        Object.assign(h, { id: null, part: 0, why: h.blob ? null : 'gone' });
        if (h.blob) this.start(spot, h, false, cap);
      }
    }
    this.held.set(spot, merged);
    this.emit();
  }

  /** Clears every waiting bag (on lock, sign-out, or capability disappearing). */
  clear(): void {
    const ids: string[] = [];
    for (const list of this.held.values()) {
      for (const h of list) {
        h.stop?.abort();
        if (h.id) ids.push(h.id);
      }
    }
    this.held.clear();
    this.overflow.clear();
    if (ids.length && this.drops) {
      for (let i = 0; i < ids.length; i += DEFAULT_MAX_FILES) {
        void this.deps.drop(ids.slice(i, i + DEFAULT_MAX_FILES)).catch(() => {});
      }
    }
    this.emit();
  }

  close(): void {
    this.clear();
    this.closed = true;
    this.listeners.clear();
  }
}

export type { HeldTaskFile };
