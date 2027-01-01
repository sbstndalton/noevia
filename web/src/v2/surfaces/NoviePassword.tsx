// A password for Novie's page (data/novie-password.ts): the second way in on the lock screen, setting it, what is open, and the notice that a new device has opened her. What a
// device or the server calls itself is plain text, set apart from the page's own words.
import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore, type FormEvent, type ReactNode } from 'react';
import { Eye, EyeOff, KeyRound, Monitor } from 'lucide-react';
import { useArmed } from '../components/use-armed';
import { Button } from '../components/ui/button';
import { Input } from '../components/ui/input';
import { LEAST, mayClose, type Box, type NoviePassword, type Opening, type PasswordState, type PasswordWhy, type Session } from '../data/novie-password';
import type { Code, NovieTab } from '../data/novie-tab';
import { showDirectionControls } from '../../shared/visible-controls';
import '../i18n/common';
import '../i18n/novie';
import '../i18n/password';
import { activeLocale, useT } from '../i18n';
import { formatMonthDay, formatTime } from '../i18n/format';
import { NewDevice, useKeys } from './NovieKeys';
import './novie-password.css';

export const usePassword = (password: NoviePassword): PasswordState => useSyncExternalStore(password.subscribe, password.snapshot, password.snapshot);
/** Whether this browser knows passkeys at all. */
export const canPasskey = (): boolean => typeof window.PublicKeyCredential === 'function';
/** Whether a password may be typed on this page: it came over https, or from this very computer. */
export const mayType = (): boolean => window.isSecureContext !== false;
type T = ReturnType<typeof useT>;
const TOUCH = 'pointer-coarse:min-h-touch';

const WHY: Partial<Record<Code, Parameters<T>[0]>> = {
  wrong: 'password.wrong', need_passkey: 'password.need.this', code_needed: 'password.code', need_https: 'password.https', away: 'novie.why.away', lost: 'novie.why.lost', update: 'novie.why.update', locked: 'novie.why.locked',
  cancelled: 'novie.why.cancelled', no_passkey: 'novie.why.noPasskey', touch_refused: 'novie.why.refused', challenge_over: 'novie.why.late',
};
/** Why it didn't work. A wrong password and none at all are the same words: her door doesn't say which. */
function says({ code, weak }: PasswordWhy, later: boolean, t: T): string {
  if (code === 'differ') return t('password.set.differ');
  if (code === 'weak') return t(`password.weak.${weak ?? 'any'}`);
  if (code === 'too_many') return t(later ? 'password.tooMany' : 'password.shut');
  return t(WHY[code] ?? 'novie.why.wrong');
}

/** Why nothing was closed, or nothing said for him. */
const notDone = (why: NonNullable<PasswordState['listWhy']>, t: T): string => (why === 'still' ? t('password.open.still') : why === 'more' ? t('password.new.more') : why === 'through' ? t('password.new.through') : why === 'some' ? t('password.open.some') : says({ code: why, weak: null }, true, t));

const inMinutes = (seconds: number) => `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`;
/** The seconds her door still wants, rounded up: never less than it said. */
function useSeconds(ends: number): number {
  const [now, setNow] = useState(() => Date.now()), left = Math.max(0, Math.ceil((ends - now) / 1000));
  useEffect(() => {
    setNow(Date.now());
    if (ends <= Date.now()) return undefined;
    const timer = window.setInterval(() => { setNow(Date.now()); if (ends <= Date.now()) window.clearInterval(timer); }, 250);
    return () => window.clearInterval(timer);
  }, [ends]);
  return left;
}
function Pause({ ends, left }: { ends: number; left: number }) {
  const t = useT();
  // Said once when it begins and once when it is over, not with every second.
  const said = useMemo(() => t('password.pause', { time: inMinutes(Math.max(0, Math.ceil((ends - Date.now()) / 1000))) }), [ends, t]);
  if (!ends) return null;
  return (
    <>
      <p role="timer" aria-live="off" className="np-pause" data-novie-pause={left}>{left > 0 ? t('password.pause', { time: inMinutes(left) }) : t('password.now')}</p>
      <p role="status" className="sr-only">{left > 0 ? said : t('password.now')}</p>
    </>
  );
}

/** One box for a password. What he types stays out of what is drawn: the box and the talk's own object have it, no attribute of the page. */
function Word({ password, box, label, fill, describedBy, invalid, focus }: { password: NoviePassword; box: Box; label: string; fill: 'current-password' | 'new-password'; describedBy?: string; invalid?: boolean; focus?: boolean }) {
  const t = useT();
  const id = useId(), field = useRef<HTMLInputElement>(null);
  const [shown, setShown] = useState(false);
  // Also when it was wiped while the box stands there.
  useLayoutEffect(() => { const el = field.current, word = password.typed(box); if (el && el.value !== word) { el.value = word; if (!word) setShown(false); } });
  useEffect(() => { if (focus) field.current?.focus(); }, [focus]);
  return (
    <div className="np-word">
      <label htmlFor={id}>{label}</label>
      <span>
        <Input id={id} ref={field} type={shown ? 'text' : 'password'} name={fill} autoComplete={fill} autoCapitalize="none" autoCorrect="off" spellCheck={false} className="np-box" data-novie-word={box}
          aria-describedby={describedBy} aria-invalid={invalid || undefined} onChange={(e) => password.type(box, e.target.value)} />
        <Button type="button" variant="ghost" size="icon" className="np-eye" data-novie-word-show={box} aria-label={t(shown ? 'password.hide' : 'password.show')} aria-pressed={shown} onClick={() => setShown((v) => !v)}>{shown ? <EyeOff aria-hidden /> : <Eye aria-hidden />}</Button>
      </span>
    </div>
  );
}
/** For the browser's password manager: an entry of its own, so that it neither takes nor replaces the one for Noevia. */
const Whose = () => <input type="text" name="username" autoComplete="username" value="Novie" readOnly tabIndex={-1} aria-hidden className="sr-only" />;
/** A manager may have filled a box without a word to the page. */
const taken = (password: NoviePassword, form: HTMLFormElement) => { for (const el of form.querySelectorAll<HTMLInputElement>('[data-novie-word]')) { const box = el.dataset.novieWord as Box; if (el.value !== password.typed(box)) password.type(box, el.value); } };

/** On the lock screen, below the passkey; before everything else where the browser has none. While she is locked her door doesn't say whether a password is set, so nothing here says that one opens
 *  her. After he has taken it away here the box goes too, until he says that there is a new one. */
export function UsePassword({ password, first }: { password: NoviePassword; first: boolean }) {
  const t = useT();
  const { can, asked, busy, why, ends, ended, removed } = usePassword(password), left = useSeconds(ends), whyId = useId(), aboutId = useId();
  // Asked again with every reason to be here again: the door may have been away.
  useEffect(() => { void password.look(); });
  useEffect(() => {
    password.here();
    window.addEventListener('pagehide', password.away);
    return () => { window.removeEventListener('pagehide', password.away); password.left(); };
  }, [password]);
  if (!can) return null;
  if (!mayType()) return <p className="nt-one" role="status" data-novie-password-https="">{t('password.https')}</p>;
  const about = removed ? <p role="status" className="np-ended" data-novie-password-taken="">{t('password.lock.removed')}</p> : ended && <p className="np-ended" data-novie-password-ended="">{t('password.lock.ended')}</p>;
  if ((!first || removed) && !asked) return <>{about}<Button type="button" variant="secondary" className={TOUCH} data-novie-password="" onClick={() => password.show()}>{t(removed ? 'password.lock.renewed' : 'password.lock.button')}</Button></>;
  const enter = (e: FormEvent<HTMLFormElement>) => { e.preventDefault(); taken(password, e.currentTarget); void password.enter(); };
  return (
    <>
      {about}
      {/* `post`: should the page's own code ever be missing, the password still isn't put into the address. */}
      <form method="post" className="np-form" data-novie-password-form="" onSubmit={enter}>
        <Whose />
        <Word password={password} box="open" label={t('password.lock.label')} fill="current-password" describedBy={why ? `${whyId} ${aboutId}` : aboutId} invalid={why?.code === 'wrong'} focus={!first} />
        <p id={whyId} role="alert" className="nt-why" data-novie-password-why={why?.code}>{why ? says(why, ends > 0, t) : ''}</p>
        <Pause ends={ends} left={left} />
        <div className="np-acts">
          <Button type="submit" variant={first ? 'brand' : 'secondary'} className={TOUCH} data-novie-password-open="" disabled={busy || left > 0}>{t(busy ? 'password.lock.opening' : 'password.lock.open')}</Button>
          {(!first || removed) && <Button type="button" variant="ghost" className={TOUCH} onClick={() => password.show(false)}>{t('common.cancel')}</Button>}
        </div>
        <p id={aboutId} className="nt-left">{t('password.lock.about')}</p>
        <p className="nt-left" data-novie-password-none="">{t('password.lock.none')}</p>
      </form>
    </>
  );
}

/** What only a passkey may do, and the way to it from here. */
export function NeedsPasskey({ tab, what, children }: { tab: NovieTab; what: 'all' | 'diary' | 'device' | 'key'; children?: ReactNode }) {
  const t = useT();
  const { unlocking, unlockWhy } = useSyncExternalStore(tab.subscribe, tab.snapshot, tab.snapshot);
  return (
    <div className="np-need" tabIndex={-1} data-novie-needs={what}>
      <p>{t(`password.need.${what}`)}</p>
      {children}
      {canPasskey()
        ? <Button type="button" variant="secondary" className={TOUCH} data-novie-with-passkey="" disabled={unlocking} onClick={() => void tab.unlock()}><KeyRound aria-hidden /> {t(unlocking ? 'novie.lock.waiting' : 'novie.lock.button')}</Button>
        : <p className="nt-left">{t('password.need.elsewhere')}</p>}
      <p role="alert" className="nt-why">{unlockWhy ? says({ code: unlockWhy, weak: null }, true, t) : ''}</p>
    </div>
  );
}

const Foreign = ({ name }: { name: string }) => <bdi className="nt-name">{showDirectionControls(name)}</bdi>;
/** Our server's own words for a place, in his language. Anything else is shown as it came. */
function Where({ from }: { from: string | null }) {
  const t = useT(), land = from && /^internet ([A-Z]{2})$/.exec(from)?.[1];
  if (!from) return <>{t('password.open.unknown')}</>;
  if (from === 'internet') return <>{t('password.open.internet')}</>;
  if (!land) return <Foreign name={from} />;
  let country = land;
  try { country = new Intl.DisplayNames(activeLocale(), { type: 'region' }).of(land) ?? land; } catch { /* its two letters, then */ }
  return <>{t('password.open.country', { country })}</>;
}
function when(iso: string): string {
  const at = new Date(iso);
  return at.toDateString() === new Date().toDateString() ? formatTime(at) : `${formatMonthDay(at)}, ${formatTime(at)}`;
}

/** Above the talk: a new device asks (NovieKeys.tsx), and one has opened her with the password. */
export function Notices({ tab }: { tab: NovieTab }) {
  const { with: how } = usePassword(tab.password), { asking, keys } = useKeys(tab.keys);
  // With a password he can't answer that, so it isn't offered, but said.
  const less = how === 'password' && (asking ? 'device' : keys?.list.some((k) => !k.noted) ? 'key' : null);
  return (
    <>
      {how !== 'password' ? <NewDevice keys={tab.keys} /> : less && <div className="nt-new-key"><section className="nt-told" role="status"><NeedsPasskey tab={tab} what={less} /></section></div>}
      <NewSignIn tab={tab} />
      <Gone tab={tab} />
    </>
  );
}
/** Her door keeps the openings and her list can't be read, twice in a row: somebody may have been here, and that is said although there is nothing to show. */
const blind = (s: PasswordState): boolean => s.names && !s.list && s.unread > 1;
function NewSignIn({ tab }: { tab: NovieTab }) {
  const t = useT();
  const { password } = tab, state = usePassword(password), news = password.news(), busy = state.closing !== null, { unsure } = state;
  if (state.openings) return <Openings tab={tab} state={state} />;
  if (!news.length && !unsure && !blind(state)) return null;
  const may = state.with === 'passkey', all = news.map((s) => s.session);
  /** Her door takes the answer for one of them; or there is only one. Otherwise there is one answer for all, below the last. */
  const each = state.names || news.length === 1;
  return (
    <div className="nt-new-key">
      {news.map((s) => (
        <section key={s.session} className="nt-told np-new" data-novie-new-sign-in="" role="status" aria-label={t('password.new.title')}>
          <div>
            <p className="font-semibold">{t('password.new.title')}</p>
            <p>{s.name ? <Foreign name={s.name} /> : t('password.open.noName')} · {t('password.open.password')} · <time dateTime={s.opened}>{when(s.opened)}</time> · <Where from={s.from} /></p>
            <p className="nt-left">{t(may ? 'password.new.about' : 'password.new.less')}</p>
          </div>
          <div className="np-acts">
            {may && each && <Answer which={s.session} data-novie-was-me="" disabled={busy} press={() => void password.known([s.session])}>{t('password.new.me')}</Answer>}
            <Answer which={s.session} data-novie-not-me="" disabled={busy} press={() => void (may ? password.notMe(s.session) : password.shutNew(s.session))}>{t(state.closing === s.session ? 'password.open.closing' : may ? 'password.new.notMe' : 'password.open.close')}</Answer>
          </div>
        </section>
      ))}
      {may && !each && <div className="np-acts"><Answer which={all.join(' ')} data-novie-were-me="" disabled={busy} press={() => void password.known(all)}>{t('password.new.allMe')}</Answer></div>}
      <Became tab={tab} state={state} notices={news.length > 0 || blind(state)} />
    </div>
  );
}
/** A notice goes only when her door has said so. Until then what became of the press stands below it, or that nobody can say who is open. */
function Became({ tab, state, notices }: { tab: NovieTab; state: PasswordState; notices: boolean }) {
  const t = useT();
  const { password } = tab, { unsure, listWhy: why } = state, busy = state.closing !== null;
  return (
    <>
      {notices && why && (
        <div className="nt-told" data-novie-new-why={why}>
          <p role="alert">{!state.list && why !== 'through' ? t('password.open.away') : notDone(why, t)}</p>
          {why !== 'more' && <Button type="button" size="sm" variant="secondary" className={TOUCH} data-novie-new-again="" disabled={busy} onClick={() => void password.again()}>{t('common.tryAgain')}</Button>}
        </div>
      )}
      {unsure && (
        <section className="nt-told" data-novie-unsure={unsure} role="alert">
          <p>{t(unsure === 'works' ? 'password.new.works' : 'password.new.unsure')}</p>
          {unsure === 'works'
            ? <Answer which="works" data-novie-unsure-remove="" disabled={state.busy} press={() => void password.remove().then(() => { if (tab.snapshot().at === 'open') tab.keys.show(); })}>{t('password.gone.remove')}</Answer>
            : <Button type="button" size="sm" variant="secondary" className={TOUCH} data-novie-unsure-again="" onClick={() => void password.check()}>{t('common.tryAgain')}</Button>}
        </section>
      )}
    </>
  );
}

const FEW = 3;
const HOW: Record<string, Parameters<T>[0]> = { locked: 'password.past.locked', closed: 'password.past.closed', closed_by_password: 'password.past.byPassword', time: 'password.past.time', password: 'password.past.password' };
/** Every opening with the password that nobody has answered for, open or over: from what, when, from where and how it ended. Her door keeps them, and his answer, so no other device asks again.
 *  An answer counts for what stands here and for nothing else. */
function Openings({ tab, state }: { tab: NovieTab; state: PasswordState }) {
  const t = useT();
  const { password } = tab, all = password.waiting(), [whole, setWhole] = useState(false), { closing, dropped, unsure } = state, busy = closing !== null;
  if (!all.length && !dropped && !unsure && !blind(state)) return null;
  const may = state.with === 'passkey', shown = whole ? all : all.slice(0, FEW), ids = shown.map((o) => o.session), fresh = all.length === 1 && all[0]!.new;
  // While her list doesn't come nobody knows whether it is still open.
  const how = (o: Opening) => (o.ended ? t(HOW[o.how ?? ''] ?? 'password.past.over', { time: when(o.ended) }) : state.list ? t('password.past.open') : '');
  return (
    <div className="nt-new-key">
      {(all.length > 0 || dropped > 0) && (
        <section className="nt-told np-new np-past" data-novie-openings={all.length} role="status">
          <p className="font-semibold">{fresh ? t('password.new.title') : t.plural('password.past.title', Math.max(1, all.length))}</p>
          {shown.length > 0 && (
            <ul>
              {shown.map((o) => (
                <li key={o.session} data-novie-opening={o.session}>
                  <div>
                    <p>{o.name ? <Foreign name={o.name} /> : t('password.open.noName')}{o.new && all.length > 1 && <> · {t('password.past.new')}</>} · <time dateTime={o.opened}>{when(o.opened)}</time> · <Where from={o.from} /></p>
                    {how(o) && <p className="nt-left">{how(o)}</p>}
                  </div>
                  {(may || !o.ended) && <Answer which={o.session} data-novie-not-me="" disabled={busy} press={() => void (may ? password.notMe(o.session) : password.shutNew(o.session))}>{t(closing === o.session ? 'password.open.closing' : may ? 'password.new.notMe' : 'password.open.close')}</Answer>}
                </li>
              ))}
            </ul>
          )}
          {dropped > 0 && <p className="nt-left" data-novie-openings-dropped={dropped}>{t.plural('password.past.dropped', dropped)}</p>}
          <p className="nt-left">{t(may ? 'password.new.about' : 'password.past.less')}</p>
          <div className="np-acts">
            {may && ids.length > 0
              ? <Answer which={ids.join(' ')} data-novie-were-me={String(ids.length)} disabled={busy} press={() => void password.known(ids)}>{t(ids.length > 1 ? 'password.new.allMe' : 'password.new.me')}</Answer>
              : <Answer which={ids.join(' ') || 'dropped'} data-novie-openings-read="" press={() => password.readHere(ids)}>{t('novie.keys.read')}</Answer>}
            {all.length > shown.length && <Button type="button" size="sm" variant="secondary" className={TOUCH} data-novie-openings-more="" onClick={() => setWhole(true)}>{t.plural('password.past.more', all.length - shown.length)}</Button>}
            <Button type="button" size="sm" variant="ghost" className={TOUCH} data-novie-openings-look="" onClick={() => tab.keys.show()}>{t('password.gone.look')}</Button>
          </div>
        </section>
      )}
      <Became tab={tab} state={state} notices={all.length > 0 || blind(state)} />
    </div>
  );
}
/** New devices that were here and can't be shown any more. Her door gives only their number, so no name and no time. One may even be open: it is new only the first time, so if it came back
 *  it stands in the list like any other. So this says that nobody knows, and leads to the list, where he can close them. */
function Gone({ tab }: { tab: NovieTab }) {
  const t = useT();
  const { password } = tab, state = usePassword(password), { gone, with: how, set, closing, busy } = state;
  if (!gone) return null;
  const off = closing !== null || busy, which = `gone ${gone}`;
  return (
    <div className="nt-new-key">
      <section className="nt-told np-new" data-novie-gone={gone} role="status">
        <div>
          <p className="font-semibold">{t.plural('password.gone.title', gone)}</p>
          <p>{t.plural('password.gone.about', gone)}</p>
          {set && <p className="nt-left">{t(how === 'passkey' ? 'password.gone.what' : 'password.gone.less')}</p>}
        </div>
        <div className="np-acts">
          <Answer which={which} data-novie-gone-read="" press={() => password.read()}>{t('novie.keys.read')}</Answer>
          <Answer which={which} data-novie-gone-look="" press={() => tab.keys.show()}>{t('password.gone.look')}</Answer>
          {set && how === 'passkey' && <Answer which={which} data-novie-gone-remove="" disabled={off} press={() => void password.remove().then(() => { if (tab.snapshot().at === 'open') tab.keys.show(); })}>{t('password.gone.remove')}</Answer>}
        </div>
      </section>
    </div>
  );
}
/** The notice comes by itself, perhaps under a finger that was meant for something else: only a press meant for it counts. */
function Answer({ which, press, children, ...rest }: { which: string; press: () => void; children: ReactNode; disabled?: boolean } & Record<`data-${string}`, string>) {
  return <Button type="button" size="sm" variant="secondary" className={TOUCH} {...rest} {...useArmed('once', which, press)}>{children}</Button>;
}

/** In "What opens Novie", below her keys: her password, and what is open right now. */
export function HerPassword({ tab }: { tab: NovieTab }) {
  const { password } = tab, state = usePassword(password);
  const known = state.set !== null;
  useEffect(() => {
    password.here();
    window.addEventListener('pagehide', password.away);
    return () => { window.removeEventListener('pagehide', password.away); password.left(); };
  }, [password]);
  useEffect(() => {
    if (!known) return undefined;
    void password.list();
    const timer = window.setInterval(() => { if (document.visibilityState === 'visible') void password.list(); }, 20_000);
    return () => window.clearInterval(timer);
  }, [password, known]);
  if (!known) return null; // an older door
  return <><Setting tab={tab} state={state} /><Open password={password} state={state} /></>;
}

export function Setting({ tab, state }: { tab: NovieTab; state: PasswordState }) {
  const t = useT();
  const { password } = tab, { set, with: how, form, said, busy, why, ends } = state, title = useId();
  const [asks, setAsks] = useState(false), left = useSeconds(ends);
  useEffect(() => { if (!set || form) setAsks(false); }, [set, form]);
  return (
    <section className="np-part" aria-labelledby={title} data-novie-password-set={String(set)}>
      <h3 id={title}>{t('password.set.title')}</h3>
      <p role="status" className="np-said" data-novie-password-said={said ?? undefined}>{said ? t(said === 'closed' ? 'password.new.closed' : said === 'set' ? 'password.set.done' : 'password.set.removed') : ''}</p>
      {!form && <p>{t(set ? 'password.set.is' : 'password.set.none')}</p>}
      {how !== 'passkey' ? <><NeedsPasskey tab={tab} what="all" />{set && password.mayRemove() && <Remove password={password} state={state} asks={asks} setAsks={setAsks} left={ends > 0} />}</> : form && !mayType() ? <p>{t('password.https')}</p> : form ? <NewPassword password={password} state={state} left={left} /> : (
        <>
          {asks && <p role="status">{t('password.set.removeAsk')}</p>}
          <div className="np-acts">
            {asks ? (
              <>
                <Button type="button" variant="destructive" className={TOUCH} data-novie-password-remove-yes="" disabled={busy} onClick={() => void password.remove()}>{t('password.set.removeYes')}</Button>
                <Button type="button" variant="ghost" className={TOUCH} onClick={() => setAsks(false)}>{t('common.cancel')}</Button>
              </>
            ) : (
              <>
                <Button type="button" variant="secondary" className={TOUCH} data-novie-password-change="" disabled={busy} onClick={() => password.change()}>{t(set ? 'password.set.change' : 'password.set.button')}</Button>
                {set && <Button type="button" variant="ghost" className={TOUCH} data-novie-password-remove="" disabled={busy} onClick={() => setAsks(true)}>{t('password.set.remove')}</Button>}
              </>
            )}
          </div>
          <p role="alert" className="nt-why">{why ? says(why, ends > 0, t) : ''}</p>
        </>
      )}
    </section>
  );
}
/** On a page that the password has opened: taking it away only makes less open. This page closes with it. */
function Remove({ password, state: { busy, why }, asks, setAsks, left }: { password: NoviePassword; state: PasswordState; asks: boolean; setAsks: (v: boolean) => void; left: boolean }) {
  const t = useT();
  return (
    <>
      {asks && <p role="status">{t('password.set.removeHere')}</p>}
      <div className="np-acts">
        {asks ? (
          <>
            <Button type="button" variant="destructive" className={TOUCH} data-novie-password-remove-yes="" disabled={busy} onClick={() => void password.remove()}>{t('password.set.removeYes')}</Button>
            <Button type="button" variant="ghost" className={TOUCH} onClick={() => setAsks(false)}>{t('common.cancel')}</Button>
          </>
        ) : <Button type="button" variant="secondary" className={TOUCH} data-novie-password-remove="" disabled={busy} onClick={() => setAsks(true)}>{t('password.gone.remove')}</Button>}
      </div>
      <p role="alert" className="nt-why">{why ? says(why, left, t) : ''}</p>
    </>
  );
}
function NewPassword({ password, state, left }: { password: NoviePassword; state: PasswordState; left: number }) {
  const t = useT();
  const { signs, easy, why, ends, busy, set } = state, aboutId = useId(), howId = useId(), whyId = useId();
  const save = (e: FormEvent<HTMLFormElement>) => { e.preventDefault(); taken(password, e.currentTarget); void password.save(); };
  return (
    <form method="post" className="np-form" data-novie-password-new="" onSubmit={save}>
      <Whose />
      <p id={aboutId}>{t('password.set.about')} {set && t('password.set.closes')}</p>
      <Word password={password} box="first" label={t('password.set.new')} fill="new-password" describedBy={`${aboutId} ${howId}`} invalid={why?.code === 'weak'} focus />
      <p id={howId} className="nt-left" data-novie-password-signs={signs}>{easy ? t(`password.set.${easy}`) : signs >= LEAST ? t('password.set.enough') : t('password.set.count', { count: signs })}</p>
      <Word password={password} box="second" label={t('password.set.again')} fill="new-password" describedBy={why ? whyId : undefined} invalid={why?.code === 'differ'} />
      <p id={whyId} role="alert" className="nt-why" data-novie-password-why={why?.code}>{why ? says(why, ends > 0, t) : ''}</p>
      <Pause ends={ends} left={left} />
      <div className="np-acts">
        <Button type="submit" variant="brand" className={TOUCH} data-novie-password-save="" disabled={busy || left > 0}>{t(busy ? 'password.set.saving' : 'password.set.save')}</Button>
        <Button type="button" variant="ghost" className={TOUCH} data-novie-password-cancel="" disabled={busy} onClick={() => password.change(false)}>{t('common.cancel')}</Button>
      </div>
    </form>
  );
}

export function Open({ password, state }: { password: NoviePassword; state: PasswordState }) {
  const t = useT();
  const { list, listWhy, closing, with: how, droppedInAll } = state, title = useId();
  const others = list?.filter((s) => !s.here && mayClose(state, s)) ?? [], only = !!list && list.some((s) => !mayClose(state, s));
  const line = (s: Session) => {
    const since = t('password.open.since', { time: when(s.opened) }), name = s.here ? t('password.open.here') : s.name ? null : t('password.open.noName');
    return (
      <li key={s.session} data-novie-session={s.session} data-here={s.here || undefined}>
        <Monitor aria-hidden className="size-4" />
        <div>
          <p>{name ? <b>{name}</b> : <Foreign name={s.name!} />}{s.here && s.name && <> · <Foreign name={s.name} /></>}</p>
          <p className="nt-left">{t(s.with === 'password' ? 'password.open.password' : 'password.open.passkey')}, {since}, {t('password.open.last', { time: when(s.last) })}{s.with === 'password' && <>, <Where from={s.from} /></>}</p>
        </div>
        {mayClose(state, s) && <Button type="button" size="sm" variant="secondary" className={TOUCH} data-novie-session-close="" disabled={closing !== null} aria-label={t('password.open.closeThis', { name: name ?? showDirectionControls(s.name!), since })} onClick={() => void password.shut(s.session)}>{t(closing === s.session ? 'password.open.closing' : 'password.open.close')}</Button>}
      </li>
    );
  };
  return (
    <section className="np-part" aria-labelledby={title} data-novie-sessions={list?.length ?? ''}>
      <h3 id={title}>{t('password.open.title')}</h3>
      {list && <ul className="np-open">{list.map(line)}</ul>}
      {!list && listWhy && <p>{t('password.open.away')}</p>}
      <p role="alert" className="nt-why">{listWhy && (list || listWhy === 'through' || listWhy === 'some') ? notDone(listWhy, t) : ''}</p>
      {!list && listWhy && <div className="np-acts"><Button type="button" variant="secondary" className={TOUCH} onClick={() => void password.again()}>{t('common.tryAgain')}</Button></div>}
      {droppedInAll > 0 && <p className="nt-left" data-novie-dropped-in-all={droppedInAll}>{t.plural('password.past.dropped', droppedInAll)}</p>}
      {only && <p className="nt-left">{t('password.open.onlyPassword')}</p>}
      <div className="np-acts">
        {others.length > 0 && <Button type="button" variant="secondary" className={TOUCH} data-novie-close-others="" disabled={closing !== null} onClick={() => void password.shutOthers()}>{t(closing === 'others' ? 'password.open.closing' : 'password.open.others')}</Button>}
        {how === 'passkey' && !!list?.length && <Button type="button" variant="ghost" className={TOUCH} data-novie-close-all="" disabled={closing !== null} onClick={() => void password.shutAll()}>{t(closing === 'all' ? 'password.open.closing' : 'password.open.all')}</Button>}
      </div>
    </section>
  );
}
