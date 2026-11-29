import { useEffect } from 'react';

/**
 * Arrow-key navigation for the hand-built `role="radiogroup"` segmented controls (Settings, Agents
 * channels). Arrows / Home / End move the choice and the focus, like a native radio group. A group that
 * handles the key itself (calls preventDefault) is left alone.
 */
export function useRadioGroupKeys() {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey) return;
      const t = e.target;
      if (!(t instanceof HTMLElement) || t.getAttribute('role') !== 'radio') return;
      const group = t.closest('[role="radiogroup"]');
      if (!group) return;
      const radios = [...group.querySelectorAll<HTMLElement>('[role="radio"]')].filter((r) => !(r as HTMLButtonElement).disabled);
      const i = radios.indexOf(t);
      if (i < 0 || radios.length < 2) return;
      const next = e.key === 'ArrowRight' || e.key === 'ArrowDown' ? (i + 1) % radios.length
        : e.key === 'ArrowLeft' || e.key === 'ArrowUp' ? (i - 1 + radios.length) % radios.length
        : e.key === 'Home' ? 0 : e.key === 'End' ? radios.length - 1 : -1;
      if (next < 0) return;
      e.preventDefault();
      radios[next].focus();
      radios[next].click();
    };
    document.addEventListener('keydown', onKey);
    return () => document.removeEventListener('keydown', onKey);
  }, []);
}
