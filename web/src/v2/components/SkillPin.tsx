import { Sparkles } from 'lucide-react';
import { cn } from '../lib/utils';
import type { SkillPinOption } from '../../shared/skill-pin-options';
import '../i18n/chat';
import { useT } from '../i18n';

/** C28: choose one reviewed skill for the next message, or leave it on Automatic (Noevia picks by itself). A skill only adds instructions:
 *  it never grants tools or permissions. Nothing is shown for a chat that has no pinnable skill. */
export function SkillPinSelect({ options, value, onChange, disabled }: { options: SkillPinOption[]; value: string; onChange: (value: string) => void; disabled?: boolean }) {
  const t = useT();
  if (!options.length) return null;
  return (
    <label className={cn('inline-flex h-line-8 min-w-0 max-w-full items-center gap-1 rounded-md px-2 text-sm text-fg-muted transition-colors duration-instant hover:bg-hover hover:text-fg focus-within:bg-hover', value && 'bg-selected text-fg')} title={t('chat.skill.title')}>
      <Sparkles className="size-4 shrink-0" strokeWidth={1.75} aria-hidden />
      <span className="sr-only sm:not-sr-only">{t('chat.skill.label')}</span>
      <select
        aria-label={t('chat.skill.aria')}
        value={value}
        disabled={disabled}
        onChange={(e) => onChange(e.currentTarget.value)}
        className="min-w-20 max-w-40 truncate bg-transparent text-sm outline-none disabled:opacity-50"
      >
        <option value="">{t('chat.skill.automatic')}</option>
        {options.map((o) => <option key={o.value} value={o.value} title={o.title}>{o.label}</option>)}
      </select>
    </label>
  );
}
