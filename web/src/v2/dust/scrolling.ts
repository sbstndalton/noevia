// While he scrolls, words pass over every place. Following them would cost work for every picture, just when the page should run lightest: so the dust goes as dim everywhere
// as it is under words, once, and nothing more is done until he has stopped.
const STOPPED_MS = 160;

export interface Scrolling {
  /** Whether he scrolls at this moment. */
  now: () => boolean;
  heard: (e: Event) => void;
  stop: () => void;
}
/** `changed` hears that he has begun, and that he has stopped. `moved`: something else moved, once. */
export function createScrolling(changed: () => void, moved: () => void): Scrolling {
  let timer: number | undefined;
  return {
    now: () => timer !== undefined,
    heard: ({ target: el }) => {
      // At its end a page is kept there while an answer grows: that is not him. Nor does a long draft in the writing box move the page.
      if (timer === undefined && (!(el instanceof Element) || el.matches('textarea') || el.scrollHeight - el.clientHeight - el.scrollTop < 2)) { moved(); return; }
      const begins = timer === undefined;
      window.clearTimeout(timer);
      timer = window.setTimeout(() => { timer = undefined; changed(); }, STOPPED_MS);
      if (begins) changed();
    },
    stop: () => { window.clearTimeout(timer); timer = undefined; },
  };
}
