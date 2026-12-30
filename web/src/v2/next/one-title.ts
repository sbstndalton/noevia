// In the next front end the concept draws both the header's name and the page's own large title. Either way the page has one
// heading of the first level for a screen reader: its own visible h1 if it has one, else the header's name.
import { useLayoutEffect, useState, type RefObject } from 'react';

/** `page`: the element around the header and the page. Returns whether the header's name is the page's heading. */
export function useOneTitle(page: RefObject<HTMLElement | null>, on: boolean): boolean {
  const [names, setNames] = useState(true);
  useLayoutEffect(() => {
    const root = page.current;
    if (!on || !root) return undefined;
    const look = () => {
      let own = false;
      for (const h of root.querySelectorAll('h1')) {
        if (h.closest('.top')) continue;
        own = true;
        break;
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
