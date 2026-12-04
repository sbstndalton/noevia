// #2601: the sidebar search says it finds "chats, projects and pages" (and, web#297 R4-5, the Spaces themselves by name). The server searches a Space's pages
// (`GET /api/spaces/{id}/pages?q=`, title and text, case-folded) but has no search across every Space, so the
// client asks each of the person's first few Spaces for its best matches and merges them. Bounded on purpose:
// a query costs at most one list call plus PAGE_SEARCH_SPACES page calls, PAGE_SEARCH_PARALLEL at a time.
import { listPages, listSpaces } from './spaces-api';
import type { PageList, SpaceList } from './spaces-api';

export const PAGE_SEARCH_SPACES = 20;
export const PAGE_SEARCH_PER_SPACE = 5;
export const PAGE_SEARCH_MAX = 15;
export const PAGE_SEARCH_PARALLEL = 4;

export interface PageHit { spaceId: string; spaceName: string; pageId: string; title: string }
/** A Space whose own name holds the query (web#297 R4-5): read from the list the page search already has, so it costs no request. */
export interface SpaceHit { spaceId: string; name: string }
export interface PageSearch {
  hits: PageHit[];
  /** Spaces whose name matches, in the list's order (every Space, not only the ones asked for pages). */
  spaces: SpaceHit[];
  /** True when something may be missing: more Spaces than were asked, a Space with more matches than were kept, a Space that did not answer. */
  incomplete: boolean;
}
export interface PageSearchApi {
  listSpaces: (signal?: AbortSignal) => Promise<SpaceList>;
  listPages: (spaceId: string, opts: { q: string; limit: number; signal?: AbortSignal }) => Promise<PageList>;
}

/** Pages whose title or text holds `query`, newest Space order kept, each Space's own order kept. A Space that does not answer
 *  is skipped (and makes the result incomplete); a failed Space list rejects, so the caller shows no pages rather than guess. */
export async function searchSpacePages(query: string, signal?: AbortSignal, api: PageSearchApi = { listSpaces, listPages }): Promise<PageSearch> {
  const { spaces } = await api.listSpaces(signal);
  const folded = query.trim().toLocaleLowerCase();
  const named = folded ? spaces.filter((s) => s.name.toLocaleLowerCase().includes(folded)).slice(0, PAGE_SEARCH_MAX).map((s) => ({ spaceId: s.id, name: s.name })) : [];
  const asked = spaces.slice(0, PAGE_SEARCH_SPACES);
  let incomplete = spaces.length > asked.length;
  const answers: ({ list: PageList } | null)[] = new Array(asked.length).fill(null);
  let next = 0;
  const worker = async () => {
    while (next < asked.length) {
      const index = next++;
      try { answers[index] = { list: await api.listPages(asked[index].id, { q: query, limit: PAGE_SEARCH_PER_SPACE, signal }) }; }
      catch { if (signal?.aborted) throw new DOMException('Aborted', 'AbortError'); }
    }
  };
  await Promise.all(Array.from({ length: Math.min(PAGE_SEARCH_PARALLEL, asked.length) }, worker));
  const hits: PageHit[] = [];
  asked.forEach((space, index) => {
    const answer = answers[index];
    if (!answer) { incomplete = true; return; }
    if (answer.list.truncated) incomplete = true;
    for (const page of answer.list.pages) hits.push({ spaceId: space.id, spaceName: space.name, pageId: page.id, title: page.title });
  });
  if (hits.length > PAGE_SEARCH_MAX) incomplete = true;
  return { hits: hits.slice(0, PAGE_SEARCH_MAX), spaces: named, incomplete };
}

export const SPACE_LIST_KEEP_MS = 60_000;
export interface PageSearchSession {
  search: (query: string, signal?: AbortSignal) => Promise<PageSearch>;
  /** Forget the kept Space list (the search closed). */
  clear: () => void;
}

/** One open sidebar search (#2617): the Space list is asked once and kept for a minute or until `clear`, so refining a query costs
 *  only the page requests. A failed list is not kept. The list request is shared, so it is not tied to one query's `signal`; each
 *  caller still stops waiting when its own signal aborts. */
export function createPageSearchSession(api: PageSearchApi = { listSpaces, listPages }, now: () => number = Date.now): PageSearchSession {
  let kept: { at: number; list: Promise<SpaceList> } | null = null;
  const spacesFor = (signal?: AbortSignal): Promise<SpaceList> => {
    if (!kept || now() - kept.at >= SPACE_LIST_KEEP_MS) {
      const list = api.listSpaces();
      const entry = { at: now(), list };
      kept = entry;
      list.catch(() => { if (kept === entry) kept = null; });
    }
    const list = kept.list;
    if (!signal) return list;
    if (signal.aborted) return Promise.reject(new DOMException('Aborted', 'AbortError'));
    return new Promise<SpaceList>((resolve, reject) => {
      const stop = () => reject(new DOMException('Aborted', 'AbortError'));
      signal.addEventListener('abort', stop, { once: true });
      list.then(resolve, reject).finally(() => signal.removeEventListener('abort', stop));
    });
  };
  return {
    search: (query, signal) => searchSpacePages(query, signal, { listSpaces: spacesFor, listPages: api.listPages }),
    clear: () => { kept = null; },
  };
}
