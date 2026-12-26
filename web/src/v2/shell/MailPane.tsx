// "Connect Gmail" (Settings, Accounts & AI): one card for each mailbox the server names. Google's own page asks for the sign-in, as a whole page with its address in
// view; Noevia never sees a password, and this page never sees a key, a subject or a sender. Which sentence is true is decided in lib/mail-model.ts.
import { useCallback, useEffect, useRef, useState } from 'react';
import { MAIL_IDS, disconnectMail, fetchMailAccounts, startMailConnect, type MailAccount, type MailEnd, type MailId, type MailRead } from '../../shared/mail-api';
import {
  AlertDialog, AlertDialogAction, AlertDialogCancel, AlertDialogContent, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader, AlertDialogTitle,
} from '../components/ui/alert-dialog';
import { Button, buttonVariants } from '../components/ui/button';
import { useT, type Translate } from '../i18n';
import '../i18n/common';
import '../i18n/settings';
import { END_WORDS, GOOGLE_CONNECTIONS, WAIT_MS, resultWords, stateWords } from '../lib/mail-model';
import { forgetMailReturn, keptMailReturn, type MailReturn } from '../lib/mail-return';
import { cn } from '../lib/utils';

/** How often a mailbox on its way is asked about, at most for WAIT_MS. */
const LOOK_MS = 15_000;

type Note = { result: MailReturn['result'] } | { end: MailEnd } | { say: 'already' | 'nothing' };

export interface MailState {
  read: MailRead | null;
  /** Said once, at its mailbox (or above them all when it names none). */
  notes: Partial<Record<MailId | 'all', Note>>;
  busy: Partial<Record<MailId, 'connect' | 'disconnect'>>;
  reload: () => Promise<void>;
  connect: (id: MailId) => Promise<void>;
  disconnect: (id: MailId) => Promise<void>;
}

const leavePage = (url: string): void => { window.location.assign(url); };

/** The mailboxes, read when `on`, and again when the person comes back to the page. `leave` goes to Google's page in this same window: a phone blocks a second one. */
export function useMail(on: boolean, leave: (url: string) => void = leavePage): MailState {
  const [read, setRead] = useState<MailRead | null>(null);
  const [back] = useState(() => keptMailReturn());
  const [notes, setNotes] = useState<MailState['notes']>(() => (back ? { [back.id ?? 'all']: { result: back.result } } : {}));
  const [busy, setBusy] = useState<MailState['busy']>({});
  // A second press can come before the button is drawn as pressed.
  const pressed = useRef(new Set<MailId>());
  const newest = useRef(0);
  const waiting = useRef(new Map<MailId, number>());
  // Said once: the next visit does not hear it again.
  useEffect(() => { if (on && back) forgetMailReturn(); }, [on, back]);

  const note = useCallback((id: MailId, n: Note | undefined) => setNotes((cur) => { const { all: _all, ...rest } = cur; return { ...rest, [id]: n }; }), []);
  const free = useCallback((id: MailId) => { pressed.current.delete(id); setBusy((cur) => ({ ...cur, [id]: undefined })); }, []);

  const reload = useCallback(async () => {
    const mine = ++newest.current;
    const next = await fetchMailAccounts();
    if (mine !== newest.current) return;
    if (next.kind === 'accounts') {
      const now = Date.now();
      next.accounts = next.accounts.map((a) => {
        const since = waiting.current.get(a.id);
        if (a.state === 'waiting') {
          if (since === undefined) waiting.current.set(a.id, now);
          else if (now - since >= WAIT_MS) { setNotes((cur) => (cur[a.id] ? cur : { ...cur, [a.id]: { say: 'nothing' } })); return { ...a, state: 'none' as const }; }
          return a;
        }
        waiting.current.delete(a.id);
        // It was on its way here, and nothing came of it.
        if (since !== undefined && a.state === 'none') setNotes((cur) => (cur[a.id] ? cur : { ...cur, [a.id]: { say: 'nothing' } }));
        return a;
      });
    }
    setRead(next);
  }, []);

  const looks = read?.kind === 'accounts' && read.accounts.some((a) => a.state === 'waiting');
  useEffect(() => {
    if (!on) return undefined;
    void reload();
    const look = () => { if (document.visibilityState !== 'hidden') void reload(); };
    // Back from Google with the browser's own Back: the page can be the very one that was left, its button still pressed.
    const shown = (e: PageTransitionEvent) => { if (!e.persisted) return; pressed.current.clear(); setBusy({}); void reload(); };
    window.addEventListener('pageshow', shown);
    document.addEventListener('visibilitychange', look);
    return () => { newest.current += 1; window.removeEventListener('pageshow', shown); document.removeEventListener('visibilitychange', look); };
  }, [on, reload]);
  useEffect(() => {
    if (!on || !looks) return undefined;
    const timer = window.setInterval(() => { if (document.visibilityState !== 'hidden') void reload(); }, LOOK_MS);
    return () => window.clearInterval(timer);
  }, [on, looks, reload]);

  const connect = useCallback(async (id: MailId) => {
    if (pressed.current.has(id)) return;
    pressed.current.add(id);
    setBusy((cur) => ({ ...cur, [id]: 'connect' })); note(id, undefined);
    waiting.current.delete(id);
    const start = await startMailConnect(id);
    if (start.kind === 'go') { leave(start.url); return; } // the button stays pressed until the page is left
    note(id, start.kind === 'already' ? { say: 'already' } : { result: start.kind });
    free(id);
    void reload();
  }, [free, leave, note, reload]);

  const disconnect = useCallback(async (id: MailId) => {
    if (pressed.current.has(id)) return;
    pressed.current.add(id);
    setBusy((cur) => ({ ...cur, [id]: 'disconnect' })); note(id, undefined);
    const end = await disconnectMail(id);
    await reload();
    note(id, { end });
    free(id);
  }, [free, note, reload]);

  return { read, notes, busy, reload, connect, disconnect };
}

/** One line for a closed section: the state of each mailbox, nothing before the server has answered. */
export function mailSummary(t: Translate, read: MailRead | null): string {
  if (!read) return t('common.loading');
  if (read.kind === 'hidden') return '';
  if (read.kind === 'failed') return t('settings.mail.unknown').replace(/\.$/, '');
  const word = (a: MailAccount) => t(a.state === 'connected' ? 'settings.mail.connected' : a.state === 'waiting' ? 'settings.mail.short.waiting' : a.state === 'ended' ? 'settings.mail.short.ended' : a.state === 'other_rights' ? 'settings.mail.short.otherRights' : a.state === 'unknown' ? 'settings.mail.unknown' : 'settings.mail.none');
  // One line, like the other sections': no full stop at its end.
  const short = (a: MailAccount) => word(a).replace(/\.$/, '');
  // The same for all of them is said once. Otherwise only those that are not connected are named: that is what there is to see to, and both would not fit on a phone.
  const words = new Set(read.accounts.map(short));
  if (words.size <= 1) return [...words].join('');
  return read.accounts.filter((a) => a.state !== 'connected').map((a) => `${t(`settings.mail.name.${a.id}`)}: ${short(a)}`).join(' · ');
}

const BEFORE = ['settings.mail.before.who', 'settings.mail.before.chat', 'settings.mail.before.open', 'settings.mail.before.end'] as const;
const DOT = { connected: 'bg-success', waiting: 'bg-fg-subtle', none: 'border border-fg-subtle', ended: 'bg-warning', other_rights: 'bg-warning', unknown: 'bg-warning' } as const;

function noteWords(t: Translate, n: Note | undefined, a: MailAccount | null): string {
  if (!n) return '';
  if ('result' in n) return resultWords(t, n.result, a);
  if ('end' in n) return t(END_WORDS[n.end]);
  return n.say === 'already' ? t('settings.mail.already') : t('settings.mail.nothing');
}

/** Inside a phone's section the section is the card: no box in a box, and the sentences get the whole width. */
const box = (plain: boolean) => (plain ? 'border-t border-border pt-4 first:border-t-0 first:pt-0' : 'rounded-xl bg-surface p-4');

function MailCard({ account: a, mail, plain }: { account: MailAccount; mail: MailState; plain: boolean }) {
  const t = useT();
  const [ask, setAsk] = useState(false);
  const n = mail.notes[a.id];
  const said = noteWords(t, n, a);
  const [local, domain] = (a.address ?? '').split('@');
  const busy = mail.busy[a.id];
  const name = t(`settings.mail.name.${a.id}`);
  const promises = a.state !== 'unknown' && a.state !== 'other_rights';
  const offers = a.state === 'none' || a.state === 'ended' || a.state === 'waiting';
  const connectWord = busy === 'connect' ? t('settings.mail.opening') : t(a.state === 'waiting' ? 'settings.mail.startAgain' : a.state === 'ended' ? 'settings.mail.connectAgain' : 'settings.mail.connect');
  return (
    <section data-mail={a.id} data-mail-state={a.state} aria-labelledby={`mail-${a.id}`} className={cn('flex flex-col gap-3', box(plain))}>
      <div className="flex min-w-0 flex-col gap-1">
        <h3 id={`mail-${a.id}`} className="text-base font-medium text-fg">{name}</h3>
        {a.address && a.state !== 'none' && <p data-mail-address="" dir="ltr" className="text-sm text-fg wrap-anywhere">{local}@<wbr />{domain}</p>}
        <div data-mail-says="" className="flex items-start gap-2 text-sm text-fg-muted">
          <span aria-hidden data-status-dot={a.state === 'connected' ? 'ok' : a.state} className={cn('mt-1.5 size-2 shrink-0 rounded-full', DOT[a.state])} />
          <span className="flex min-w-0 flex-col gap-0.5">{stateWords(t, a).map((s) => <span key={s}>{s}</span>)}</span>
        </div>
      </div>
      <p role="status" data-mail-note={said ? (n && 'result' in n ? n.result : n && 'end' in n ? n.end : 'note') : undefined} className={said ? 'max-w-prose text-sm text-fg' : 'sr-only'}>
        {said}
        {said && n && 'end' in n && n.end === 'here' && <> <a data-mail-google="" className="text-brand underline-offset-4 hover:underline max-md:flex max-md:min-h-touch max-md:items-center" href={GOOGLE_CONNECTIONS} target="_blank" rel="noopener noreferrer">{t('settings.mail.googleLink')}</a></>}
      </p>
      {/* With rights this page did not expect, or no answer, it promises nothing about them. */}
      {promises && <p data-mail-what="" className="max-w-prose text-sm text-fg-muted">{t(`settings.mail.${a.state === 'connected' ? 'can' : 'what'}.${a.id}`)}</p>}
      {a.id === 'novie' && promises && <p className="max-w-prose text-sm text-fg-muted">{t('settings.mail.novieDrafts')}</p>}
      {a.id === 'his' && a.state === 'none' && (
        <div data-mail-before="" className="flex flex-col gap-2">
          <h4 className="text-sm font-medium text-fg">{t('settings.mail.before.title')}</h4>
          <ul className="flex max-w-prose list-disc flex-col gap-1.5 pl-5 text-sm text-fg-muted">{BEFORE.map((k) => <li key={k}>{t(k)}</li>)}</ul>
        </div>
      )}
      <div className="flex flex-wrap gap-2">
        {offers && <Button size="sm" variant={a.state === 'waiting' ? 'secondary' : 'brand'} data-mail-connect="" aria-label={`${connectWord}: ${name}`} className="max-md:min-h-touch" disabled={!!busy} onClick={() => void mail.connect(a.id)}>{connectWord}</Button>}
        {(a.state === 'connected' || a.state === 'other_rights') && <Button size="sm" variant="secondary" data-mail-disconnect="" aria-label={`${t('settings.mail.disconnect')}: ${name}`} className="max-md:min-h-touch" disabled={!!busy} onClick={() => setAsk(true)}>{t(busy === 'disconnect' ? 'settings.mail.disconnecting' : 'settings.mail.disconnect')}</Button>}
        {a.state === 'unknown' && <Button size="sm" variant="secondary" data-mail-retry="" aria-label={`${t('common.tryAgain')}: ${name}`} className="max-md:min-h-touch" onClick={() => void mail.reload()}>{t('common.tryAgain')}</Button>}
      </div>
      <AlertDialog open={ask} onOpenChange={setAsk}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t(`settings.mail.ask.${a.id}`)}</AlertDialogTitle>
            <AlertDialogDescription>{t('settings.mail.ask.body')}</AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t('common.cancel')}</AlertDialogCancel>
            <AlertDialogAction data-mail-disconnect-yes="" className={buttonVariants({ variant: 'destructive' })} onClick={() => { setAsk(false); void mail.disconnect(a.id); }}>{t('settings.mail.disconnect')}</AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </section>
  );
}

/** Nothing until the server has answered, and nothing for an account it has no mail for. */
export function MailCards({ mail, plain = false }: { mail: MailState; plain?: boolean }) {
  const t = useT();
  const { read } = mail;
  if (!read) return <p role="status" data-mail-loading="" className="text-sm text-fg-muted">{t('common.loading')}</p>;
  if (read.kind === 'hidden') return null;
  const listed = read.kind === 'accounts' ? read.accounts.map((a) => a.id) : [];
  // What belongs to no mailbox in the list is said above them.
  const all = noteWords(t, mail.notes.all ?? MAIL_IDS.filter((id) => !listed.includes(id)).map((id) => mail.notes[id]).find(Boolean), null);
  return (
    <div data-mail-pane="" className="flex flex-col gap-4">
      {all && <p role="status" data-mail-note="all" className={cn('text-sm text-fg', box(plain))}>{all}</p>}
      {read.kind === 'failed' ? (
        <div role="alert" data-mail-failed="" className={cn('flex flex-wrap items-center gap-3 text-sm text-fg-muted', box(plain))}>
          <span className="min-w-0 flex-1">{t('settings.mail.unknown')}</span>
          <Button size="sm" variant="secondary" data-mail-retry="" className="max-md:min-h-touch" onClick={() => void mail.reload()}>{t('common.tryAgain')}</Button>
        </div>
      ) : read.accounts.map((a) => <MailCard key={a.id} account={a} mail={mail} plain={plain} />)}
    </div>
  );
}

/** The sidebar's Mail page. */
export function MailPagePane() {
  const mail = useMail(true);
  const none = mail.read?.kind === 'hidden';
  useEffect(() => { if (none) window.location.replace('#/settings/providers'); }, [none]);
  return <MailCards mail={mail} />;
}
