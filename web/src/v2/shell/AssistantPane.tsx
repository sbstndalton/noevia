import { useCallback, useEffect, useRef, useState } from 'react';
import { Button } from '../components/ui/button';
import { Input } from '../components/ui/input';
import { Textarea } from '../components/ui/textarea';
import { ADVANCED, ADVANCED_DEFAULT, isDefaultStyle, styleLines, type Advanced, type AdvancedKey, type Preset } from '../../shared/response-style';
import { fetchInstructions, saveInstructions, type AccountInstructions } from '../data/account-data';
import { plainError } from '../lib/errors';
import { cn } from '../lib/utils';
import { Choice, Section } from './SettingsPanes';
import '../i18n/common';
import '../i18n/account';
import { t as tNow, useT, type V2Key } from '../i18n';

// G2 Assistant and style: how the assistant answers this person in every chat (GET and PUT /api/account/instructions,
// classic's PersonalizationSettings and its response-style.ts, which also builds what the model is told). For every
// member. The page shows exactly what is saved on the server, keeps the person's edits as a draft, says when the draft
// differs, and saves only on Save. While the saved record is unknown (load failed) nothing can be saved, so a failed
// read can never overwrite instructions the person wrote.

const QUICK_START: readonly Preset[] = ['default', 'concise', 'detailed'];
const ADVANCED_KEYS = Object.keys(ADVANCED) as AdvancedKey[];
const LANGUAGES = ['English', 'British English', 'American English', 'Norwegian', 'Swedish', 'Danish', 'German', 'French', 'Spanish', 'Italian', 'Dutch', 'Portuguese', 'Polish', 'Japanese', 'Chinese'];

interface Draft { text: string; style: Preset; advanced: Advanced; language: string }
const draftOf = (s: AccountInstructions): Draft => ({ text: s.text, style: s.style, advanced: { ...s.advanced }, language: s.language });

/** True when the draft differs from what is saved: the "unsaved changes" state (text and language compare trimmed, as classic does). */
export function isDirty(saved: AccountInstructions, d: Draft): boolean {
  return d.text.trim() !== saved.text || d.style !== saved.style || d.language.trim() !== saved.language || ADVANCED_KEYS.some((k) => d.advanced[k] !== saved.advanced[k]);
}

export function AssistantPane() {
  const t = useT();
  const [saved, setSaved] = useState<AccountInstructions | null>(null);
  const [draft, setDraft] = useState<Draft>({ text: '', style: 'default', advanced: { ...ADVANCED_DEFAULT }, language: '' });
  const [loadError, setLoadError] = useState('');
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(null);
  const asked = useRef(0);

  const load = useCallback(async () => {
    const mine = ++asked.current;
    setLoading(true);
    try {
      const s = await fetchInstructions();
      if (mine === asked.current) { setSaved(s); setDraft(draftOf(s)); setLoadError(''); }
    } catch {
      if (mine === asked.current) setLoadError(tNow('account.assistant.loadFailed'));
    } finally {
      if (mine === asked.current) setLoading(false);
    }
  }, []);
  useEffect(() => { void load(); return () => { asked.current += 1; }; }, [load]);

  const change = (patch: Partial<Draft>) => { setMessage(null); setDraft((d) => ({ ...d, ...patch })); };
  const dirty = saved !== null && isDirty(saved, draft);
  const max = saved?.maxChars ?? 4000;
  const disabled = saved === null || busy;

  const save = async () => {
    if (!saved || busy) return;
    setBusy(true);
    setMessage(null);
    try {
      const next = await saveInstructions({ text: draft.text, style: draft.style, advanced: draft.advanced, language: draft.language });
      // What the server kept (it may trim or cap) is what the page shows from now on.
      setSaved(next);
      setDraft(draftOf(next));
      setMessage({ ok: true, text: next.text || !isDefaultStyle(next) ? t('account.assistant.saved') : t('account.assistant.savedNone') });
    } catch (e) {
      setMessage({ ok: false, text: plainError(e, t('account.assistant.saveFailed')) });
    } finally { setBusy(false); }
  };

  // What the assistant is told right now: the saved record, built by the same function that builds it for the model.
  const told = saved ? [...styleLines(saved), saved.text.trim()].filter(Boolean) : [];
  const styleIsDefault = isDefaultStyle(draft);
  const advancedSet = ADVANCED_KEYS.filter((k) => draft.advanced[k] !== 'auto').length;

  return (
    <>
      {loading && !saved && <p role="status" className="text-xs text-fg-subtle">{t('common.loading')}</p>}
      {loadError && (
        <div className="flex flex-wrap items-center gap-2">
          <p role="alert" className="text-xs text-danger">{loadError}</p>
          <Button size="sm" variant="secondary" disabled={loading} onClick={() => void load()}>{t('common.tryAgain')}</Button>
        </div>
      )}

      <Section title={t('account.assistant.styleTitle')} hint={t('account.assistant.styleHint')}>
        <div role="radiogroup" aria-label={t('account.assistant.styleTitle')} className="grid grid-cols-1 gap-2 sm:grid-cols-3">
          {QUICK_START.map((id) => (
            <button
              key={id}
              type="button"
              role="radio"
              aria-checked={draft.style === id}
              disabled={disabled}
              onClick={() => change({ style: id })}
              className={cn(
                'flex flex-col gap-0.5 rounded-lg border p-3 text-left transition-colors duration-fast hover:bg-hover disabled:opacity-50',
                draft.style === id ? 'border-brand' : 'border-border',
              )}
            >
              <span className="text-sm font-medium text-fg">{t(`account.assistant.preset.${id}` as V2Key)}</span>
              <span className="text-xs text-fg-subtle">{t(`account.assistant.preset.${id}Hint` as V2Key)}</span>
            </button>
          ))}
        </div>
        <details className="flex flex-col gap-3 rounded-lg border border-border bg-surface p-3" open={advancedSet > 0 || undefined}>
          <summary className="cursor-pointer text-sm text-fg">{t('account.assistant.more')}{advancedSet ? ` · ${t('account.assistant.moreSet', { count: advancedSet })}` : ''}</summary>
          <div className="mt-3 flex flex-col gap-3">
            {ADVANCED_KEYS.map((k) => (
              <Choice key={k} label={t(`account.assistant.adv.${k}` as V2Key)} value={draft.advanced[k]} disabled={disabled}
                options={ADVANCED[k].options.map(([id]) => [id, t(`account.assistant.opt.${id}` as V2Key)] as const)}
                onChange={(v) => change({ advanced: { ...draft.advanced, [k]: v } })} />
            ))}
          </div>
        </details>
        <label className="flex flex-col gap-1.5 text-sm">
          <span className="text-xs text-fg-muted">{t('account.assistant.language')}</span>
          <Input value={draft.language} maxLength={40} list="v2-reply-languages" placeholder={t('account.assistant.languagePlaceholder')} disabled={disabled} onChange={(e) => change({ language: e.target.value })} />
          <datalist id="v2-reply-languages">{LANGUAGES.map((l) => <option key={l} value={l} />)}</datalist>
          <span className="text-xs text-fg-subtle">{t('account.assistant.languageHint')}</span>
        </label>
        <Button variant="ghost" size="sm" className="self-start" disabled={disabled || styleIsDefault}
          onClick={() => change({ style: 'default', advanced: { ...ADVANCED_DEFAULT }, language: '' })}>{t('account.assistant.reset')}</Button>
      </Section>

      <Section title={t('account.assistant.ownTitle')} hint={t('account.assistant.ownHint')}>
        <label className="flex flex-col gap-1.5 text-sm">
          <span className="text-xs text-fg-muted">{t('account.assistant.custom')}</span>
          <Textarea
            className="min-h-32 resize-y rounded-md border border-border p-3 text-sm focus-visible:border-brand"
            value={draft.text}
            maxLength={max}
            rows={6}
            disabled={disabled}
            placeholder={t('account.assistant.customPlaceholder')}
            onChange={(e) => change({ text: e.target.value })}
          />
          <span className="text-xs text-fg-subtle">{t('account.assistant.chars', { count: draft.text.length, max })}</span>
        </label>
      </Section>

      <Section title={t('account.assistant.toldTitle')} hint={t('account.assistant.toldHint')}>
        <div aria-live="polite" className="flex flex-col gap-2 rounded-lg border border-border bg-surface p-3">
          {!saved
            ? <p className="text-xs text-fg-subtle">{t('account.assistant.notLoaded')}</p>
            : told.length
              ? <ul className="flex list-disc flex-col gap-1 pl-4 text-sm text-fg">{told.map((line, i) => <li key={i}>{line}</li>)}</ul>
              : <p className="text-sm text-fg-muted">{t('account.assistant.toldNothing')}</p>}
        </div>
        <p className="text-xs text-fg-subtle">{t('account.assistant.order')}</p>
      </Section>

      <div className="flex flex-wrap items-center gap-2 border-t border-border pt-4">
        <Button variant="brand" disabled={!dirty || busy} onClick={() => void save()}>{busy ? t('common.saving') : t('common.save')}</Button>
        <Button variant="ghost" disabled={!dirty || busy} onClick={() => { if (saved) { setDraft(draftOf(saved)); setMessage(null); } }}>{t('account.assistant.discard')}</Button>
        {dirty && <span role="status" className="text-xs text-warning">{t('account.assistant.unsaved')}</span>}
      </div>
      {message && <p role={message.ok ? 'status' : 'alert'} className={message.ok ? 'text-xs text-fg-muted' : 'text-xs text-danger'}>{message.text}</p>}
    </>
  );
}
