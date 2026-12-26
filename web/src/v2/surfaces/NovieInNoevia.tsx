import { useCallback, useEffect, useId, useRef, useState } from 'react';
import { Button } from '../components/ui/button';
import { Switch } from '../components/ui/switch';
import { DoorError, fetchDoor, fetchDoorEntries, setDoor as sendDoor, type Connections, type Door, type DoorEntry } from '../data/novie-in-noevia';
import { useSession } from '../data/session';
import '../i18n/door';
import { useT } from '../i18n';
import { formatDateTime, formatMonthDay, formatTime } from '../i18n/format';

// Settings > Devices: "Novie can work in Noevia", one switch with what it lets her do today, and below it what she did last. Nothing at all is
// drawn until the server has said that this account has it. The switch only ever shows what the server answered: "off" appears when it is off.

const LOOK_MS = 20_000;
const FIRST = 5;

/** What the last tap led to. '' says nothing. Only a sentence: what is known about the door never hangs on it, because the next tap changes it. */
type Note = '' | 'cutting' | 'opening' | 'cut' | 'closing' | 'off' | 'stillOn' | 'notOn' | 'onAgain' | 'offAgain' | 'unclear';
const WRONG: readonly Note[] = ['stillOn', 'notOn', 'onAgain', 'offAgain', 'unclear'];

/** A sentence about a tap goes as soon as a later answer says something else. "Still closing" is true for a moment only, and nobody tells when it's over. */
const stillTrue = (note: Note, on: boolean): Note =>
  note === 'unclear' || note === 'closing' || (on ? ['cut', 'off', 'notOn', 'offAgain'] : ['stillOn', 'onAgain']).includes(note) ? '' : note;

export function NovieInNoevia() {
  const { user } = useSession();
  return user.role === 'admin' ? <DoorCard /> : null;
}

function DoorCard() {
  const t = useT();
  const id = useId();
  const [door, setDoor] = useState<Door | null>(null);
  const [absent, setAbsent] = useState(false);
  const [blind, setBlind] = useState(false); // the last look failed, and the door is there
  const [heardAt, setHeardAt] = useState(0); // when the server last said what `door` holds
  // An "on" that got no answer at all may have worked. Until the server says something, no position is shown and the way to turn it off is there.
  const [maybeOn, setMaybeOn] = useState(false);
  const [note, setNote] = useState<Note>('');
  const [busy, setBusy] = useState(false);
  const [entries, setEntries] = useState<DoorEntry[] | null>(null);
  const [listFailed, setListFailed] = useState(false);
  const [all, setAll] = useState(false);
  const seq = useRef(0);
  const listSeq = useRef(0);
  const busyNow = useRef(false);
  const known = useRef(false); // the server has said once that this account has the door
  const box = useRef<HTMLElement>(null);

  const show = useCallback((next: Door) => { known.current = true; setDoor(next); setHeardAt(Date.now()); setBlind(false); setMaybeOn(false); }, []);

  const loadList = useCallback(async () => {
    const mine = ++listSeq.current;
    try {
      const next = await fetchDoorEntries();
      if (mine === listSeq.current) { setEntries(next); setListFailed(false); }
    } catch { if (mine === listSeq.current) setListFailed(true); }
  }, []);

  const look = useCallback(async () => {
    if (busyNow.current) return;
    const mine = ++seq.current;
    try {
      const next = await fetchDoor();
      if (mine !== seq.current) return; // a tap made meanwhile has the newer answer
      show(next); setNote((n) => stillTrue(n, next.on));
      void loadList();
    } catch (e) {
      if (mine !== seq.current) return;
      if (e instanceof DoorError && e.absent) { setAbsent(true); return; }
      if (e instanceof DoorError && e.unavailable) known.current = true;
      if (!known.current) return;
      setBlind(true);
      // What a tap led to was true when it was said. Now nobody knows: the line about the last look takes its place.
      setNote((n) => (n === 'unclear' ? n : ''));
    }
  }, [loadList, show]);

  useEffect(() => () => { seq.current++; listSeq.current++; }, []);
  useEffect(() => {
    if (absent) return undefined;
    void look();
    const visible = () => { if (!document.hidden) void look(); };
    const timer = window.setInterval(visible, LOOK_MS);
    document.addEventListener('visibilitychange', visible);
    return () => { window.clearInterval(timer); document.removeEventListener('visibilitychange', visible); };
  }, [absent, look]);

  const turn = async (on: boolean) => {
    if (busyNow.current) return;
    busyNow.current = true;
    const mine = ++seq.current;
    setBusy(true); setNote(on ? 'opening' : 'cutting');
    let next: Door | null = null;
    let connections: Connections = null;
    let gone = false;
    let took = true; // the server took the tap: what is different now was changed after it
    try { ({ door: next, connections } = await sendDoor(on)); } catch (e) {
      if (e instanceof DoorError) connections = e.connections;
      took = !on && e instanceof DoorError && e.unavailable; // an "off" holds also when it can't be saved
      // Whatever went wrong, show what the server holds now.
      try { next = await fetchDoor(); } catch (again) { gone = again instanceof DoorError && again.absent; }
    }
    busyNow.current = false;
    if (mine !== seq.current) return;
    setBusy(false);
    if (gone) { setAbsent(true); return; }
    if (!next) {
      if (on) setMaybeOn(true);
      setBlind(true); setNote('unclear');
      return;
    }
    show(next);
    if (next.on === on) setNote(on ? '' : connections === 'closed' ? 'cut' : connections ?? 'off');
    else if (took) setNote(on ? 'offAgain' : 'onAgain');
    else setNote(on ? 'notOn' : 'stillOn');
    void loadList();
  };

  // A control that was off while it worked, or is gone now, has dropped the keyboard: hand it back to the switch.
  const worked = useRef(false);
  useEffect(() => {
    if (busy) { worked.current = true; return; }
    if (!worked.current) return;
    worked.current = false;
    if (!document.activeElement || document.activeElement === document.body) box.current?.querySelector<HTMLElement>('[role="switch"], button')?.focus({ preventScroll: true });
  }, [busy]);

  if (absent || (!door && !blind)) return null;
  const title = t('door.title');
  const since = door?.changedAt ? t(door.on ? 'door.onSince' : 'door.offSince', { when: formatDateTime(door.changedAt) }) : '';
  const cannotCheck = blind && door && !maybeOn ? t(door.on ? 'door.lastOn' : 'door.lastOff', { when: shortWhen(heardAt) }) : '';
  const quiet = note || cannotCheck ? '' : door ? since : t('door.unknown');
  const unsaved = !!door && !door.on && !door.saved && !maybeOn;
  const shown = all ? entries : entries?.slice(0, FIRST);

  return (
    <section ref={box} aria-labelledby={`${id}-title`} data-novie-door={!door || maybeOn ? 'unknown' : door.on ? 'on' : 'off'} className="flex flex-col rounded-lg bg-surface">
      <div className="flex min-h-touch items-center gap-3 p-3">
        <div className="flex min-w-0 flex-1 flex-col gap-0.5">
          <h3 id={`${id}-title`} className="text-sm text-fg">{title}</h3>
          <p id={`${id}-what`} className="break-words text-xs text-fg-muted">{t('door.what')}</p>
        </div>
        {door && !maybeOn && (
          <span className="flex min-h-touch items-center">
            <Switch aria-label={title} aria-describedby={`${id}-what`} checked={door.on} disabled={busy} onCheckedChange={(on) => void turn(on)} />
          </span>
        )}
      </div>
      <div className="flex flex-col gap-1 px-3 pb-3 text-xs text-fg-muted">
        {door && !door.hasKey && <p data-novie-door-key="">{t('door.noKey')}</p>}
        {quiet && <p data-novie-door-since="">{quiet}</p>}
        <div role="status" className={note || cannotCheck || unsaved ? 'flex flex-col gap-1' : '-mt-1'}>
          {note && <p data-novie-door-note={note} className={WRONG.includes(note) ? 'text-warning' : undefined}>{t(`door.note.${note}`)}</p>}
          {cannotCheck && <p data-novie-door-blind="" className="text-warning">{cannotCheck}</p>}
          {unsaved && <p data-novie-door-unsaved="" className="text-warning">{t('door.notSaved')}</p>}
        </div>
        {(!door || unsaved || maybeOn) && (
          <Button size="sm" variant="secondary" className="min-h-touch self-start" disabled={busy} onClick={() => void turn(false)}>{t(unsaved ? 'door.save' : 'door.turnOff')}</Button>
        )}
      </div>
      {door && (entries || listFailed) && (
        <div className="mx-3 flex flex-col gap-1 border-t border-border py-3">
          <h4 id={`${id}-last`} className="text-xs font-medium text-fg-muted">{t('door.last')}</h4>
          {listFailed && <p data-novie-door-list-failed="" className="text-xs text-warning">{t(entries ? 'door.listOld' : 'door.listFailed')}</p>}
          {entries?.length === 0 && <p className="text-xs text-fg-muted">{t('door.nothing')}</p>}
          {!!shown?.length && (
            <ul id={`${id}-list`} aria-labelledby={`${id}-last`} className="flex flex-col">
              {shown.map((e, i) => <Did key={`${e.at}-${i}`} entry={e} />)}
            </ul>
          )}
          {entries && entries.length > FIRST && (
            <Button size="sm" variant="ghost" className="-ml-3 min-h-touch self-start" aria-expanded={all} aria-controls={`${id}-list`} onClick={() => setAll(!all)}>{t(all ? 'door.less' : 'door.more')}</Button>
          )}
        </div>
      )}
    </section>
  );
}

/** The words of an entry's kind. "other" is not a key of its own name: the catalogue keeps `.other` for plurals. */
function kindKey({ kind, diary }: DoorEntry) {
  if (kind === 'chat' && diary) return 'door.kind.diaryChat';
  return kind === 'other' ? 'door.kind.else' : `door.kind.${kind}` as const;
}

/** Short enough for a small phone: today only the time, this year no year. */
function shortWhen(at: number): string {
  const then = new Date(at);
  const now = new Date();
  if (then.toDateString() === now.toDateString()) return formatTime(at);
  return then.getFullYear() === now.getFullYear() ? `${formatMonthDay(at)}, ${formatTime(at)}` : formatDateTime(at);
}

function Did({ entry }: { entry: DoorEntry }) {
  const t = useT();
  const result = entry.result === 'ok' ? '' : t(`door.result.${entry.result}`);
  const about = [
    entry.project ? entry.project.name ?? t('door.deleted') : '',
    entry.times > 1 ? t('door.times', { count: entry.times }) : '',
  ].filter(Boolean).join(' · ');
  return (
    <li className="flex flex-col py-1.5">
      <span className="flex items-baseline gap-3">
        <span data-novie-door-kind="" className="min-w-0 flex-1 break-words text-sm text-fg">{t(kindKey(entry))}</span>
        <time dateTime={new Date(entry.at).toISOString()} className="shrink-0 text-xs tabular-nums text-fg-muted">{shortWhen(entry.at)}</time>
      </span>
      {(about || result) && <span data-novie-door-facts="" className={`break-words text-xs text-fg-muted ${about ? '' : 'first-letter:uppercase'}`}>{[about, result].filter(Boolean).join(' · ')}</span>}
    </li>
  );
}
