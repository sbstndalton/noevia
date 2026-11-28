import { Info } from 'lucide-react';

/** A strip under the top bar for a page whose content is sample data, not the person's own. */
export function PreviewNote({ children }: { children: React.ReactNode }) {
  return (
    <div role="note" className="flex shrink-0 items-start gap-2 border-b border-border bg-surface px-4 py-1.5 text-xs text-fg-muted">
      <Info className="mt-0.5 size-3.5 shrink-0 text-warning" strokeWidth={1.75} />
      <span><strong className="font-medium text-fg">Preview.</strong> {children}</span>
    </div>
  );
}
