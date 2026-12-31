import { useCallback, useRef, type RefCallback } from 'react';

/** For what stands at the foot of a page that runs on beneath it (`.run-foot` in tokens.css: a message box): its height, as `--foot-h` on the box around it and the
 *  scroller, so the scroller keeps that much free inside itself. `changed` is told after each new height, for a page that stays at its end. */
export function useRunFoot(changed?: () => void): RefCallback<HTMLElement> {
  const tell = useRef(changed);
  tell.current = changed;
  return useCallback((foot: HTMLElement | null) => {
    const around = foot?.parentElement;
    if (!foot || !around || typeof ResizeObserver === 'undefined') return undefined;
    const sync = () => {
      const next = `${foot.offsetHeight}px`;
      if (around.style.getPropertyValue('--foot-h') !== next) around.style.setProperty('--foot-h', next);
    };
    const watch = new ResizeObserver(() => { sync(); tell.current?.(); });
    around.dataset.foot = '';
    sync();
    watch.observe(foot);
    return () => { watch.disconnect(); around.style.removeProperty('--foot-h'); delete around.dataset.foot; };
  }, []);
}
