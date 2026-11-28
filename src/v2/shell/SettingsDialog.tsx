import { useState } from 'react';
import { Monitor, Moon, Sun } from 'lucide-react';
import { cn } from '../lib/utils';
import { Dialog, DialogContent, DialogDescription, DialogTitle } from '../components/ui/dialog';
import { Switch } from '../components/ui/switch';
import type { ThemeChoice } from './theme';

const CATEGORIES = ['Appearance', 'Account', 'Integrations', 'Privacy'] as const;

// Settings is a dialog (C6), not a route: no Settings-to-detour loops.
export function SettingsDialog({
  open, onOpenChange, theme, onTheme,
}: { open: boolean; onOpenChange: (o: boolean) => void; theme: ThemeChoice; onTheme: (t: ThemeChoice) => void }) {
  const [cat, setCat] = useState<(typeof CATEGORIES)[number]>('Appearance');
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-3xl gap-0 overflow-hidden p-0">
        <div className="flex min-h-96 flex-col md:flex-row">
          <div className="flex shrink-0 flex-row gap-0.5 overflow-x-auto bg-surface p-2 md:w-48 md:flex-col">
            {CATEGORIES.map((c) => (
              <button
                key={c}
                type="button"
                onClick={() => setCat(c)}
                className={cn('flex h-row items-center rounded-md px-2 text-sm text-fg-muted hover:bg-hover hover:text-fg', cat === c && 'bg-selected font-medium text-fg')}
              >
                {c}
              </button>
            ))}
          </div>
          <div className="flex flex-1 flex-col gap-6 p-6">
            <DialogTitle>{cat}</DialogTitle>
            <DialogDescription className="sr-only">{cat} settings</DialogDescription>
            {cat === 'Appearance' ? (
              <>
                <div className="grid grid-cols-3 gap-3">
                  {([
                    ['system', 'System', Monitor],
                    ['light', 'Light', Sun],
                    ['dark', 'Dark', Moon],
                  ] as const).map(([id, label, Icon]) => (
                    <button
                      key={id}
                      type="button"
                      aria-pressed={theme === id}
                      onClick={() => onTheme(id)}
                      className={cn(
                        'flex flex-col items-center gap-2 rounded-lg border border-border p-4 text-sm hover:bg-hover',
                        theme === id && 'border-brand',
                      )}
                    >
                      <Icon className="size-5 text-fg-muted" strokeWidth={1.75} />
                      {label}
                    </button>
                  ))}
                </div>
                <label className="flex items-center justify-between gap-4 text-sm">
                  <span>
                    Reduce motion
                    <span className="block text-xs text-fg-subtle">Follows your system setting until changed</span>
                  </span>
                  <Switch aria-label="Reduce motion" />
                </label>
              </>
            ) : (
              <p className="text-sm text-fg-muted">{cat} settings move here in Phase 2 (connectors, MCP, skills and provider sign-in live under Integrations).</p>
            )}
          </div>
        </div>
      </DialogContent>
    </Dialog>
  );
}
