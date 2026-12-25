/** A question that is longer than the view is met at its beginning, not at its end (Security, Dec 25, 2026): what allows waits for both, and a page that goes to its end would
 *  hide where the question begins. Once for each question; the page calls it only where it would otherwise go to its end by itself, so somebody who reads elsewhere is left
 *  there. `met`: the questions it was done for. Says whether it moved the page. */
export function askAtStart(box: HTMLElement, met: Set<string>): boolean {
  // Where the view would begin with the page at its end.
  const view = box.scrollHeight - box.clientHeight;
  const place = (mark: Element) => mark.getBoundingClientRect().top - box.getBoundingClientRect().top + box.scrollTop;
  for (const card of box.querySelectorAll<HTMLElement>('[data-approval="open"][data-asks]')) {
    const id = card.dataset.asks!;
    const start = card.querySelector('[data-request-start]');
    const end = card.querySelector('[data-request-end], [data-action-end]');
    if (met.has(id) || !start || !end) continue;
    met.add(id);
    if (place(start) >= view || place(end) <= view) continue;
    box.scrollTop = place(start) - 12;
    return true;
  }
  return false;
}
