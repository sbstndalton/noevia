// In the next front end the header names the page. A page's own large title that says the same words is not drawn; one that says something else ("2 need you") stays. Either way the page has one
// heading of the first level for a screen reader: its own if it has one, else the header's name.
import { useLayoutEffect, useState, type RefObject } from 'react';

const words = (e: Element | null | undefined): string => (e?.textContent ?? '').replace(/\s+/g, ' ').trim().toLowerCase();

/** `page`: the element around the header and the page. Returns whether the header's name is the page's heading. */
export function useOneTitle(page: RefObject<HTMLElement | null>, on: boolean): boolean {
  const [names, setNames] = useState(true);
  useLayoutEffect(() => {
    const root = page.current;
    if (!on || !root) return undefined;
    const look = () => {
      const name = words(root.querySelector('.top .nx-word'));
      let own = false;
      for (const h of root.querySelectorAll('h1')) {
        if (h.closest('.top')) continue;
        const same = name !== '' && words(h) === name;
        if (h.hasAttribute('data-said') !== same) h.toggleAttribute('data-said', same);
        if (!same) own = true;
      }
      setNames(!own);
    };
    look();
    if (typeof MutationObserver === 'undefined') return undefined;
    // Pages bring their parts as they come: looked at again at most once a frame.
    let frame = 0;
    const watch = new MutationObserver(() => { frame ||= requestAnimationFrame(() => { frame = 0; look(); }); });
    watch.observe(root, { childList: true, subtree: true, characterData: true });
    return () => { watch.disconnect(); cancelAnimationFrame(frame); };
  }, [page, on]);
  return names;
}
