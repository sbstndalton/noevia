// Where words stand on the page, so that no dot behind a letter is ever stronger than the letter allows (dust.ts). Measured when the page changes, not when it scrolls: what
// scrolls is kept in the talk's own measure, and only the place of the talk is read for each drawing.
export type Box = readonly [left: number, top: number, right: number, bottom: number];
/** So much around a line belongs to it: more than half a dot. */
const ACROSS = 4, UP = 2;

/** Boxes, looked up by the row a dot is in using a dense array instead of a Map for fast per-frame lookups. */
class Rows {
  private rows: (number[] | undefined)[] = [];
  private minY = 0;
  private maxY = -1;
  constructor(readonly boxes: readonly Box[]) {
    if (!boxes.length) return;
    let lo = Infinity, hi = -Infinity;
    for (const [, t, , b] of boxes) {
      const y0 = Math.floor(t - UP), y1 = Math.ceil(b + UP);
      if (y0 < lo) lo = y0;
      if (y1 > hi) hi = y1;
    }
    this.minY = lo; this.maxY = hi;
    this.rows = new Array<number[] | undefined>(Math.max(0, hi - lo + 1));
    for (const [l, t, r, b] of boxes) {
      const y0 = Math.floor(t - UP), y1 = Math.ceil(b + UP), x0 = l - ACROSS, x1 = r + ACROSS;
      for (let y = y0; y <= y1; y++) {
        const idx = y - lo, row = this.rows[idx];
        if (row) row.push(x0, x1);
        else this.rows[idx] = [x0, x1];
      }
    }
  }
  row(y: number): readonly number[] | undefined {
    const ry = Math.round(y);
    if (ry < this.minY || ry > this.maxY) return undefined;
    return this.rows[ry - this.minY];
  }
  at(x: number, y: number): boolean {
    const row = this.row(y);
    if (row) for (let i = 0; i < row.length; i += 2) if (x >= row[i] && x <= row[i + 1]) return true;
    return false;
  }
  overlaps(x: number, y: number, padX: number, padY: number): boolean {
    if (!this.rows.length) return false;
    const y0 = Math.floor(y - padY), y1 = Math.ceil(y + padY);
    if (!(y0 <= y1)) return false;
    for (let ry = y0; ; ry += 4) {
      const row = this.row(Math.min(ry, y1));
      if (row) for (let i = 0; i < row.length; i += 2) if (x + padX >= row[i] && x - padX <= row[i + 1]) return true;
      if (!(ry < y1)) break;
    }
    return false;
  }
}

export class Words {
  private still = new Rows([]); private talk = new Rows([]);
  private view = { top: 0, bottom: 0 };
  private at = 0;
  /** How far the talk is scrolled. */
  constructor(private readonly scrolled: () => number = () => 0) {}
  /** `still`: what doesn't scroll. `talk`: as if it were scrolled to its top. `view`: the part of the page the talk is seen in. False: nothing is another than before. */
  set(still: readonly Box[], talk: readonly Box[], view: { top: number; bottom: number }): boolean {
    if (JSON.stringify([still, talk, view]) === JSON.stringify([this.still.boxes, this.talk.boxes, this.view])) return false;
    this.still = new Rows(still); this.talk = new Rows(talk); this.view = view;
    return true;
  }
  /** Once for each drawing. */
  look(): void { this.at = this.scrolled(); }
  private inView(y: number): boolean { return y >= this.view.top - UP && y <= this.view.bottom + UP; }
  behind(x: number, y: number): boolean { return this.still.at(x, y) || (this.inView(y) && this.talk.at(x, y + this.at)); }
  /** Whether a word is within `(padX, padY)` px beyond the default `(ACROSS, UP)` margin of `(x, y)` (for larger Saturn beads and anti-aliasing halos). */
  near(x: number, y: number, padX = 0, padY = 0): boolean {
    return this.still.overlaps(x, y, padX, padY) || (y + padY >= this.view.top - UP && y - padY <= this.view.bottom + UP && this.talk.overlaps(x, y + this.at, padX, padY));
  }
  /** Whether a word stands anywhere in this row. */
  inLine(y: number, left = -Infinity, right = Infinity): boolean {
    const over = (row?: readonly number[]) => { if (row) for (let i = 0; i < row.length; i += 2) if (row[i + 1] > left && row[i] < right) return true; return false; };
    return over(this.still.row(y)) || (this.inView(y) && over(this.talk.row(y + this.at)));
  }
  /** x where no word is near; else left of all that stands there. */
  beside(x: number, y: number, from = -Infinity, to = Infinity): number {
    let left = Infinity, near = false; // only what stands between `from` and `to`, where the picture lies: past a menu at its side is no place
    for (let dy = -16; dy <= 16; dy += 4) for (const row of [this.still.row(y + dy), this.inView(y + dy) ? this.talk.row(y + dy + this.at) : undefined]) for (let i = 0; row && i < row.length; i += 2) if (row[i + 1] > from && row[i] < to) { left = Math.min(left, row[i]); near ||= x >= row[i] - 4 && x <= row[i + 1] + 4; }
    return near ? Math.max(6, from + 6, left - 4) : x;
  }
  /** Where the words begin, from `from` down; null: there are none. Only between `left` and `right`, where the picture lies: a menu or a list at its side doesn't lie over it. */
  begin(from: number, left = -Infinity, right = Infinity): number | null {
    let first = Infinity; const over = (l: number, r: number) => r > left && l < right;
    for (const [l, t, r, b] of this.still.boxes) if (b > from + 8 && over(l, r)) first = Math.min(first, Math.max(from, t));
    for (const [l, t, r, b] of this.talk.boxes) if (b - this.at > from + 8 && t - this.at < this.view.bottom && over(l, r)) first = Math.min(first, Math.max(from, t - this.at));
    return Number.isFinite(first) ? first : null;
  }
}

/** What has a ground of its own covers the dots anyway; it counts so that the dot of her question is never under it. */
const SOLID = '[data-novie-ask], [data-sky-solid], [data-sky-glass], .msg-u, .nt-told, .nt-new-key > *, .nt-made > li, .nt-thing-card, .nt-picture, .nt-queue li, .nt-below button';
function boxesIn(root: Element, x: number, y: number, seen: (top: number, bottom: number) => boolean): Box[] {
  const out: Box[] = [], add = (r: DOMRect) => { if (r.width > 2 && r.height > 2 && seen(r.top, r.bottom)) out.push([Math.round(r.left - x), Math.round(r.top - y), Math.round(r.right - x), Math.round(r.bottom - y)]); };
  const hiddenCache = new Map<Element, boolean>();
  const isHidden = (el: Element): boolean => {
    const cached = hiddenCache.get(el);
    if (cached !== undefined) return cached;
    if (el.classList?.contains('sr-only') || (el === root && el.closest?.('.sr-only'))) { hiddenCache.set(el, true); return true; }
    const r = el.getBoundingClientRect();
    if (r.width <= 1 && r.height <= 1 && typeof getComputedStyle === 'function' && /^(hidden|clip)$/.test(getComputedStyle(el).overflow)) { hiddenCache.set(el, true); return true; }
    const parent = el !== root ? el.parentElement : null;
    const res = parent ? isHidden(parent) : false;
    hiddenCache.set(el, res);
    return res;
  };
  const range = document.createRange(), walk = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  while (walk.nextNode()) { const by = walk.currentNode.parentElement; if (!walk.currentNode.nodeValue?.trim() || !by || isHidden(by) || by.getBoundingClientRect().width <= 1) continue; range.selectNodeContents(walk.currentNode); for (const r of range.getClientRects()) add(r); }
  for (const e of root.querySelectorAll(`svg, img, ${SOLID}`)) if (!isHidden(e)) add(e.getBoundingClientRect());
  if (root.matches(SOLID) && !isHidden(root)) add(root.getBoundingClientRect());
  return out;
}
/** Measures her page into `words`; x and y are the corner of the canvas. Of a long talk only what is near is looked at. When `talk` is nested inside `page` (or `root` differs from `page`), siblings of each ancestor along that chain count as still words without freezing the scrolled talk itself. */
export function measure(words: Words, page: Element, talk: Element, x: number, y: number, root?: Element): boolean {
  const v = talk.getBoundingClientRect(), near = (top: number, bottom: number) => bottom > v.top - v.height && top < v.bottom + v.height, still: Box[] = [], moves: Box[] = [];
  const walkSiblings = (from: Element, upTo: Element): boolean => {
    const acc: Box[] = [];
    let cur: Element | null = from;
    while (cur && cur !== upTo) {
      const parent: Element | null = cur.parentElement;
      if (!parent) return false;
      for (const e of parent.children) if (e !== cur && !e.matches('[data-moving-background], [data-dots-fade], .sr-only') && e.getClientRects().length) acc.push(...boxesIn(e, x, y, () => true));
      cur = parent;
      if (cur === upTo) { still.push(...acc); return true; }
    }
    return from === upTo;
  };
  if (talk === page || !walkSiblings(talk, page)) {
    for (const e of page.children) if (e !== talk && !e.matches('[data-moving-background], [data-dots-fade], .sr-only') && e.getClientRects().length) still.push(...boxesIn(e, x, y, () => true));
  }
  if (root && root !== page) walkSiblings(page, root);
  for (const e of talk.firstElementChild?.children ?? []) { const r = e.getBoundingClientRect(); if (r.height && near(r.top, r.bottom)) moves.push(...boxesIn(e, x, y - talk.scrollTop, near)); }
  return words.set(still, moves, { top: Math.round(v.top - y), bottom: Math.round(v.bottom - y) });
}
