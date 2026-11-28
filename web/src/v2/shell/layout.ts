import { useEffect, useMemo } from 'react';
import { usePref } from '../lib/persist';
import { DEFAULT_LAYOUT, normalizeLayout, type Layout } from './layout-model';

export * from './layout-model';

/** The modular layout, persisted per device; density applies as [data-density] on :root (tokens.css). */
export function useLayout(): { layout: Layout; setLayout: (l: Layout) => void } {
  const [stored, setLayout] = usePref<Layout>('layout', DEFAULT_LAYOUT);
  const layout = useMemo(() => normalizeLayout(stored), [stored]);
  useEffect(() => {
    const ds = document.documentElement.dataset;
    if (layout.density === 'compact') ds.density = 'compact'; else delete ds.density;
  }, [layout.density]);
  return { layout, setLayout };
}
