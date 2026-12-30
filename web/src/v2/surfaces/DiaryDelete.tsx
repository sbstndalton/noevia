import { useEffect, useRef, useState } from 'react';
import { Button } from '../components/ui/button';
import { AlertDialog, AlertDialogCancel, AlertDialogContent, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader, AlertDialogTitle } from '../components/ui/alert-dialog';
import type { DiaryTalk as Talk, TalkState } from '../data/diary-talk';
import { talkSwitch } from '../data/diary-talk-switch';
import type { StorageHealth } from './DiaryStorage';
import type { Turn } from '../lib/diary-talk';
import { formatLongDay } from '../i18n/format';
import { useT, type V2Key } from '../i18n';
import '../i18n/common';
import '../i18n/diary';

/** Why it isn't deleted, where the server knows. Everything else: not finished, and the same again may help. */
const WHY: Record<string, V2Key> = { storageAway: 'diary.del.why.storageAway', storageLogin: 'diary.del.why.storageLogin', byHand: 'diary.del.why.byHand', unclear: 'diary.del.why.unclear', busy: 'diary.del.why.moment', noTalk: 'diary.del.why.noTalk', newer: 'diary.del.why.newer', signedOut: 'diary.del.why.signedOut', serviceTooOld: 'diary.del.why.old', off: 'diary.del.why.old' };
const failure = (r: { code: string; changed: boolean }): V2Key => (r.changed ? 'diary.del.why.half' : WHY[r.code] ?? 'diary.del.why.moment');

/** Only what the talk made itself has a record that goes with it; an entry from elsewhere is not offered. */
export const canDelete = (turn: Turn): boolean => turn.kind === 'talk' && !turn.deleting && ((turn.recorded && !turn.old) || turn.wordsState !== 'saved');
export const canDeleteDay = (turns: readonly Turn[]): boolean => turns.some((x) => x.recorded && !x.old && !x.deleting);

/** What goes, and what doesn't: no sentence promises more than happens (services/diary/agent/deletion.py, core/server/diary-delete.cjs). */
function said(turn: Turn | null, state: TalkState, storage: StorageHealth, older: string | undefined): { goes: (V2Key | number)[]; stays: V2Key[] } {
  const { turns } = state, lead = (x: Turn) => (x.answerState === 'with' ? turns.find((y) => y.id === x.lead) ?? null : x.answerState === 'complete' ? x : undefined);
  /** A number: the answer was for that many messages. */
  const goes: (V2Key | number)[] = [], stays: V2Key[] = [];
  if (turn) {
    const at = lead(turn), many = at?.answers ?? 1;
    goes.push(at && many === 1 ? 'diary.del.all' : 'diary.del.words');
    if (at && many > 1) goes.push(many);
    if (at === null) stays.push(turn.leadNote ? 'diary.del.elsewhereNote' : 'diary.del.elsewhere');
    if (at && at !== turn && at.ownSummary) stays.push('diary.del.ownSummary');
  } else {
    goes.push('diary.del.day');
    if (state.readFailed || turns.some((x) => x.kind === 'page' || !x.recorded || x.old)) goes.push('diary.del.byHand');
    const away = turns.filter((x) => lead(x) === null);
    if (away.length) stays.push(away.some((x) => x.leadNote) ? 'diary.del.elsewhereNote' : 'diary.del.elsewhere');
  }
  const h = storage.health, status = h.state === 'ok' || h.state === 'slow' ? h.status : null;
  stays.push('diary.del.mention', 'diary.del.remembers', 'diary.del.copies');
  if (older) stays.push(older === 'unknown' ? 'diary.del.olderUnknown' : 'diary.del.older');
  if (status?.mode === 'managed' ? status.backup !== 'not_configured' : storage.kind !== 'local') stays.push(status?.mode === 'managed' ? 'diary.del.backup' : 'diary.del.versions');
  return { goes, stays };
}

/** One question, then it is done. The window stays until the server has said that it is gone, or why not. `turn`: that message; null: the whole day. */
export function DeleteQuestion({ turn, day, talk, state, storage, onClose, onGone }: { turn: Turn | null; day: string; talk: Talk; state: TalkState; storage: StorageHealth; onClose: () => void; onGone: (left: boolean) => void }) {
  const t = useT();
  const [busy, setBusy] = useState(false);
  const [why, setWhy] = useState<{ code: string; changed: boolean } | null>(null);
  // What he was asked doesn't change under his eyes while it is being deleted.
  const [{ goes, stays, asked, older }] = useState(() => { const until = talkSwitch().older; return { ...said(turn, state, storage, until), older: until, asked: [...new Set([...state.turns.map((x) => x.id), ...state.recorded])] }; });
  const run = async () => {
    if (busy) return;
    setBusy(true); setWhy(null);
    const end = await talk.remove(turn ? { id: turn.id } : { asked });
    setBusy(false);
    if (end.gone) onGone(end.left); else setWhy(end);
  };
  const named = (on: string) => formatLongDay(new Date(`${on}T12:00:00`), true, t.locale), name = named(day);
  return (
    <AlertDialog open onOpenChange={(open) => { if (!open && !busy) onClose(); }}>
      <AlertDialogContent data-delete-question={turn ? 'message' : 'day'}>
        <AlertDialogHeader>
          <AlertDialogTitle>{t(turn ? 'diary.del.title' : 'diary.del.dayTitle')}</AlertDialogTitle>
          <AlertDialogDescription asChild>
            <div className="flex flex-col gap-3">
              <p className="text-fg">{goes.map((x) => (typeof x === 'number' ? t.plural('diary.del.shared', x) : t(x, { day: name }))).join(' ')} {t('diary.del.noUndo')}</p>
              <p>{stays.map((x) => (x === 'diary.del.older' ? t(x, { until: named(older!) }) : t(x))).join(' ')}</p>
            </div>
          </AlertDialogDescription>
        </AlertDialogHeader>
        <p role="status" className="sr-only">{busy ? t('diary.del.running') : ''}</p>
        {why && <p role="alert" className="text-sm text-danger" data-delete-failed={why.code}>{t(failure(why))}</p>}
        <AlertDialogFooter className="flex-wrap">
          <AlertDialogCancel disabled={busy}>{t(why?.changed ? 'common.close' : 'diary.keepIt')}</AlertDialogCancel>
          {/* Not switched off while it runs: the focus stays where he pressed. */}
          <Button variant="destructive" data-delete-yes="" aria-disabled={busy || undefined} className={busy ? 'opacity-50' : undefined} onClick={() => void run()}>{t(busy ? 'diary.del.running' : why ? 'common.tryAgain' : 'common.delete')}</Button>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}

/** A deletion that was begun and not finished (a crash, a line that broke): said as that. Nothing goes on by itself. He finishes it here without being asked again,
 *  and only what he was asked about then: what was written on that day since stays. */
export function Unfinished({ id, now, talk, onGone }: { id?: string; now: boolean; talk: Talk; onGone: (left: boolean) => void }) {
  const t = useT();
  const [busy, setBusy] = useState(false);
  const [why, setWhy] = useState<{ code: string; changed: boolean } | null>(null);
  const there = useRef(true);
  useEffect(() => { there.current = true; return () => { there.current = false; }; }, []);
  if (now || busy) return <p role="status" className="dt-quiet" data-deleting="now">{t('diary.del.running')}</p>;
  const run = async () => { setBusy(true); const end = await talk.remove(id ? { id } : { finish: true }); if (there.current) setBusy(false); if (end.gone) onGone(end.left); else if (there.current) setWhy(end); };
  return (
    <div role="alert" className="dt-note" data-deleting="left">
      <p>{t(id ? 'diary.del.left' : 'diary.del.leftDay')}{why && WHY[why.code] && !why.changed && <> {t(WHY[why.code]!)}</>}</p>
      <Button size="sm" variant="outline" onClick={() => void run()}>{t('diary.del.finish')}</Button>
    </div>
  );
}
