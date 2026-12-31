import { apiFetch } from '../../shared/api';
import { registerSaveClearer } from '../data/streaming-state';
import { stripUnsafeNameChars } from './storage-picker-model';

// A file of this server is fetched by the page and saved from there, never by a link with `download`. WebKit, which is every browser on an iPhone, sends such a press without
// `Origin` and without `Sec-Fetch-Site`, and the server refuses a request with his cookie that says neither. The page's own fetch says where it comes from.
// tests/client/v2-save-links.test.cjs keeps such a link from coming back.

/** The whole file is in this page's memory until it is saved, and a phone ends a page that takes too much. Nothing the server keeps is this large as it is set up: 25 MB a file, 60 MB
 *  a PDF, 96 MB one that came from his storage. */
export const LARGEST = 128 * 1024 * 1024;

/** `lost`: it didn't arrive, and can be asked for again. `large`: it is over the limit, and wasn't fetched. */
export type NoFile = 'lost' | 'large';
export class NotFetched extends Error {
  /** `size`: 0 when only the limit is known. */
  constructor(readonly why: NoFile, readonly size = 0) { super(why); }
}

/** What may keep its type. Anything else is saved as bytes: a page that opened from here would have this app's own origin. */
const KEEPS = /^(image\/(png|jpeg|webp|gif)|application\/pdf|text\/(plain|markdown|csv)|application\/json)\s*(;|$)/i;

/** The name in `Content-Disposition`, as the server writes it: `filename*=UTF-8''…`, or `filename="…"`. */
export function nameIn(disposition: string | null): string | null {
  const coded = /filename\*=UTF-8''([^;]+)/i.exec(disposition ?? '')?.[1];
  let name = /filename="([^"]+)"/i.exec(disposition ?? '')?.[1] ?? '';
  if (coded) { try { name = decodeURIComponent(coded.trim()); } catch { /* the plain one, if there is one */ } }
  return stripUnsafeNameChars(name.split(/[/\\]/).pop() ?? '').trim() || null;
}

/** All of it, read piece by piece when the server didn't say how large it is: never more than the limit. */
async function bytesOf(res: Response): Promise<Blob> {
  if (!res.body) return res.blob();
  const reader = res.body.getReader(), pieces: BlobPart[] = [];
  for (let size = 0; ;) {
    const { done, value } = await reader.read();
    if (done) return new Blob(pieces);
    size += value.byteLength;
    if (size > LARGEST) { void reader.cancel().catch(() => undefined); throw new NotFetched('large'); }
    pieces.push(value);
  }
}

/** The file at `url`, one of this server's own addresses. `named` is only for one that the server gives no name. */
export async function fetchFile(url: string, named: string, signal?: AbortSignal): Promise<{ blob: Blob; name: string }> {
  const res = await apiFetch(url, { cache: 'no-store', signal });
  const told = res.headers.get('content-encoding') ? null : res.headers.get('content-length'), size = Number(told);
  if (!res.ok || size > LARGEST) {
    void res.body?.cancel().catch(() => undefined);
    throw res.ok ? new NotFetched('large', size) : new NotFetched('lost');
  }
  const type = res.headers.get('content-type') ?? '', bytes = told && size >= 0 ? await res.blob() : await bytesOf(res);
  return { blob: new Blob([bytes], { type: KEEPS.test(type) ? type : 'application/octet-stream' }), name: nameIn(res.headers.get('content-disposition')) ?? named };
}

/** What a sign-out ends, wherever the button stood: a file that is on its way, and one that is here and waits for a second press. */
export const untilSignOut = new Set<() => void>();
registerSaveClearer(() => { const all = [...untilSignOut]; untilSignOut.clear(); for (const end of all) end(); });
