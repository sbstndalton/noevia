import { createContext, useContext } from 'react';
import type { Layout } from './layout-model';

export interface ShellState {
  isMobile: boolean;
  isTablet: boolean;
  inspectorOpen: boolean;
  setInspectorOpen: (open: boolean) => void;
  openHistory: () => void;
  openSettings: () => void;
  /** Settings → Layout (modular rail order, workspace modules, density). */
  layout: Layout;
  setLayout: (l: Layout) => void;
}

export const ShellContext = createContext<ShellState | null>(null);

export function useShell(): ShellState {
  const ctx = useContext(ShellContext);
  if (!ctx) throw new Error('useShell must be used inside <AppShell>');
  return ctx;
}
