import { apiFetch } from './api';
import { cached, invalidateCachedPrefix } from './request-cache';
import { STORAGE_RETRY_HEADER } from './legacy-wire-names';
export interface DiaryFile { path: string; content: string | null; version: string | null }
export interface FileEntry { path: string; name: string; isDir: boolean }
export class DiaryRequestError extends Error {
  /** `code` is the server's stable key for a failure the screen words itself (#849: `storageLoginRejected`). */
  /** `retryAfter` is the wait in seconds the storage server asked for (#1168: `storageThrottled`). */
  /** `write` is a request that changes the Diary: when it failed as `diaryUnavailable` its outcome is unknown (#2232). */
  constructor(message: string, public status: number, public code?: string, public retryAfter?: number, public write = false) { super(message); this.name='DiaryRequestError'; }
}
/** The header an explicit Retry press adds so the server may reset a rejected-login cool-down (#1168). */
export { STORAGE_RETRY_HEADER };
export async function diaryRequest<T>(path: string, body?: unknown, method = 'POST', signal?: AbortSignal, storageRetry = false): Promise<T> {
  // A request with no body is a GET whatever `method` says (the default POST only applies when there is a body):
  // it is not a write, so a failure of it must not read as "outcome unknown" (#2245).
  if (body === undefined) method = 'GET';
  const retry: Record<string, string> = storageRetry ? { [STORAGE_RETRY_HEADER]: '1' } : {};
  const r = await apiFetch('/api/diary/' + path, body === undefined ? { signal, ...(storageRetry ? { headers: retry } : {}) } : { signal, method, headers: { 'Content-Type': 'application/json', ...retry }, body: JSON.stringify(body) });
  // A proxy's 502 page is HTML, not JSON: read the text and parse it here, so the failure still carries its status and the write flag (review A4).
  const write = method === 'PUT' || (method === 'POST' && path !== 'file');
  let value: any = null;
  if (typeof r.text === 'function') {
    const raw = await r.text().catch(() => '');
    try { value = raw ? JSON.parse(raw) : null; } catch { value = null; }
  } else { value = await (r as Response).json().catch(() => null) }
  if (!r.ok) {
    const info = value && typeof value === 'object' ? value : {};
    const wait = Number(info.retryAfter ?? r.headers?.get?.('Retry-After'));
    throw new DiaryRequestError(typeof info.error === 'string' && info.error ? info.error : 'Diary request failed', r.status, typeof info.code==='string' ? info.code : undefined, Number.isFinite(wait) && wait > 0 ? Math.ceil(wait) : undefined, write);
  }
  if (value === null) throw new DiaryRequestError('Diary request failed', r.status, undefined, undefined, write);
  return value;
}
// The overview and file pane share directory reads. Writes/refreshes remove every
// listing; signalled searches stay independent so one caller cannot cancel another.
const FILE_LIST_PREFIX = 'diary:files:';
// #1154: the overview and the file pane both list the root on mount; when storage rejects the
// read (424) the first failure used to evict the entry and the second reader fired a duplicate.
const FILE_LIST_FAILURE_MS = 1500;
export function invalidateFileListings(): void { invalidateCachedPrefix(FILE_LIST_PREFIX); }
/** `storageRetry`: this read is the person's own Retry press, so the server may try storage again now.
 *  Automatic reads never set it. */
export async function listFiles(path = '', signal?: AbortSignal, storageRetry = false): Promise<{files:FileEntry[]}> {
  const load = async () => {
    const value = await diaryRequest<{files:FileEntry[]}>('files?path='+encodeURIComponent(path),undefined,'GET',signal,storageRetry);
    if(!value || !Array.isArray(value.files) || value.files.length>500 || value.files.some(f=>!f || typeof f.path!=='string' || typeof f.name!=='string' || typeof f.isDir!=='boolean'))throw Error('File list was invalid. Try refreshing this folder.');
    return value;
  };
  // A Retry press always reaches the server with its header; a cached (or in-flight) result sent without it must never answer it.
  return signal || storageRetry ? load() : cached(FILE_LIST_PREFIX + path, load, undefined, FILE_LIST_FAILURE_MS);
}
function checkedFile(value: DiaryFile, path: string): DiaryFile {
  if(!value || value.path!==path || (value.content!==null && typeof value.content!=='string') || (value.version!==null && typeof value.version!=='string'))throw Error('File response was invalid. Your draft has been kept; compare storage before retrying.');
  return value;
}
export const readFile = async (path: string, signal?: AbortSignal) => checkedFile(await diaryRequest<DiaryFile>('file', { path }, 'POST', signal), path);
export const writeFile = async (file: DiaryFile) => { const result = checkedFile(await diaryRequest<DiaryFile>('file', file, 'PUT'), file.path); invalidateFileListings(); return result; };
interface LocalFileHandle {
  kind: 'file'; name: string;
  getFile(): Promise<File>;
  createWritable(): Promise<{ write(text: string): Promise<void>; close(): Promise<void>; abort(): Promise<void> }>;
}
export interface DirectoryHandle {
  kind: 'directory'; name: string;
  isSameEntry?(other: DirectoryHandle): Promise<boolean>;
  queryPermission?(options: { mode: 'read' }): Promise<PermissionState>;
  values(): AsyncIterable<DirectoryHandle | LocalFileHandle>;
  getDirectoryHandle(name: string, options?: { create: boolean }): Promise<DirectoryHandle>;
  getFileHandle(name: string, options?: { create: boolean }): Promise<LocalFileHandle>;
}
export const directoryPicker = () => (window as unknown as { showDirectoryPicker?: (options: { mode: string }) => Promise<DirectoryHandle> }).showDirectoryPicker;
/**
 * The File System Access API is spec'd to be unavailable outside a secure
 * context (https, or http://localhost/127.0.0.1) even in Chrome/Edge — so a
 * plain-HTTP LAN/Docker deployment fails this exactly like an unsupported
 * browser does. Surface which one it is so the message tells the user
 * something they can actually act on.
 */
export function directoryPickerBlockedReason(): 'insecure-context' | 'unsupported' | null {
  if (directoryPicker()) return null;
  return window.isSecureContext ? 'unsupported' : 'insecure-context';
}

/**
 * crypto.randomUUID() is also secure-context-only (unlike getRandomValues,
 * which has never been gated) — calling it unguarded on an insecure origin
 * throws, and since this id is generated at component-mount time with no
 * error boundary above it, that crash took down the whole page. This id is
 * only a client-side correlation key for a chat stream, not a security
 * token, so the getRandomValues-backed fallback is fine everywhere.
 */
export function randomSessionId(): string {
  if (typeof crypto.randomUUID === 'function') return crypto.randomUUID();
  const bytes = new Uint8Array(16);
  crypto.getRandomValues(bytes);
  bytes[6] = (bytes[6] & 0x0f) | 0x40;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;
  const hex = Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('');
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}
/** An Error carrying the limit's code and numbers so the screen can word it per locale (diary-errors.ts, #640). */
const limitError = (message: string, code: string, params: Record<string, number>): Error => Object.assign(new Error(message), { limit: { code, params } });
export async function scanLocal(root: DirectoryHandle, signal?: AbortSignal): Promise<Record<string, string>> {
  const files: Record<string, string> = {};
  let total = 0, visited = 0;
  async function scan(dir: DirectoryHandle, prefix = '', depth = 0) {
    signal?.throwIfAborted();
    if (depth > 10) throw limitError('Folder nesting exceeds 10 levels. Choose a diary subfolder.', 'nesting', { levels: 10 });
    for await (const handle of dir.values()) {
      signal?.throwIfAborted();
      if (++visited > 2000) throw limitError('Too many items. Choose a diary subfolder.', 'items', {});
      if (handle.name.startsWith('.')) continue;
      const path = prefix + handle.name;
      if (handle.kind === 'directory') await scan(handle, path + '/', depth + 1);
      else if (path.toLowerCase().endsWith('.md')) {
        const file = await handle.getFile();
        total += file.size;
        if (file.size > 512*1024 || total > 12*1024*1024 || Object.keys(files).length >= 500) throw limitError('Choose a diary folder with at most 500 Markdown files, 512 KiB per file, and 12 MiB total.', 'folder', { files: 500, fileBytes: 512*1024, totalBytes: 12*1024*1024 });
        files[path] = await file.text();
        signal?.throwIfAborted();
      }
    }
  }
  await scan(root);
  return files;
}
export async function saveLocal(root: DirectoryHandle, path: string, text: string, expected: string | null): Promise<void> {
  if (new TextEncoder().encode(text).length > 512*1024) throw limitError('Markdown file exceeds the 512 KiB editor limit.', 'fileTooLarge', { limitBytes: 512*1024 });
  const parts = path.split('/');
  if (path.length>500 || /[\u0000-\u001f]/.test(path) || parts.some(p => !p || p.startsWith('.') || p.includes('\\')) || !path.toLowerCase().endsWith('.md')) throw new Error('Invalid Markdown path');
  let dir = root;
  for (const part of parts.slice(0,-1)) dir = await dir.getDirectoryHandle(part, { create: true });
  let file: LocalFileHandle | undefined;
  let current: string | null = null;
  try { file = await dir.getFileHandle(parts[parts.length-1]); current = await (await file.getFile()).text(); }
  catch (e) { if (!(e instanceof DOMException && e.name === 'NotFoundError')) throw e; }
  if (current !== expected) throw new DiaryRequestError(`${path} changed on your computer. Compare the stored version before saving.`, 409);
  file ??= await dir.getFileHandle(parts[parts.length-1], { create: true });
  const writable = await file.createWritable();
  try { await writable.write(text); await writable.close(); }
  catch (e) { await writable.abort().catch(() => undefined); throw e; }
}
export async function syncFileChange(path: string, before: string | null, content: string): Promise<void> {
  const remote = await readFile(path);
  if (remote.content === content) return;
  if (remote.content !== null && remote.content !== before) throw new Error(`${path} differs in saved storage. Local copy kept; review the saved file before syncing.`);
  await writeFile({ ...remote, content });
}
