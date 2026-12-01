import { useEffect, useId, useState } from 'react';
import { cn } from '../lib/utils';
import { Button } from '../components/ui/button';
import { Input } from '../components/ui/input';
import { Textarea } from '../components/ui/textarea';
import { Switch } from '../components/ui/switch';
import { RadioGroup, RadioGroupItem } from '../components/ui/radio-group';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '../components/ui/dialog';
import { ConfirmDelete } from './space-parts';
import { CoworkerMark } from './CoworkerMark';
import { fetchToolboxes } from '../../shared/api';
import type { Toolbox } from '../../shared/types';
import { listSpaces, type Space } from '../../shared/spaces-api';
import { createSpecialist, deleteSpecialist, patchSpecialist, readSpecialist, type Specialist } from '../../shared/specialists-api';
import {
  afterStale, blankFields, changesFrom, COWORKER_BRIEF_MAX, COWORKER_GLYPH_MAX, COWORKER_NAME_MAX, countChars, fieldsOf, formProblems, GLYPHS, isDirty, pruneGrants, toggleGrant, type FormState,
} from '../../shared/coworker-form';
import { codeOf, statusOf } from '../lib/spaces-model';
import { coworkerDeleteFailed, coworkerSaveFailed, formProblemText, saveFailureText, TINT_CHOICES } from '../lib/coworkers-model';
import { useT } from '../i18n';
import '../i18n/spaces';
import '../i18n/common';

export type CoworkerRecord = { revision: number; specialist: Specialist };
type Mode = { kind: 'create' } | { kind: 'edit'; record: CoworkerRecord };

/**
 * Create a coworker or change one: name, symbol, colour, instructions, the tools it may use (when the server keeps them on the record), the Spaces it may write
 * to and its default Space. The form rules (limits, what changed, what a "changed somewhere else" does to typed edits) are classic's pure coworker-form module.
 * Leaving with typed edits asks first; a refused save keeps everything typed.
 */
export function CoworkerForm({ mode, spaces: known, onSaved, onDeleted, onClose }: {
  mode: Mode; spaces: Space[] | null; onSaved: (record: CoworkerRecord) => void; onDeleted?: () => void; onClose: () => void;
}) {
  const t = useT();
  const ids = { name: useId(), glyph: useId(), brief: useId() };
  const start = mode.kind === 'edit' ? fieldsOf(mode.record.specialist) : blankFields();
  const [form, setForm] = useState<FormState>({ base: { revision: mode.kind === 'edit' ? mode.record.revision : 0, fields: start }, draft: start });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [stale, setStale] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [confirmDiscard, setConfirmDiscard] = useState(false);
  // The Space list is handed down when the page already has it; otherwise it is read once when the form opens.
  const [spaces, setSpaces] = useState<Space[] | null>(known);
  const [spacesFailed, setSpacesFailed] = useState(false);
  const [boxes, setBoxes] = useState<Toolbox[] | null>(null);
  const [boxesFailed, setBoxesFailed] = useState(false);
  const draft = form.draft;
  const toolsSupported = draft.toolboxes !== undefined;
  const edit = (patch: Partial<typeof draft>) => { setForm((f) => ({ ...f, draft: { ...f.draft, ...patch } })); setError(''); };

  useEffect(() => { if (known) setSpaces(known); }, [known]);
  useEffect(() => {
    if (known) return;
    let live = true;
    listSpaces().then((l) => { if (live) setSpaces(l.spaces); }).catch(() => { if (live) setSpacesFailed(true); });
    return () => { live = false; };
  }, [known]);
  useEffect(() => {
    if (!toolsSupported) return;
    let live = true;
    fetchToolboxes().then((r) => { if (live) setBoxes(r.toolboxes.filter((b) => !b.connector)); }).catch(() => { if (live) setBoxesFailed(true); });
    return () => { live = false; };
  }, [toolsSupported]);

  const problems = formProblems(draft);
  const dirty = isDirty(form.base.fields, draft);
  const requestClose = () => { if (busy) return; if (dirty) setConfirmDiscard(true); else onClose(); };
  const gone = (e: unknown) => mode.kind === 'edit' && statusOf(e) === 404;

  const submit = async () => {
    if (busy) return;
    if (problems.length) { setError(formProblemText(problems[0])); document.getElementById(problems[0].startsWith('glyph') ? ids.glyph : problems[0].startsWith('brief') ? ids.brief : ids.name)?.focus(); return; }
    // Grants to a Space that is gone are dropped; the server refuses unknown ids.
    const fields = spaces ? pruneGrants(draft, new Set(spaces.map((s) => s.id))) : draft;
    setBusy(true); setError('');
    try {
      if (mode.kind === 'create') {
        const { toolboxes: _tools, ...createFields } = fields;
        void _tools;
        const made = await createSpecialist({ ...createFields, name: fields.name.trim(), glyph: fields.glyph.trim() });
        onSaved(made); onClose(); return;
      }
      const changes = changesFrom(form.base.fields, fields);
      if (!changes) { onClose(); return; }
      const saved = await patchSpecialist(mode.record.specialist.id, form.base.revision, changes);
      onSaved(saved); onClose();
    } catch (e) {
      if (gone(e)) { onDeleted?.(); onClose(); return; }
      if (mode.kind === 'edit' && codeOf(e) === 'stale_revision') {
        // Changed somewhere else: reload the record as the new base and keep what was typed.
        try { const fresh = await readSpecialist(mode.record.specialist.id); setForm((f) => afterStale({ ...f, draft: fields }, fresh)); setStale(true); }
        catch { setError(coworkerSaveFailed()); }
      } else setError(saveFailureText(codeOf(e)));
      setBusy(false);
    }
  };
  const remove = async () => {
    if (mode.kind !== 'edit') return;
    setConfirmDelete(false); setBusy(true);
    try { await deleteSpecialist(mode.record.specialist.id, form.base.revision); onDeleted?.(); onClose(); }
    catch (e) {
      if (gone(e)) { onDeleted?.(); onClose(); return; }
      if (codeOf(e) === 'stale_revision') {
        try { const fresh = await readSpecialist(mode.record.specialist.id); setForm((f) => afterStale(f, fresh)); setStale(true); setError(t('spaces.cw.staleDelete')); }
        catch { setError(coworkerDeleteFailed()); }
      } else setError(coworkerDeleteFailed());
      setBusy(false);
    }
  };

  const briefCount = countChars(draft.brief);
  const nameCount = countChars(draft.name.trim());
  const title = mode.kind === 'create' ? t('spaces.cw.form.new') : t('spaces.cw.form.settings');
  const glyph = draft.glyph.trim();
  return (
    <>
      <Dialog open onOpenChange={(o) => { if (!o) requestClose(); }}>
        <DialogContent className="max-h-11/12 overflow-y-auto sm:max-w-xl">
          <DialogHeader>
            <DialogTitle className="flex min-w-0 items-center gap-2"><CoworkerMark coworker={{ ...draft, name: draft.name || '?' }} /><span className="min-w-0 break-words">{title}</span></DialogTitle>
            <DialogDescription>{t('spaces.cw.form.desc')}</DialogDescription>
          </DialogHeader>
          <form className="flex min-w-0 flex-col gap-4" noValidate onSubmit={(e) => { e.preventDefault(); void submit(); }}>
            {stale && <p role="status" className="text-sm text-fg-muted">{t('spaces.cw.form.stale')}</p>}

            <div className="flex flex-col gap-1.5">
              <label htmlFor={ids.name} className="text-sm font-medium">{t('spaces.cw.form.name')}</label>
              <Input id={ids.name} value={draft.name} disabled={busy} aria-invalid={problems.includes('name-empty') || problems.includes('name-long')} aria-describedby={`${ids.name}-count`} onChange={(e) => edit({ name: e.target.value })} />
              <p id={`${ids.name}-count`} className={cn('text-xs', nameCount > COWORKER_NAME_MAX ? 'text-danger' : 'text-fg-subtle')}>{t('spaces.name.count', { length: nameCount, max: COWORKER_NAME_MAX })}</p>
            </div>

            <fieldset className="flex min-w-0 flex-col gap-2">
              <legend className="mb-1 text-sm font-medium">{t('spaces.cw.form.symbol')}</legend>
              <div className="flex flex-wrap gap-1.5">
                {GLYPHS.map((g) => (
                  <Button key={g} type="button" size="icon-sm" variant={glyph === g ? 'secondary' : 'ghost'} aria-pressed={glyph === g} aria-label={t('spaces.cw.form.useGlyph', { glyph: g })} disabled={busy} onClick={() => edit({ glyph: g })}>{g}</Button>
                ))}
              </div>
              <label htmlFor={ids.glyph} className="text-xs text-fg-subtle">{t('spaces.cw.form.ownGlyph', { max: COWORKER_GLYPH_MAX })}</label>
              <Input id={ids.glyph} value={draft.glyph} disabled={busy} aria-invalid={problems.includes('glyph-long')} className="max-w-48" onChange={(e) => edit({ glyph: e.target.value })} />
            </fieldset>

            <fieldset className="flex min-w-0 flex-col gap-2">
              <legend className="mb-1 text-sm font-medium">{t('spaces.cw.form.colour')}</legend>
              <div className="flex flex-wrap gap-1.5">
                {TINT_CHOICES.map((c) => {
                  const on = (draft.tint || 'secondary') === c.id;
                  return <Button key={c.id} type="button" size="sm" variant={on ? 'secondary' : 'ghost'} aria-pressed={on} disabled={busy} onClick={() => edit({ tint: c.id })}>{t(c.key)}</Button>;
                })}
              </div>
            </fieldset>

            <div className="flex flex-col gap-1.5">
              <label htmlFor={ids.brief} className="text-sm font-medium">{t('spaces.cw.form.instructions')}</label>
              <p id={`${ids.brief}-hint`} className="text-xs text-fg-subtle">{t('spaces.cw.form.instrHint')}</p>
              <Textarea id={ids.brief} value={draft.brief} disabled={busy} aria-invalid={problems.includes('brief-long')} aria-describedby={`${ids.brief}-hint ${ids.brief}-count`}
                className="min-h-32 resize-y rounded-md border border-border p-3 focus-visible:border-brand" onChange={(e) => edit({ brief: e.target.value })} />
              <p id={`${ids.brief}-count`} className={cn('text-xs', briefCount > COWORKER_BRIEF_MAX ? 'text-danger' : 'text-fg-subtle')}>{t('spaces.name.count', { length: briefCount, max: COWORKER_BRIEF_MAX })}</p>
            </div>

            {toolsSupported && (
              <fieldset className="flex min-w-0 flex-col gap-2">
                <legend className="mb-1 text-sm font-medium">{t('spaces.cw.form.tools')}</legend>
                {boxesFailed ? <p role="alert" className="text-sm text-danger">{t('spaces.cw.form.toolsFailed')}</p>
                  : !boxes ? <p role="status" className="text-xs text-fg-subtle">{t('spaces.cw.form.toolsLoading')}</p>
                  : <>
                      <p className="text-xs text-fg-subtle">{t('spaces.cw.form.toolsHint')}</p>
                      <ul className="flex flex-col gap-2">
                        {boxes.map((b) => {
                          const on = draft.toolboxes?.includes(b.id) ?? false;
                          return (
                            <li key={b.id} className="flex min-w-0 items-start gap-3">
                              <Switch checked={on} disabled={busy} aria-label={b.label} onCheckedChange={() => edit({ toolboxes: on ? (draft.toolboxes ?? []).filter((x) => x !== b.id) : [...(draft.toolboxes ?? []), b.id] })} />
                              <span className="flex min-w-0 flex-col"><span className="break-words text-sm text-fg">{b.label}</span><span className="break-words text-xs text-fg-subtle">{b.description}</span></span>
                            </li>
                          );
                        })}
                      </ul>
                    </>}
              </fieldset>
            )}

            <fieldset className="flex min-w-0 flex-col gap-2">
              <legend className="mb-1 text-sm font-medium">{t('spaces.cw.mayWrite')}</legend>
              <p className="text-xs text-fg-subtle">{t('spaces.cw.form.spacesHint')}</p>
              {spacesFailed ? <p role="alert" className="text-sm text-danger">{t('spaces.cw.form.spacesFailed')}</p>
                : spaces && spaces.length === 0 ? <p className="text-sm text-fg-muted">{t('spaces.cw.form.noSpaces')}</p>
                : <ul className="flex flex-col gap-2">
                    {(spaces ?? []).map((s) => (
                      <li key={s.id} className="flex min-w-0 items-center gap-3">
                        <Switch checked={draft.spaces.includes(s.id)} disabled={busy} aria-label={s.name} onCheckedChange={() => setForm((f) => ({ ...f, draft: toggleGrant(f.draft, s.id) }))} />
                        <span className="min-w-0 break-words text-sm text-fg">{s.name}</span>
                      </li>
                    ))}
                  </ul>}
              {draft.spaces.length > 0 && (
                <div className="flex flex-col gap-1.5 pt-1">
                  <span id="cw-default-space" className="text-sm font-medium">{t('spaces.cw.form.defaultSpace')}</span>
                  <RadioGroup aria-labelledby="cw-default-space" value={draft.defaultSpace ?? ''} disabled={busy} onValueChange={(v) => edit({ defaultSpace: v || null })}>
                    {[{ id: '', name: t('spaces.cw.form.none') }, ...draft.spaces.map((id) => ({ id, name: spaces?.find((s) => s.id === id)?.name ?? t('spaces.cw.spaceGone') }))].map((o) => (
                      <label key={o.id || 'none'} className="flex min-h-8 min-w-0 items-center gap-2 text-sm"><RadioGroupItem value={o.id} /><span className="min-w-0 break-words">{o.name}</span></label>
                    ))}
                  </RadioGroup>
                </div>
              )}
            </fieldset>

            {error && <p role="alert" className="text-sm text-danger">{error}</p>}
            <DialogFooter className="flex-wrap">
              {mode.kind === 'edit' && <Button type="button" variant="ghost" className="mr-auto" disabled={busy} onClick={() => setConfirmDelete(true)}>{t('spaces.cw.form.delete')}</Button>}
              <Button type="button" variant="ghost" disabled={busy} onClick={onClose}>{t('common.cancel')}</Button>
              <Button type="submit" variant="brand" disabled={busy}>{mode.kind === 'create' ? t('spaces.cw.form.create') : t('common.save')}</Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>
      {confirmDiscard && <ConfirmDelete title={t('spaces.cw.form.discardTitle')} body={t('spaces.cw.form.discardBody')} confirmLabel={t('spaces.cw.form.discard')} onCancel={() => setConfirmDiscard(false)} onConfirm={() => { setConfirmDiscard(false); onClose(); }} />}
      {confirmDelete && mode.kind === 'edit' && <ConfirmDelete title={t('spaces.cw.form.deleteTitle', { name: mode.record.specialist.name })} body={t('spaces.cw.form.deleteBody')} confirmLabel={t('spaces.cw.form.deleteAction')} onCancel={() => setConfirmDelete(false)} onConfirm={() => void remove()} />}
    </>
  );
}
