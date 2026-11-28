import { useEffect } from 'react';
import { usePref } from '../lib/persist';

export type ThemeChoice = 'system' | 'light' | 'dark';

export function useTheme(): [ThemeChoice, (t: ThemeChoice) => void] {
  const [choice, setChoice] = usePref<ThemeChoice>('theme', 'system');
  useEffect(() => {
    const mql = window.matchMedia('(prefers-color-scheme: light)');
    const apply = () => {
      const resolved = choice === 'system' ? (mql.matches ? 'light' : 'dark') : choice;
      document.documentElement.dataset.theme = resolved;
    };
    apply();
    mql.addEventListener('change', apply);
    return () => mql.removeEventListener('change', apply);
  }, [choice]);
  return [choice, setChoice];
}
