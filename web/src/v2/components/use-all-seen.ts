import { useCallback, useEffect, useRef, useState, type RefObject } from 'react';
import { HOLD, endIsFree } from './use-seen';

/** Whether each of the `many` things marked `data-must-see` inside `root` has been in view for the question `id`, standing still and uncovered, as the end of a text must
 *  (use-seen.ts). For what has no lines to read down through: the way to the end can jump over it. `first`: the first he has not seen. Another `id` begins anew. */
export function useAllSeen(id: string, many: number, root: RefObject<HTMLElement | null>, moved = false): { all: boolean; first: () => HTMLElement | null } {
  const [says, setSays] = useState('');
  const seen = useRef(new Set<string>());
  const things = useCallback(() => [...(root.current?.querySelectorAll<HTMLElement>('[data-must-see]') ?? [])], [root]);
  useEffect(() => {
    seen.current = new Set(); setSays('');
    if (!id || many === 0 || typeof IntersectionObserver === 'undefined') return undefined;
    const near = new Map<Element, boolean>();
    const since = new Map<string, number>();
    const observer = new IntersectionObserver((found) => { for (const f of found) near.set(f.target, f.isIntersecting && (f.intersectionRatio ?? 1) > 0.98); look(); }, { threshold: [0, 0.99, 1] });
    function look() {
      const now = performance.now();
      const here = things();
      for (const el of here) {
        const key = el.dataset.mustSee ?? '';
        if (!near.has(el)) { near.set(el, false); observer.observe(el); }
        if (seen.current.has(key)) continue;
        if (!near.get(el) || !endIsFree(el)) { since.delete(key); continue; }
        if (!since.has(key)) since.set(key, now);
        if (now - since.get(key)! >= HOLD.ms) seen.current.add(key);
      }
      if (here.length >= many && here.every((el) => seen.current.has(el.dataset.mustSee ?? ''))) setSays(id);
    }
    look();
    const timer = window.setInterval(look, 100);
    return () => { observer.disconnect(); window.clearInterval(timer); };
  }, [id, many, things, moved]);
  return { all: many === 0 || (!!id && says === id), first: () => things().find((el) => !seen.current.has(el.dataset.mustSee ?? '')) ?? null };
}
