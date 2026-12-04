// web#307: a web search tool answers with JSON ({ results: [{ url, title, content }] }), sometimes after a one-line note that the server
// shortened it ("[compacted: ...]"). Shown raw, its addresses are plain text a phone cannot open. This reads that shape into a short list of
// links; anything else (another tool, text, JSON that does not parse) gives null and the card shows the raw text as before.

export interface SearchResult { url: string; title: string; host: string; snippet: string }

/** At most this many pages are listed in a tool card. */
export const SEARCH_RESULTS_MAX = 8;
const SNIPPET_MAX = 160;

const text = (v: unknown): string => (typeof v === 'string' ? v.replace(/\s+/g, ' ').trim() : '');

export function parseSearchResults(raw: string | undefined): SearchResult[] | null {
  if (typeof raw !== 'string') return null;
  const start = raw.indexOf('{');
  if (start < 0) return null;
  let parsed: unknown;
  try { parsed = JSON.parse(raw.slice(start)); } catch { return null; }
  const list = parsed && typeof parsed === 'object' ? (parsed as { results?: unknown }).results : undefined;
  if (!Array.isArray(list)) return null;
  const out: SearchResult[] = [];
  const seen = new Set<string>();
  for (const item of list) {
    if (!item || typeof item !== 'object') continue;
    const rec = item as Record<string, unknown>;
    let url: URL;
    try { url = new URL(text(rec.url)); } catch { continue; }
    if (url.protocol !== 'https:' && url.protocol !== 'http:') continue;
    if (seen.has(url.href)) continue;
    seen.add(url.href);
    const host = url.hostname.replace(/^www\./, '');
    const snippet = text(rec.content ?? rec.snippet).replace(/^#+\s*/, '');
    out.push({ url: url.href, title: text(rec.title) || host, host, snippet: snippet.length > SNIPPET_MAX ? `${snippet.slice(0, SNIPPET_MAX - 1).trimEnd()}…` : snippet });
    if (out.length === SEARCH_RESULTS_MAX) break;
  }
  return out.length ? out : null;
}
