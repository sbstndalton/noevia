import { scrollPaneTo } from './scroll-pane';

// A deep link scrolls to its section before the page above it has finished loading, which then pushes the section out of view. Keep it in
// place while the page fills in; the person's own scroll, tap or key ends the hold at once, and it never lasts more than a few seconds.
const ENDS = ['wheel', 'touchstart', 'pointerdown', 'keydown'] as const;

/** `first`: how it gets there. A glide is aimed once; if the page above grows meanwhile, the rest of the way is taken at once. */
export function holdInView(selector: string, page: string, ms = 4000, first: ScrollBehavior = 'auto'): () => void {
  const scroll = (behavior: ScrollBehavior = 'auto') => { const el = document.querySelector(selector); if (el) scrollPaneTo(el, behavior); };
  scroll(first);
  const root = document.querySelector(page);
  if (!root || typeof ResizeObserver === 'undefined') return () => undefined;
  // An observer speaks once as soon as it looks. If nothing has grown by then, that would only end the glide.
  let high = first === 'smooth' ? root.getBoundingClientRect().height : -1;
  const observer = new ResizeObserver(() => { const now = root.getBoundingClientRect().height; if (now !== high) scroll(); high = now; });
  observer.observe(root);
  const stop = () => {
    observer.disconnect();
    window.clearTimeout(timer);
    for (const e of ENDS) window.removeEventListener(e, stop, true);
  };
  for (const e of ENDS) window.addEventListener(e, stop, { capture: true, passive: true });
  const timer = window.setTimeout(stop, ms);
  return stop;
}
