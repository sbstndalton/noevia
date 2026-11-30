import { useId, useState, type ReactNode } from 'react';
import { ArrowLeft } from 'lucide-react';
import { Button } from '../components/ui/button';
import { Input } from '../components/ui/input';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '../components/ui/dialog';
import {
  AlertDialog, AlertDialogAction, AlertDialogCancel, AlertDialogContent, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader, AlertDialogTitle,
} from '../components/ui/alert-dialog';
import { SPACE_NAME_MAX } from '../../shared/spaces-limits';
import { noSpaceAction, spaceNameProblem } from '../lib/spaces-model';
import { useT } from '../i18n';
import '../i18n/spaces';
import '../i18n/common';

/** A back link that reads as a sentence: "← All Spaces". */
export function BackLink({ label, onClick }: { label: string; onClick: () => void }) {
  return <Button variant="ghost" size="sm" className="-ml-2 w-fit max-w-full" onClick={onClick}><ArrowLeft /><span className="truncate">{label}</span></Button>;
}

/** A calm message in place of a list or a page: a title, one line, and at most one way forward. */
export function Notice({ title, children, action, alert }: { title: string; children?: ReactNode; action?: ReactNode; alert?: boolean }) {
  return (
    <div role={alert ? 'alert' : undefined} className="flex flex-col items-start gap-2 rounded-lg border border-border bg-surface p-5">
      <h2 className="text-base font-medium text-fg">{title}</h2>
      {children && <p className="break-words text-sm text-fg-muted">{children}</p>}
      {action}
    </div>
  );
}

/** Name a Space (create or rename). The limit is a count beside the field, never a silent cut-off. `onSubmit` throws a fixed sentence to show. */
export function NameDialog({ title, confirmLabel, initial, onSubmit, onClose }: {
  title: string; confirmLabel: string; initial: string; onSubmit: (name: string) => Promise<void>; onClose: () => void;
}) {
  const t = useT();
  const [name, setName] = useState(initial);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const field = useId();
  const length = [...name.trim()].length;
  const problem = spaceNameProblem(name);
  const submit = async () => {
    if (busy) return;
    if (problem) { setError(problem); return; }
    setBusy(true); setError('');
    try { await onSubmit(name.trim()); onClose(); }
    catch (e) { setError(e instanceof Error ? e.message : noSpaceAction()); setBusy(false); }
  };
  return (
    <Dialog open onOpenChange={(o) => { if (!o && !busy) onClose(); }}>
      <DialogContent>
        <DialogHeader><DialogTitle>{title}</DialogTitle><DialogDescription>{t('spaces.name.desc')}</DialogDescription></DialogHeader>
        <form className="flex flex-col gap-3" onSubmit={(e) => { e.preventDefault(); void submit(); }}>
          <label htmlFor={field} className="text-sm">{t('spaces.name.label')}</label>
          <Input id={field} value={name} autoFocus disabled={busy} aria-invalid={!!error} aria-describedby={`${field}-count`} onChange={(e) => { setName(e.target.value); setError(''); }} />
          <p id={`${field}-count`} className={length > SPACE_NAME_MAX ? 'text-xs text-danger' : 'text-xs text-fg-subtle'}>{t('spaces.name.count', { length, max: SPACE_NAME_MAX })}</p>
          {error && <p role="alert" className="text-sm text-danger">{error}</p>}
          <DialogFooter>
            <Button type="button" variant="ghost" disabled={busy} onClick={onClose}>{t('common.cancel')}</Button>
            <Button type="submit" variant="brand" disabled={busy}>{confirmLabel}</Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

/** A confirmation that says what will be lost. */
export function ConfirmDelete({ title, body, confirmLabel, onConfirm, onCancel }: { title: string; body: string; confirmLabel: string; onConfirm: () => void; onCancel: () => void }) {
  const t = useT();
  return (
    <AlertDialog open onOpenChange={(o) => { if (!o) onCancel(); }}>
      <AlertDialogContent>
        <AlertDialogHeader><AlertDialogTitle className="break-words">{title}</AlertDialogTitle><AlertDialogDescription>{body}</AlertDialogDescription></AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>{t('common.cancel')}</AlertDialogCancel>
          <AlertDialogAction onClick={onConfirm}>{confirmLabel}</AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}

/** A page just made opens with its title field focused (once). */
let freshPage: string | null = null;
export const markFresh = (id: string) => { freshPage = id; };
export const takeFresh = (id: string): boolean => { const v = freshPage === id; if (v) freshPage = null; return v; };
