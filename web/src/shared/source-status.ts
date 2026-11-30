import type { DocumentStatus, ProjectFile } from './types';
import type { MessageKey, Translate } from './i18n';
import type { UploadProgress } from './api';
import { safeSession } from './safe-storage';

/** Reasons the server writes itself carry a stable id (#607), so the browser can show them in the
 *  interface language. Files stored before the ids existed only have the English sentence; these
 *  are the sentences noevia has ever written, matched exactly. Anything else (a message from the
 *  OCR service or a PDF library) stays as the server sent it. */
const LEGACY_REASONS: Record<string, string> = {
  'This file is not readable as text — it looks like binary data despite its extension. The original is kept.': 'binaryText',
  'No body text was recovered from this DOCX. The original is kept.': 'docxEmpty',
  'DOCX body text and tables only; layout, images, headers, footers, comments and footnotes are not interpreted.': 'docxPartial',
  'DOCX body text and tables only; layout, images, headers, footers, comments and footnotes are not interpreted. Text extraction limit reached.': 'docxPartialLimit',
  'Original stored; resize below 8 MB for model image input.': 'imageTooLarge',
  'OCR limited to 50 image-bearing pages per document.': 'ocrPageLimit',
  'OCR response omitted pages; refresh to retry.': 'ocrOmittedPages',
  'No readable text was recovered by OCR; try a clearer scan or an unlocked original.': 'noOcrText',
  'No readable native text. Scanned or image-based content needs OCR; OCR is not installed.': 'noNativeText',
};
type Reasoned = { reason?: string; reasonId?: string; reasonParams?: Record<string, string | number> };

const REASON_IDS = new Set(['binaryText', 'encoding', 'docxPartial', 'docxEmpty', 'imageTooLarge', 'ocrPageLimit', 'ocrOmittedPages', 'noOcrText', 'noNativeText', 'ocrTooLarge', 'extractionWaiting']);

function reasonText(t: Translate | undefined, id: string | undefined, params: Record<string, string | number> | undefined, english: string | undefined): string {
  if (!t) return english || '';
  if (id === 'docxPartialLimit') return `${t('projects.view.reason.docxPartial')} ${t('projects.view.reason.limitReached')}`;
  if (id && REASON_IDS.has(id)) return t(`projects.view.reason.${id}` as MessageKey, params);
  return english || '';
}

/** The reason an attachment is stored as-is, in the interface language when `t` is given. */
export function attachmentReason(a: Reasoned | undefined, t?: Translate): string {
  if (!a?.reason && !a?.reasonId) return '';
  let id = a.reasonId, params = a.reasonParams;
  if (!id && a.reason) {
    id = LEGACY_REASONS[a.reason];
    const enc = /^Not valid UTF-8; read as (.+)\. Characters outside that encoding/.exec(a.reason);
    if (!id && enc) { id = 'encoding'; params = { encoding: enc[1] }; }
  }
  return reasonText(t, id, params, a.reason);
}

/** #770: the storage server refused the saved login (WebDAV 401/403). The server words it
 *  "storage returned 401"; this says what to do about it instead. */
const STORAGE_LOGIN_REJECTED_RE = /^storage returned (401|403)$/;
export function isStorageLoginRejected(reason: string | undefined): boolean {
  return STORAGE_LOGIN_REJECTED_RE.test(String(reason || '').trim());
}
const STORAGE_LOGIN_REJECTED_EN = 'Storage login rejected. Check your storage credentials in Settings → Diary & storage.';
function storageLoginText(t?: Translate): string {
  return t ? t('storage.refreshLoginRejected') : STORAGE_LOGIN_REJECTED_EN;
}
/** #1428: the storage failures the server names by a stable code (the source refresh, the upload),
 *  worded here in the interface language. The English is the fallback when no translator is given. */
const STORAGE_CODE_TEXT: Record<string, { key: MessageKey; en: string }> = {
  storageLoginRejected: { key: 'storage.refreshLoginRejected', en: STORAGE_LOGIN_REJECTED_EN },
  storageForbidden: { key: 'storage.refresh.forbidden', en: 'Storage refused access to this folder. Check its sharing and permissions in your storage app, then retry.' },
  storageThrottled: { key: 'storage.throttled', en: 'Your storage server is limiting sign-in attempts. Wait a little, then try again.' },
  storageTimeout: { key: 'storage.refresh.timeout', en: 'Storage did not answer in time. Try again shortly.' },
  // #1653: the web gave up finding a free numbered copy of the name (project-files uploadUnderFreeName).
  noFreeName: { key: 'upload.noFreeName', en: 'Every numbered copy of this name is already taken. Rename the file and try again.' },
  storageUnreachable: { key: 'storage.refresh.unreachable', en: 'Storage could not be reached. Check the server address and that it is online, then retry.' },
};
/** The words for a storage error code, or '' when the code is not one of those above. */
export function storageCodeText(code: unknown, t?: Translate): string {
  const entry = typeof code === 'string' ? STORAGE_CODE_TEXT[code] : undefined;
  if (!entry) return '';
  return t ? t(entry.key) : entry.en;
}
/** True when a toast message reports a rejected storage login, so it can link to Settings. */
export function mentionsStorageLogin(message: string | null | undefined, t?: Translate): boolean {
  return !!message && message.includes(storageLoginText(t));
}

/** #849: what to show for a failed upload. The server tags a refused storage login with
 *  `code: 'storageLoginRejected'`; that gets the same sentence the refresh toast uses (#770), in the
 *  interface language. Anything else keeps the server's own message. */
export function uploadFailureText(err: unknown, t?: Translate, fallback = ''): string {
  const coded = storageCodeText((err as { code?: unknown } | null)?.code, t);
  if (coded) return coded;
  const message = (err as { message?: unknown } | null)?.message;
  return typeof message === 'string' && message ? message : fallback;
}

/** A document's extraction error, in the interface language when `t` is given. */
export function documentError(d: { error?: string; errorId?: string } | undefined, t?: Translate): string {
  if (!d?.error && !d?.errorId) return '';
  if (!d.errorId && isStorageLoginRejected(d.error)) return storageLoginText(t);
  return reasonText(t, d.errorId || (d.error ? LEGACY_REASONS[d.error] : undefined), undefined, d.error);
}

/** #1864/#1865: a per-page outcome, as the server names it (document-sources.cjs notes). */
export type DocumentNote = { id: string; params?: Record<string, string | number> };

const NOTE_EN: Record<string, string> = {
  stoppedAtPage: 'stopped at page {page} ({limit})',
  ocrRetryFailed: 'pages {pages}: OCR retry failed: {reason}',
  ocrRetryEmpty: 'pages {pages}: OCR retry found no text',
  ocrRetryUnavailable: 'pages {pages}: OCR retry unavailable (no OCR service is configured)',
  ocrRetryLimit: 'pages {pages}: not retried (OCR retry limit reached)',
  ocrRetryRecovered: 'pages {pages}: recovered by an OCR retry; verify numbers against the original',
  searchableToPage: 'searchable up to page {page} so far; later pages are still being indexed',
};
const LIMIT_EN: Record<string, string> = { pages: 'page limit', text: 'text limit', error: 'read error' };
const fill = (text: string, params: Record<string, string | number>) => text.replace(/\{(\w+)\}/g, (m, k: string) => (k in params ? String(params[k]) : m));

/** One note in the interface language (English without `t`). An id this client does not know is skipped. */
export function noteText(note: DocumentNote, t?: Translate): string {
  if (!(note?.id in NOTE_EN)) return '';
  const params = { ...(note.params || {}) };
  if (note.id === 'stoppedAtPage') {
    const limit = String(params.limit || 'error');
    const word = limit in LIMIT_EN ? (t ? t(`projects.view.note.limit.${limit}` as MessageKey) : LIMIT_EN[limit]) : limit;
    params.limit = params.reason ? `${word}: ${params.reason}` : word;
  }
  return t ? t(`projects.view.note.${note.id}` as MessageKey, params) : fill(NOTE_EN[note.id], params);
}

const pageList = (pages: { number: number }[]) => pages.slice(0, 20).map(p => p.number).join(', ') + (pages.length > 20 ? '…' : '');
/** The notes of a document record, the same list the server sends with a skipped source. */
export function documentNotes(d: DocumentStatus | undefined): DocumentNote[] {
  if (!d) return [];
  const out: DocumentNote[] = [];
  if (d.stoppedAt) out.push({ id: 'stoppedAtPage', params: { page: d.stoppedAt.page, limit: d.stoppedAt.limit, ...(d.stoppedAt.error ? { reason: d.stoppedAt.error } : {}) } });
  // #1868: the text past the 200,000-character head is still being added to search.
  if (d.searchable && d.searchable.version === d.availableVersion && d.searchable.complete === false && Number.isInteger(d.searchable.page)) {
    out.push({ id: 'searchableToPage', params: { page: d.searchable.page as number } });
  }
  const pages = d.pageStatus || [];
  const failed = new Map<string, { number: number }[]>();
  for (const p of pages) if (p.retry?.outcome === 'failed') { const r = p.retry.error || 'unknown'; failed.set(r, [...(failed.get(r) || []), p]); }
  for (const [reason, list] of failed) out.push({ id: 'ocrRetryFailed', params: { pages: pageList(list), reason } });
  for (const [outcome, id] of [['empty', 'ocrRetryEmpty'], ['unavailable', 'ocrRetryUnavailable'], ['skipped', 'ocrRetryLimit'], ['recovered', 'ocrRetryRecovered']] as const) {
    const list = pages.filter(p => p.retry?.outcome === outcome);
    if (list.length) out.push({ id, params: { pages: pageList(list) } });
  }
  return out;
}

/** The server's sentence for a document waiting for its reader (#2237), in English without `t`. */
const WAITING_EN = 'Waiting for document reading to come back. The file is saved and will be read automatically.';

export function sourceStatus(file: ProjectFile, t?: Translate): string {
  const d = file.document;
  if (!d) return '';
  // #2237: the file is fine and the service that reads it is not there yet: one state, in plain words.
  // A record that still holds earlier text says so first: the queued read is for the newer upload.
  if (d.state === 'queued') return `${d.stale ? `${t ? t('projects.view.usingPreviousText') : 'Using previous text'} · ` : ''}${t ? t('projects.view.reason.extractionWaiting') : WAITING_EN}`;
  const pages = d.pages ? ` · ${d.pages} ${d.pages === 1 ? "page" : "pages"}` : '';
  const incomplete = (d.pageStatus || []).filter(p => !['native', 'blank', 'ocr'].includes(p.status));
  // #700: a 'degraded' page had no text from layout analysis, so the PDF's own text layer was used.
  // Its words are searchable, but the document is only partially extracted, never plain ready.
  const fallback = (d.pageStatus || []).filter(p => p.status === 'degraded');
  const fallbackPages = fallback.slice(0, 20).map(p => p.number).join(', ') + (fallback.length > 20 ? '…' : '');
  const partial = t ? t('projects.view.partiallyExtracted') : 'Partially extracted';
  return `${d.stale ? 'Refresh failed · using previous text' : d.state === 'failed' ? (t ? t('projects.view.notReadable') : 'Not readable') : d.state === 'partial' || fallback.length ? partial : (d.pageStatus || []).some(p => p.status === 'ocr') ? 'Text ready · OCR used; verify numbers' : 'Native text ready'}${pages}` +
    `${incomplete.length ? ' · check pages ' + incomplete.slice(0, 20).map(p => p.number).join(', ') + (incomplete.length > 20 ? '…' : '') : ''}${d.truncated ? ' · extraction/summary limited' : ''}` +
    `${fallback.length ? ' · ' + (t ? t('projects.view.reason.nativeFallback', { pages: fallbackPages }) : `pages ${fallbackPages}: layout analysis found no text, so the PDF's own text layer was used; reading order and tables there may be rough`) : ''}` +
    `${documentNotes(d).map(n => noteText(n, t)).filter(Boolean).map(text => ' · ' + text).join('')}` +
    `${d.error ? ' · ' + documentError(d, t) : ''}${d.indexing === 'pending' ? ' · indexing' : sourceChars(file) > 0 && ['unavailable', 'failed', 'partial'].includes(d.indexing || '') ? ' · search limited; page reads available for extracted text' : ''}`;
}
/** #1864/#1865: a document's skipped entry also carries its per-page outcomes as `notes`, with the server's
 *  problem line without them as `reasonBase`, so they can be worded in the interface language. */
export type SkippedSource = { folder: string; file?: string; reason: string; code?: string; retained?: boolean; reasonBase?: string; notes?: DocumentNote[] };

/** What a skipped source says: its storage code's words (#1428), else the login sentence (#770), else the reason
 *  (with its page outcomes in the interface language when the server sent them as notes). */
function skippedReasonText(s: SkippedSource, t?: Translate): string {
  const coded = storageCodeText(s.code, t) || (isStorageLoginRejected(s.reason) ? storageLoginText(t) : '');
  if (coded) return coded;
  if (t && typeof s.reasonBase === 'string' && Array.isArray(s.notes) && s.notes.length) {
    const words = s.notes.map(n => noteText(n, t)).filter(Boolean);
    if (words.length) return `${s.reasonBase.replace(/\.$/, '')}; ${words.join('; ').replace(/\.$/, '')}.`;
  }
  return s.reason;
}

export function sourceRefreshEntries(skipped: SkippedSource[], t?: Translate): string[] {
  return skipped.map(s => `${s.file || s.folder}: ${skippedReasonText(s, t)}${s.retained ? ' Previous readable text retained.' : ''}`);
}

export function sourceRefreshIssues(skipped: SkippedSource[], t?: Translate): string {
  return sourceRefreshEntries(skipped, t).join('\n');
}

/** The toast for a refresh that failed outright (#770: a rejected login says so). */
export function sourceRefreshFailure(error: unknown, t?: Translate): string {
  const coded = storageCodeText((error as { code?: unknown } | null)?.code, t);
  if (coded) return `Sources could not be refreshed — ${coded}`;
  const message = (error as { message?: unknown } | null)?.message;
  const detail = typeof message === 'string' && message ? message : 'storage unavailable';
  return `Sources could not be refreshed — ${isStorageLoginRejected(detail) ? storageLoginText(t) : detail + '.'}`;
}

/** A stable, order-independent fingerprint of a skipped-source set, used to
 * decide whether a toast is reporting something new or just repeating what
 * the person already dismissed. */
export function skippedSignature(skipped: SkippedSource[]): string {
  return skipped
    .map(s => `${s.file || s.folder}\u0000${s.reason}\u0000${s.retained ? '1' : '0'}`)
    .sort()
    .join('\u0001');
}

/** #1858: once the person dismisses a project's indexing-problems toast it stays away for the rest of the browser
 *  session (sessionStorage is per tab and per viewer). Storage that is blocked or full just means no memory. */
const DISMISSED_PREFIX = 'noevia:skipped-dismissed:';
export function skippedToastDismissed(projectId: string): boolean {
  try { return safeSession.get(DISMISSED_PREFIX + projectId) === '1'; } catch { return false; }
}
export function dismissSkippedToast(projectId: string): void {
  try { safeSession.set(DISMISSED_PREFIX + projectId, '1'); } catch { /* unavailable: it can come back */ }
}

export type SkippedToastState = { signature: string; message: string };

/**
 * Decides what, if anything, should happen to the skipped-sources toast for
 * a project given its previously-shown signature/message and the latest
 * refresh result. `show` is:
 *   - a string: the toast should be (re)displayed with this message
 *   - null: the toast should be cleared (a clean refresh followed one that
 *     had skipped entries) — but only when the error currently on screen IS
 *     that previous skipped-sources toast; an unrelated project error (e.g.
 *     a save failure) must not be wiped out by an unrelated clean sync.
 *   - undefined: no change — the same set is still skipped (already shown or
 *     dismissed) or there was nothing to report and nothing to clear.
 *
 * `currentError` is whatever is currently shown in the caller's error UI
 * (or null/empty if nothing is shown).
 */
export function resolveSkippedToast(
  prev: SkippedToastState,
  skipped: SkippedSource[],
  currentError: string | null | undefined,
  t?: Translate,
): { signature: string; message: string; show: string | null | undefined } {
  const signature = skippedSignature(skipped);
  if (!signature) {
    if (prev.signature && currentError === prev.message) return { signature: '', message: '', show: null };
    return { signature: prev.signature, message: prev.message, show: undefined };
  }
  if (signature === prev.signature) return { signature, message: prev.message, show: undefined };
  const message = sourceRefreshIssues(skipped, t);
  return { signature, message, show: message };
}

/** Why an upload that the server accepted is nevertheless not usable, or '' when it is readable.
 *  "Saved" must never be shown for a file whose text could not be read (#577). */
export function uploadUnreadableReason(result: { attachment?: { state?: string; group?: string } & Reasoned; document?: { state?: string; error?: string; errorId?: string } } | undefined, t?: Translate): string {
  const a = result?.attachment, d = result?.document;
  const label = t ? t('projects.view.notReadable') : 'Not readable';
  if (d?.state === 'failed') return `${label}${d.error || d.errorId ? ' · ' + documentError(d, t) : ''}`;
  if (a && a.state === 'stored' && (a.group === 'Text' || a.group === 'Documents')) return `${label} · ${attachmentReason(a, t) || (t ? t('projects.view.reason.noText') : 'the original is kept, but no text could be read from it')}`;
  return '';
}

/** #2237: an upload the server kept but could not read yet because the reading service was away, or ''. It is
 *  not a failure: the file is read when the service is back. */
export function uploadWaitingReason(result: { document?: { state?: string } } | undefined, t?: Translate): string {
  return result?.document?.state === 'queued' ? (t ? t('projects.view.reason.extractionWaiting') : WAITING_EN) : '';
}

/** Mirrors server/source-readability.cjs: an original whose text could not be read (#586). It is kept
 *  and downloadable but is not a text source, so it is listed apart and never counted. */
export function isUnreadableSource(file: ProjectFile): boolean {
  const a = file.attachment, d = file.document;
  if (a && a.state === 'stored' && (a.group === 'Text' || a.group === 'Documents')) return true;
  // #1879: a failed document is unreadable only when its text is known to be empty. A file that carries
  // neither its text nor a length (a copy not yet refreshed from the list) is unknown, not empty; reading
  // unknown as empty moved the file between the counted and uncounted lists as the data settled.
  if (!(d && d.state === 'failed')) return false;
  if (typeof file.content === 'string') return !file.content.trim();
  return typeof file.chars === 'number' ? file.chars <= 0 : false;
}

/** #1879: what the Sources header counts and what the list shows, from one place. `counted` is every
 *  readable source (each row of the groups, including partial and still-processing ones, plus earlier
 *  image uploads); `notReadable` rows sit in their own list and are not counted. */
export function sourceCounts(project: { files: ProjectFile[]; assets?: { sourceName?: string }[] }): { counted: number; notReadable: number; rows: number } {
  const readable = project.files.filter((f) => !isUnreadableSource(f));
  const counted = readable.length + (project.assets || []).filter((a) => !a.sourceName).length;
  const notReadable = project.files.length - readable.length;
  return { counted, notReadable, rows: counted + notReadable };
}

/** #1806: a source's text length: the server lists it as `chars` (the text is fetched per source). */
export function sourceChars(file: Pick<ProjectFile, 'content' | 'chars'>): number {
  return typeof file.content === 'string' ? file.content.length : typeof file.chars === 'number' ? file.chars : 0;
}

/** The stage line of an upload (#1451), in the interface language for the stages this client words itself.
 *  A stage the server worded (its own job stage) is shown as it sent it. */
export function uploadStageText(t: Translate, value: UploadProgress): string {
  if (!value.stageKey) return value.stage;
  return value.stageKey === 'saved' ? t('projects.view.saved') : t(`composer.upload.stage.${value.stageKey}` as MessageKey);
}
