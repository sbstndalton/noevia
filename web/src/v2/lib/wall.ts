// The wall around a preview of what Novie wrote (Security, Dec 28, 2026). HTML and SVG of hers never stand in our own page: they are drawn in a frame with an origin
// of its own, which has no cookies, no storage and no way to this app, and whose policy lets it load and send nothing.
/** More than this is not drawn: a huge page can hold up the whole tab. */
export const MOST = 512 * 1024;
export type Drawable = 'page' | 'drawing';

/** Where the drawing itself begins, after an XML line, a doctype and any comments; -1 when it is no drawing. A walk, not one pattern: many comments would make that crawl. */
function drawingAt(code: string): number {
  for (let at = 0; ;) {
    while (/\s|\uFEFF/.test(code.charAt(at))) at += 1;
    if (/^<svg[\s/>]/i.test(code.slice(at, at + 5))) return at;
    const end = code.startsWith('<!--', at) ? '-->' : code.startsWith('<?', at) ? '?>' : /^<!doctype\s+svg\b/i.test(code.slice(at, at + 40)) ? '>' : null, to = end === null ? -1 : code.indexOf(end, at);
    if (end === null || to < 0) return -1;
    at = to + end.length;
  }
}

/** What a block of code can be shown as, by its language or, without one, by how it begins. */
export function drawable(code: string, lang: string): Drawable | null {
  const l = lang.trim().toLowerCase().split(/[\s{]/)[0] ?? '', begins = code.trimStart().slice(0, 200).toLowerCase();
  if (!code.trim() || code.length > MOST) return null;
  if (l === 'svg' || ((l === '' || l === 'xml') && drawingAt(code) >= 0)) return 'drawing';
  if (l === 'html' || l === 'htm' || l === 'xhtml' || (l === '' && /^(<!doctype html|<html[\s>])/.test(begins))) return drawingAt(code) >= 0 ? 'drawing' : 'page';
  return null;
}

/** Nothing from anywhere, no scripts, no forms. Several policies only ever add up to a stricter one, so nothing in her page can loosen it. */
export const POLICY = "default-src 'none'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; media-src data: blob:; base-uri 'none'; form-action 'none'";
/** What the policy has no say over: a <link> can open a connection without asking for anything, and frames, templates and rules of her own could bring one back in. They go,
    and links lead nowhere but inside the page: on any element (MathML has them everywhere), nor may an animation write one. Nothing that could be seen behind the wall is lost. */
const NEVER = 'link, meta, base, script, iframe, frame, object, embed, template, portal, fencedframe';
/** A picture stays only when its address says that it is one of these, and they are only points. A browser reads an address without regard to letters' case, spaces and line
    breaks, so this does too. */
const bare = (to: string) => [...to].filter((c) => c > ' ').join('');
const onlyPoints = (to: string) => /^data:image\/(?:png|jpe?g|gif|webp|avif)[;,]/i.test(bare(to));
/** What a film or a sound of hers may play. */
const onlyPlays = (e: Element, to: string) => /^(?:audio|video|source)$/i.test(e.localName) && /^data:(?:audio|video)\/[\w.-]+[;,]/i.test(bare(to));
/** Every address in a `srcset`, taken apart as a browser does; one bad one and all of it goes. */
const allPoints = (set: string) => [...set.matchAll(/[\s,]*(\S*[^\s,])(?:,+|\s*[^,]*,?)/g)].every((m) => onlyPoints(m[1]!));
/** A place in the page itself, or the picture of a drawing's own <image>: only SVG's, for in MathML the same name is a link. */
const inside = (e: Element, to: string) => to.trim().startsWith('#') || (e.namespaceURI === 'http://www.w3.org/2000/svg' && /^(image|feimage)$/i.test(e.localName) && onlyPoints(to));
/** The addresses a picture can have. What isn't points could not be loaded anyway, and a drawing inside a page has no other way to be shown. */
const kept = (e: Element, { name, value }: Attr) => (/^(?:xlink:)?href$/i.test(name) ? inside(e, value) : /^srcset$/i.test(name) ? allPoints(value) : /^src$/i.test(name) ? onlyPoints(value) || onlyPlays(e, value) : /^(?:poster|background)$/i.test(name) ? onlyPoints(value) : name !== 'ping');
/** One round of every rule; says whether there was anything to take away. */
function cleaned(doc: Document): boolean {
  let any = false;
  for (const e of doc.querySelectorAll(NEVER)) { e.remove(); any = true; }
  for (const e of doc.querySelectorAll('*')) {
    if (/^(set|animate)$/i.test(e.localName) && /^\s*$|href/i.test(e.getAttribute('attributeName') ?? '')) { e.remove(); any = true; continue; }
    for (const a of [...e.attributes]) if (!kept(e, a)) { e.removeAttributeNode(a); any = true; }
  }
  return any;
}
/** Written out and read again, a crooked page can hold what it didn't before: again until a round finds nothing, and after five it isn't shown. */
function still(code: string): string {
  let out = code;
  for (let round = 0; round < 6; round += 1) {
    const doc = new DOMParser().parseFromString(out, 'text/html'), any = cleaned(doc);
    if (!any && round > 0) return out;
    out = doc.documentElement.outerHTML;
  }
  return '<html><body></body></html>';
}
/** The page is begun by us, with the policy first; hers comes after it. */
export const walled = (code: string): string => `<!doctype html><html><head><meta http-equiv="Content-Security-Policy" content="${POLICY}"><meta http-equiv="x-dns-prefetch-control" content="off"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"></head>${still(code)}`;

/** The drawing as she wrote it, with what a browser needs to draw it. It never enters the page: it is only what `asPicture` draws from. */
export function sourceOf(code: string): string {
  const at = drawingAt(code), tag = at < 0 ? '' : /^<svg(?:"[^"]*"|'[^']*'|[^>"'])*>/i.exec(code.slice(at))?.[0] ?? '';
  // without its namespace on the drawing itself (a part inside may have one of its own) a browser draws nothing
  const whole = tag && !/\sxmlns\s*=/.test(tag) ? `${code.slice(0, at + 4)} xmlns="http://www.w3.org/2000/svg"${code.slice(at + 4)}` : code;
  return whole.trimStart();
}

/** The room a drawing is shown in at most, the size of one that names none, how sharp, and the most points it may have: a phone's canvas ends at 16 million. */
const ROOM = { w: 1200, h: 860 }, NO_SIZE = { w: 800, h: 600 }, SHARP = 3, POINTS = 8_000_000, SIDE = 8192;
const plain = (v: string | null): number => { const n = /^\s*(\d*\.?\d+(?:e\d+)?)\s*(?:px)?\s*$/i.exec(v ?? ''); return n ? Number(n[1]) : 0; };
/** Its own proportions (its size, or its viewBox), as large as the room allows, and never more points than that. */
export function pointsOf(width: string | null, height: string | null, viewBox: string | null, sharp: number): { w: number; h: number; own: { w: number; h: number } } {
  const [, , vw = 0, vh = 0] = (viewBox ?? '').trim().split(/[\s,]+/).map(Number), box = vw > 0 && vh > 0 && Number.isFinite(vw * vh) ? { w: vw, h: vh } : null;
  let w = plain(width), h = plain(height);
  if (box) { if (w && !h) h = w * box.h / box.w; else if (h && !w) w = h * box.w / box.h; }
  const own = w > 0 && h > 0 && Number.isFinite(w * h) ? { w, h } : box ?? NO_SIZE;
  const by = Math.min(ROOM.w / own.w, ROOM.h / own.h) * Math.min(SHARP, Math.max(1, sharp || 1)), to = { w: own.w * by, h: own.h * by };
  const less = Math.min(1, Math.sqrt(POINTS / (to.w * to.h)), SIDE / to.w, SIDE / to.h);
  return { w: Math.max(1, Math.floor(to.w * less)), h: Math.max(1, Math.floor(to.h * less)), own };
}

/** What the finished points are like: nothing at all, one colour from side to side, and a number that is another one as soon as a point is. */
export interface Seen { clear: boolean; one: boolean; sum: number }
/** Every point, in strips, so that a phone needn't hold them twice. The outermost two may be blended with nothing and don't count for the colour. */
function lookAt(pen: CanvasRenderingContext2D, w: number, h: number): Seen {
  const EDGE = w > 8 && h > 8 ? 2 : 0, ROWS = 256;
  let clear = true, one = true, sum = 0x811c9dc5, first: number | null = null;
  for (let top = 0; top < h; top += ROWS) {
    const rows = Math.min(ROWS, h - top), points = new Uint32Array(pen.getImageData(0, top, w, rows).data.buffer);
    for (let i = 0; i < points.length; i += 1) {
      const p = points[i]!, x = i % w, y = top + (i - x) / w;
      sum = Math.imul(sum ^ p, 0x01000193);
      if (p) clear = false;
      if (!one || x < EDGE || y < EDGE || x >= w - EDGE || y >= h - EDGE) continue;
      if (first === null) first = p; else if (p !== first) one = false;
    }
  }
  return { clear, one, sum };
}

/** What draws; a test has no canvas and puts its own here. Both throw when the browser can't, or won't give the points back. */
export const easel = {
  load: async (svg: string): Promise<HTMLImageElement> => {
    const image = new Image();
    image.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
    await image.decode();
    return image;
  },
  /** The PNG, when what came out is `good`. */
  paint: async (image: HTMLImageElement, w: number, h: number, good: (seen: Seen) => boolean): Promise<string | null> => {
    const canvas = document.createElement('canvas');
    try {
      canvas.width = w; canvas.height = h;
      const pen = canvas.getContext('2d', { willReadFrequently: true });
      if (!pen) throw new Error('no canvas');
      pen.drawImage(image, 0, 0, w, h);
      return good(lookAt(pen, w, h)) ? canvas.toDataURL('image/png') : null;
    } finally { canvas.width = 0; canvas.height = 0; } // an iPhone keeps the memory of a canvas for long otherwise
  },
  rest: (ms: number): Promise<void> => new Promise((r) => { setTimeout(r, ms); }),
};
const PART = 'rect, circle, ellipse, line, polyline, polygon, path, text, image, use, foreignObject', UNSEEN = 'defs, clipPath, mask, symbol, pattern, marker', TRIES = 5;

/** What is shown of a drawing is a photograph of it: points in a PNG, drawn once from an image that is never in the page. So nothing of hers is in what he sees, whatever he
    or the browser does with it, and there is no rule for cleaning that something could get around. When there is none it is null, and never the drawing itself. (An address
    in `data:`, for the app's own policy lets no picture come from `blob:`.)
    A drawing that moves stands still, at its beginning. When nothing is to be seen there (it fades in), there is no photograph: an empty sheet would say that she drew
    nothing. A part that only comes later can't be told from one that isn't there. Some browsers draw before the pictures inside a drawing are ready: it is compared with
    the same without them, tried again, and given up when they don't come. */
export async function asPicture(code: string, sharp = globalThis.devicePixelRatio): Promise<string | null> {
  try {
    const doc = new DOMParser().parseFromString(sourceOf(code), 'image/svg+xml'), svg = doc.documentElement;
    if (svg.localName !== 'svg' || doc.querySelector('parsererror')) return null;
    const { w, h, own } = pointsOf(svg.getAttribute('width'), svg.getAttribute('height'), svg.getAttribute('viewBox'), sharp);
    if (!svg.hasAttribute('viewBox')) svg.setAttribute('viewBox', `0 0 ${own.w} ${own.h}`);
    svg.setAttribute('width', String(w)); svg.setAttribute('height', String(h));
    const words = () => new XMLSerializer().serializeToString(svg), whole = words();
    const parts = [...svg.querySelectorAll(PART)].filter((e) => !e.closest(UNSEEN)).length, pictures = svg.querySelectorAll('image, feImage');
    let without: number | null = null;
    if (pictures.length) {
      for (const p of pictures) p.remove();
      await easel.paint(await easel.load(words()), w, h, (seen) => { without = seen.sum; return false; });
    }
    const image = await easel.load(whole);
    for (let n = 1; n <= TRIES; n += 1) {
      let missing = false;
      const png = await easel.paint(image, w, h, (seen) => { missing = seen.sum === without; return !missing && !seen.clear && !(seen.one && parts > 1); });
      if (png !== null) return png.startsWith('data:image/png;base64,') ? png : null;
      if (!missing) return null;
      await easel.rest(100 * n);
    }
    return null;
  } catch { return null; }
}
