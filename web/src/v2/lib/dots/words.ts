// Where words stand on the page, so that no dot behind a letter is ever stronger than the letter allows (dust.ts). Measured when the page changes, not when it scrolls: what
// scrolls is kept in the talk's own measure, and only the place of the talk is read for each drawing.
export type Box = readonly [left: number, top: number, right: number, bottom: number];
/** So much around a line belongs to it: more than half a dot. */
const ACROSS = 4, UP = 2;

/** Boxes, looked up by the row a dot is in. */
class Rows {
  private rows = new Map<number, number[]>();
  constructor(readonly boxes: readonly Box[]) {
    for (const [l, t, r, b] of boxes) for (let y = Math.floor(t - UP); y <= Math.ceil(b + UP); y++) { const row = this.rows.get(y); if (row) row.push(l - ACROSS, r + ACROSS); else this.rows.set(y, [l - ACROSS, r + ACROSS]); }
  }
  row(y: number): readonly number[] | undefined { return this.rows.get(Math.round(y)); }
  at(x: number, y: number): boolean { const row = this.row(y); if (row) for (let i = 0; i < row.length; i += 2) if (x >= row[i] && x <= row[i + 1]) return true; return false; }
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
  const range = document.createRange(), walk = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  while (walk.nextNode()) { const by = walk.currentNode.parentElement; if (!walk.currentNode.nodeValue?.trim() || !by || by.closest('.sr-only') || by.getBoundingClientRect().width <= 1) continue; range.selectNodeContents(walk.currentNode); for (const r of range.getClientRects()) add(r); }
  for (const e of root.querySelectorAll(`svg, img, ${SOLID}`)) add(e.getBoundingClientRect());
  if (root.matches(SOLID)) add(root.getBoundingClientRect());
  return out;
}
/** Measures her page into `words`; x and y are the corner of the canvas. Of a long talk only what is near is looked at. When `root` differs from `page`, siblings of each element from `page` up to `root` count as still words too. */
export function measure(words: Words, page: Element, talk: Element, x: number, y: number, root?: Element): boolean {
  const v = talk.getBoundingClientRect(), near = (top: number, bottom: number) => bottom > v.top - v.height && top < v.bottom + v.height, still: Box[] = [], moves: Box[] = [];
  for (const e of page.children) if (e !== talk && !e.matches('[data-moving-background], [data-dots-fade], .sr-only') && e.getClientRects().length) still.push(...boxesIn(e, x, y, () => true));
  if (root && root !== page) {
    let cur: Element | null = page;
    while (cur && cur !== root) {
      const parent: Element | null = cur.parentElement;
      if (!parent) break;
      for (const e of parent.children) if (e !== cur && !e.matches('[data-moving-background], [data-dots-fade], .sr-only') && e.getClientRects().length) still.push(...boxesIn(e, x, y, () => true));
      cur = parent;
    }
  }
  for (const e of talk.firstElementChild?.children ?? []) { const r = e.getBoundingClientRect(); if (r.height && near(r.top, r.bottom)) moves.push(...boxesIn(e, x, y - talk.scrollTop, near)); }
  return words.set(still, moves, { top: Math.round(v.top - y), bottom: Math.round(v.bottom - y) });
}
