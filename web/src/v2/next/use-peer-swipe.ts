import { useEffect, useRef, type RefObject } from 'react';
import type { NavPlace } from '../shell/nav-list';

// Only the three peer pages participate. Detail, edge gestures, input and horizontal lists keep their own gestures.
export function usePeerSwipe(bar: RefObject<HTMLElement | null>, places: NavPlace[], pick: (p: NavPlace) => void, enabled: boolean) {
  const latest = useRef({ places, pick });
  latest.current = { places, pick };
  useEffect(() => {
    const root = bar.current;
    const main = root?.parentElement?.querySelector('main');
    if (!enabled || !main || !root) return;
    let start: Touch | null = null;
    let target: NavPlace | undefined;
    let animation: Animation | undefined;
    const reduced = () => document.documentElement.dataset.motion === 'reduce' || window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    const reset = () => {
      start = null;
      target = undefined;
      main.style.removeProperty('translate');
      root.style.removeProperty('--nx-drag');
    };
    const begin = (event: TouchEvent) => {
      reset();
      if (event.touches.length !== 1 || !['#/agents', '#/agents/our-tasks', '#/agents/more/made'].includes(window.location.hash)) return;
      const finger = event.touches[0];
      if (finger.clientX < 32 || finger.clientX > window.innerWidth - 32 || !window.getSelection()?.isCollapsed) return;
      if (!(event.target instanceof Element) || event.target.closest('button, a, input, textarea, select, [contenteditable], [role="slider"], [role="dialog"], pre')) return;
      for (let el: Element | null = event.target; el && el !== main; el = el.parentElement) {
        if (el.scrollWidth > el.clientWidth && /auto|scroll/.test(getComputedStyle(el).overflowX)) return;
      }
      animation?.cancel();
      start = finger;
    };
    const move = (event: TouchEvent) => {
      if (!start) return;
      const finger = event.touches[0];
      if (event.touches.length !== 1 || finger.identifier !== start.identifier) return reset();
      const dx = finger.clientX - start.clientX;
      const dy = finger.clientY - start.clientY;
      if (Math.abs(dy) > 10 && Math.abs(dy) > Math.abs(dx)) return reset();
      if (Math.abs(dx) < 10) return;
      const peers = latest.current.places.filter((p) => ['agent', 'tasks', 'made'].includes(p.id));
      const index = peers.findIndex((p) => p.lit);
      const next = peers[index + (dx < 0 ? 1 : -1)];
      if (index < 0 || !next) return reset();
      target = Math.abs(dx) > main.clientWidth * 0.22 ? next : undefined;
      if (reduced()) return;
      const fraction = Math.min(1, Math.abs(dx) / main.clientWidth);
      const distance = latest.current.places.indexOf(next) - latest.current.places.indexOf(peers[index]);
      main.style.translate = `${dx}px`;
      root.style.setProperty('--nx-drag', String(distance * fraction));
    };
    const end = () => {
      if (!start) return;
      const to = target;
      const from = main.style.translate;
      reset();
      if (to) latest.current.pick(to);
      if (!from || reduced()) return;
      const x = parseFloat(from);
      const offset = to ? x - Math.sign(x) * (main.clientWidth + 16) : x;
      animation = main.animate([{ translate: `${offset}px` }, { translate: '0px' }], { duration: 380, easing: 'cubic-bezier(.22,1,.36,1)' });
    };
    main.addEventListener('touchstart', begin, { passive: true });
    main.addEventListener('touchmove', move, { passive: true });
    main.addEventListener('touchend', end);
    main.addEventListener('touchcancel', reset);
    window.addEventListener('hashchange', reset);
    return () => {
      reset();
      animation?.cancel();
      main.removeEventListener('touchstart', begin);
      main.removeEventListener('touchmove', move);
      main.removeEventListener('touchend', end);
      main.removeEventListener('touchcancel', reset);
      window.removeEventListener('hashchange', reset);
    };
  }, [bar, enabled]);
}
