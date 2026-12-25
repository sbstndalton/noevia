/** A question that is longer than the view is met at its beginning, not at its end (Security, Dec 25, 2026): what allows waits for both, and a page that goes to its end would
 *  hide where the question begins. Once for each question; the page calls it only where it would otherwise go to its end by itself, so somebody who reads elsewhere is left
 *  there. `met`: the questions it was done for. Says whether it moved the page. */
export function askAtStart(box: HTMLElement, met: Set<string>): boolean {
  // Where the view would begin with the page at its end.
  const view = box.scrollHeight - box.clientHeight;
  for (const { id, start, end } of unmet(box, met)) {
    met.add(id);
    if (start >= view || end <= view) continue;
    box.scrollTop = start - 12;
    return true;
  }
  return false;
}

/** He has gone to a question by himself, to its beginning or its end: it is no new one any more, and the page must not take him back to its beginning when something else
 *  changes. For a page that is scrolled by him, not by itself. `all`: he goes to the end of the page, past every question on it. */
export function metByHim(box: HTMLElement, met: Set<string>, all = false): void {
  const from = box.scrollTop, to = from + box.clientHeight;
  for (const { id, start, end } of unmet(box, met)) if (all || [start, end].some((y) => y >= from && y <= to)) met.add(id);
}

/** The questions it was not done for yet, and where they begin and end in the page. */
function unmet(box: HTMLElement, met: Set<string>): { id: string; start: number; end: number }[] {
  const place = (mark: Element) => mark.getBoundingClientRect().top - box.getBoundingClientRect().top + box.scrollTop;
  return [...box.querySelectorAll<HTMLElement>('[data-asks]')].flatMap((card) => {
    const id = card.dataset.asks!, start = card.querySelector('[data-request-start]'), end = card.querySelector('[data-request-end], [data-action-end]');
    return met.has(id) || !start || !end ? [] : [{ id, start: place(start), end: place(end) }];
  });
}
