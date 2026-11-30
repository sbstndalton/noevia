import type { ReactNode } from 'react';

// The small building blocks every Settings page shares (a titled section, a row, a segmented choice). They live here, not in
// SettingsPanes.tsx, so the pages that SettingsPanes composes can use them without importing it back.

export function Section({ title, hint, children }: { title: string; hint?: string; children: ReactNode }) {
  return (
    <section className="flex flex-col gap-3">
      <div>
        <h3 className="text-sm font-medium text-fg">{title}</h3>
        {hint && <p className="text-xs text-fg-subtle">{hint}</p>}
      </div>
      {children}
    </section>
  );
}

export function Row({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) {
  return (
    <div className="flex min-h-touch items-center gap-3 rounded-lg border border-border bg-surface p-3">
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="text-sm text-fg">{label}</span>
        {hint && <span className="break-words text-xs text-fg-subtle">{hint}</span>}
      </span>
      {children}
    </div>
  );
}

export function Choice<T extends string>({ label, options, value, onChange, disabled }: {
  label: string; options: readonly (readonly [T, string])[]; value: T; onChange: (v: T) => void; disabled?: boolean;
}) {
  return (
    <div className="flex flex-col gap-1.5">
      <span className="text-xs text-fg-muted">{label}</span>
      <div role="radiogroup" aria-label={label} className="flex flex-wrap gap-1 rounded-lg border border-border bg-surface p-1">
        {options.map(([id, text]) => (
          <button key={id} type="button" role="radio" aria-checked={value === id} disabled={disabled} onClick={() => onChange(id)}
            className={`flex h-8 flex-1 items-center justify-center whitespace-nowrap rounded-md px-3 text-sm transition-colors duration-fast disabled:opacity-50 ${value === id ? 'bg-elevated font-medium text-fg shadow-raised' : 'text-fg-muted hover:text-fg'}`}>
            {text}
          </button>
        ))}
      </div>
    </div>
  );
}
