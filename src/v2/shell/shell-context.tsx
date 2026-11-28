import { createContext, useContext } from 'react';

export interface ShellState {
  isMobile: boolean;
  isTablet: boolean;
  inspectorOpen: boolean;
  setInspectorOpen: (open: boolean) => void;
  openHistory: () => void;
  openSettings: () => void;
}

export const ShellContext = createContext<ShellState | null>(null);

export function useShell(): ShellState {
  const ctx = useContext(ShellContext);
  if (!ctx) throw new Error('useShell must be used inside <AppShell>');
  return ctx;
}
