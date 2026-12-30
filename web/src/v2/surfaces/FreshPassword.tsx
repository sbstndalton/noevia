// "Use a password instead", beside every button that asks for a passkey: a box in the same place, for this one thing (data/novie-fresh.ts). One component for all places.
import { useEffect, useId, useLayoutEffect, useRef, useSyncExternalStore, type FormEvent, type KeyboardEvent, type ReactNode } from 'react';
import { Button } from '../components/ui/button';
import { takesPassword, type Fresh, type FreshFor, type FreshKind } from '../data/novie-fresh';
import '../i18n/common';
import '../i18n/password';
import { useT } from '../i18n';
import { Pause, useSeconds, Whose, Word } from './password-box';
import './novie-password.css';

const TOUCH = 'pointer-coarse:min-h-touch';
/** What her door (or her computer) takes here. `none`: it would, but no password is set. `older`: it doesn't know this, and then the place says what it always said. */
export type FreshDoor = 'takes' | 'none' | 'older';

export function FreshPassword({ fresh, what, of, door, ends, held = false, code = false, only = false, opens, send }: {
  fresh: Fresh; what: FreshFor;
  /** The one it is for. Another one closes the box. */
  of: string;
  door: FreshDoor; ends: number;
  /** Not yet, or no more: he hasn't read it to its end, or its time is over. */
  held?: boolean;
  /** Her door takes the recovery code here. */
  code?: boolean;
  /** There is no passkey's button beside it: then this one says what it does, and is "instead" of nothing. */
  only?: boolean;
  /** A place with a rule of its own for what a press needs draws the button itself. */
  opens?: (label: string, open: () => void) => ReactNode;
  send: (word: string, kind: FreshKind) => Promise<void>;
}) {
  const t = useT();
  const { at, busy, why } = useSyncExternalStore(fresh.subscribe, fresh.snapshot, fresh.snapshot), left = useSeconds(ends), whyId = useId(), aboutId = useId();
  const ways = useRef<HTMLDivElement>(null), was = useRef(false);
  const mine = at?.what === what && at.of === of ? at : null;
  useLayoutEffect(() => { fresh.only(what, of); }, [fresh, what, of]);
  // Another page, and the browser that puts this one away.
  useEffect(() => { window.addEventListener('pagehide', fresh.close); return () => { window.removeEventListener('pagehide', fresh.close); fresh.left(what); }; }, [fresh, what]);
  // Back to the button he came from, not to nowhere.
  useEffect(() => { if (was.current && !mine) ways.current?.querySelector('button')?.focus(); was.current = !!mine; }, [mine]);
  const pass = door === 'takes' && takesPassword(what);
  if (!mine) {
    const label = t(only ? `password.fresh.${what}.do` : 'password.fresh.button'), open = () => fresh.open(what, of);
    return (
      <div ref={ways} className="np-acts" data-novie-fresh={what}>
        {pass && (opens ? opens(label, open) : <Button type="button" variant="secondary" className={TOUCH} data-novie-fresh-open="password" onClick={open}>{label}</Button>)}
        {code && door !== 'older' && <Button type="button" variant="ghost" className={TOUCH} data-novie-fresh-open="code" onClick={() => fresh.open(what, of, 'code')}>{t('password.fresh.code.button')}</Button>}
        {door === 'none' && takesPassword(what) && <p className="nt-left" data-novie-fresh-none="">{t('password.fresh.none')}</p>}
      </div>
    );
  }
  const isCode = mine.kind === 'code', off = busy || held || (!isCode && left > 0);
  const enter = (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    if (off) return;
    const filled = e.currentTarget.querySelector<HTMLInputElement>('[data-novie-word]')?.value; // a manager may have filled it without a word to the page
    if (filled && filled !== fresh.typed()) fresh.type('fresh', filled);
    void fresh.enter(send);
  };
  // Only the box goes, not the window it stands in.
  const key = (e: KeyboardEvent) => { if (e.key === 'Escape' && !busy) { e.preventDefault(); e.stopPropagation(); fresh.close(); } };
  return (
    <form method="post" className="np-form" data-novie-fresh={what} data-novie-fresh-kind={mine.kind} onSubmit={enter} onKeyDown={key}>
      {!isCode && <Whose />}
      <Word words={fresh} box="fresh" label={t(isCode ? 'password.fresh.code.label' : `password.fresh.${what as Exclude<FreshFor, 'key' | 'open'>}.label`)} fill={isCode ? 'off' : 'current-password'} describedBy={why ? `${whyId} ${aboutId}` : aboutId} invalid={why === 'wrong'} focus />
      <p id={whyId} role="alert" className="nt-why" data-novie-fresh-why={why ?? undefined}>{why ? t(why === 'wrong' ? (isCode ? 'password.fresh.code.wrong' : 'password.fresh.wrong') : why === 'too_many' ? 'password.tooMany' : why === 'long' ? 'password.weak.long' : why === 'lost' ? 'password.fresh.lost' : 'password.fresh.not') : ''}</p>
      {!isCode && <Pause ends={ends} left={left} />}
      <div className="np-acts">
        <Button type="submit" variant="brand" className={TOUCH} data-novie-fresh-send="" disabled={off}>{t(busy ? 'password.fresh.busy' : `password.fresh.${what}.do`)}</Button>
        <Button type="button" variant="ghost" className={TOUCH} disabled={busy} data-novie-fresh-cancel="" onClick={fresh.close}>{t('common.cancel')}</Button>
      </div>
      <p id={aboutId} className="nt-left">{t(what === 'diary' ? 'password.fresh.diary.about' : what === 'open' ? 'password.fresh.open.about' : 'password.fresh.about')}</p>
    </form>
  );
}
