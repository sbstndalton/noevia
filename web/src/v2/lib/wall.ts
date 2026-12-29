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
/** A place in the page itself, or the picture of a drawing's own <image>: only SVG's, for in MathML the same name is a link. */
const inside = (e: Element, to: string) => to.trim().startsWith('#') || (e.namespaceURI === 'http://www.w3.org/2000/svg' && /^(image|feimage)$/i.test(e.localName) && /^\s*data:image\//i.test(to));
/** One round of every rule; says whether there was anything to take away. */
function cleaned(doc: Document): boolean {
  let any = false;
  for (const e of doc.querySelectorAll(NEVER)) { e.remove(); any = true; }
  for (const e of doc.querySelectorAll('*')) {
    if (/^(set|animate)$/i.test(e.localName) && /^\s*$|href/i.test(e.getAttribute('attributeName') ?? '')) { e.remove(); any = true; continue; }
    for (const a of [...e.attributes]) if (a.name === 'ping' || (/^(?:xlink:)?href$/i.test(a.name) && !inside(e, a.value))) { e.removeAttributeNode(a); any = true; }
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

/** What draws; a test has no canvas and puts its own here. Throws when the browser can't, or won't give the points back. */
export const easel = {
  paint: async (svg: string, w: number, h: number): Promise<string> => {
    const image = new Image();
    image.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
    await image.decode();
    const canvas = document.createElement('canvas');
    canvas.width = w; canvas.height = h;
    const pen = canvas.getContext('2d');
    if (!pen) throw new Error('no canvas');
    pen.drawImage(image, 0, 0, w, h);
    return canvas.toDataURL('image/png');
  },
};

/** What is shown of a drawing is a photograph of it: points in a PNG, drawn once from an image that is never in the page. So nothing of hers is in what he sees, whatever he
    or the browser does with it, and there is no rule for cleaning that something could get around. A drawing that moves stands still. When it can't be drawn it is null, and
    never the drawing itself. (An address in `data:`, for the app's own policy lets no picture come from `blob:`.) */
export async function asPicture(code: string, sharp = globalThis.devicePixelRatio): Promise<string | null> {
  try {
    const doc = new DOMParser().parseFromString(sourceOf(code), 'image/svg+xml'), svg = doc.documentElement;
    if (svg.localName !== 'svg' || doc.querySelector('parsererror')) return null;
    const { w, h, own } = pointsOf(svg.getAttribute('width'), svg.getAttribute('height'), svg.getAttribute('viewBox'), sharp);
    if (!svg.hasAttribute('viewBox')) svg.setAttribute('viewBox', `0 0 ${own.w} ${own.h}`);
    svg.setAttribute('width', String(w)); svg.setAttribute('height', String(h));
    const png = await easel.paint(new XMLSerializer().serializeToString(svg), w, h);
    return png.startsWith('data:image/png;base64,') ? png : null;
  } catch { return null; }
}
