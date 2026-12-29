// Nothing the page asks for waits for ever: a line can hang without breaking (a phone that changes networks), and neither the browser nor the app's own fetch ever gives up on it.

export type Later = (fn: () => void, ms: number) => () => void;
export const realLater: Later = (fn, ms) => { const timer = setTimeout(fn, ms); return () => clearTimeout(timer); };
/** The server gives up on her door after 30 seconds, and may need that twice. An answer that hasn't begun by then is none. */
export const ASK_MS = 45_000;
/** What has begun may take its time: a long stretch of the talk is 4 MB at most, and a phone on the road is slow. */
export const BODY_MS = 300_000;

/** Not longer than that. Then `late` is thrown and the request given up, whatever the browser still waits for. */
export async function within<T>(ms: number, stop: AbortController, work: () => Promise<T>, later: Later, late: () => Error): Promise<T> {
  let off = () => {};
  const over = new Promise<never>((_, no) => { off = later(() => { stop.abort(); no(late()); }, ms); });
  over.catch(() => undefined);
  try { return await Promise.race([work(), over]); } finally { off(); }
}

/** All of a file, for as long as its bytes keep coming: a large one over a slow phone line is healthy, a line that says nothing for ASK_MS is not. More than `most` is given up. */
export async function arrived(res: Response, most: number, stop: AbortController, later: Later, late: () => Error): Promise<Uint8Array<ArrayBuffer>> {
  const parts: Uint8Array[] = [], reader = res.body?.getReader();
  let size = 0;
  for (; reader;) {
    const { done, value } = await within(ASK_MS, stop, () => reader.read(), later, late);
    if (done) break;
    parts.push(value);
    size += value.length;
    if (size > most) { stop.abort(); throw late(); }
  }
  const all = new Uint8Array(size);
  let at = 0;
  for (const part of parts) { all.set(part, at); at += part.length; }
  return all;
}

type Fetch = (path: string, init?: RequestInit) => Promise<Response>;
/** The same request with both limits, for short answers: the whole body is there when it comes back. */
export const limited = (fetch: Fetch, later: Later = realLater): Fetch => async (path, init) => {
  const stop = new AbortController(), late = () => new TypeError('no answer');
  const res = await within(ASK_MS, stop, () => fetch(path, { ...init, signal: stop.signal }), later, late);
  const text = await within(BODY_MS, stop, () => res.text(), later, late);
  return new Response(res.status === 204 || res.status === 304 ? null : text, { status: res.status, statusText: res.statusText, headers: res.headers });
};
