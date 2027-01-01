// Noevia's start page where it is Novie's (`#/agents`): the talk with her, and nothing before it. Her answers go through the chat's own safe renderer; what
// she asks to run is shown as plain text, by this app, from the real command.
import { Component, Fragment, lazy, memo, Suspense, useCallback, useContext, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore, type DragEvent, type ReactNode, type RefObject } from 'react';
import { ArrowDown, ArrowUp, ChevronDown, ChevronUp, FileText, KeyRound, Mic, Plus, RotateCw, Smartphone, Square, X } from 'lucide-react';
import { ApprovalCard, ApproveButton, DenyButton, type Missed } from '../components/ApprovalCard';
import { showEnd, showStart, useSeen } from '../components/use-seen';
import { CanAllow } from '../components/CanAllow';
import { mayTakeFocus } from '../components/use-armed';
import { Button } from '../components/ui/button';
import { Textarea } from '../components/ui/textarea';
import { useFeature } from '../data/features';
import { Hearing, putIn, type HearDeps, type HearWhy } from '../data/hearing';
import { SessionContext } from '../data/session';
import { cn } from '../lib/utils';
import { useHeldPlace } from '../lib/held-place';
import { JustBefore } from '../lib/just-before';
import { useOneAtATime, useQuestionRoom } from '../lib/question-room';
import { useRunFoot } from '../lib/run-foot';
import { useTallBox } from '../lib/tall-box';
import { LONGEST_S } from '../lib/plain-sound';
import { useIsMobile } from '../lib/use-mobile';
import { useMovingBackground } from '../lib/moving-background';
import { hourOf, questionOf, tooLongForNow, useNovieTab, type Card, type Code, type Doing, type Failed, type Line, type NoteSummary, type NovieState, type NovieTab, type Waiting } from '../data/novie-tab';
import { MOST_FILES, type Attached, type FileWhy } from '../data/novie-files';
import { AgentStopSection } from '../shell/Rail';
import { useSurfaceOccluded } from '../shell/surface-occluded';
import { SurfaceLayout } from '../shell/SurfaceLayout';
import { goPath } from '../shell/routes';
import { LevelButton } from './NovieLevel';
import { NovieRichText } from './NovieCards';
import { NovieScreenCard } from './NovieScreenCard';
import { workspaceHash } from '../data/workspaces';
import { Message, OwnRow, QuoteButton, quoteIntoBox } from './NovieWords';
import { front } from '../front';
import { ChatBoxEnd, ChatTools, StopSign, notNow, stopOf, type Stops, type When } from '../next/chat/ChatTools';
import { ChatWaiting } from '../next/chat/ChatWaiting';
import { TaskOfferCard } from '../next/chat/TaskOfferCard';
import { Locked as NextLocked } from '../next/chat/Locked';
import { MessageActs } from '../next/chat/MessageActs';
import { OpensHerWanted } from '../next/chat/OpensHerWanted';
import { Beside } from '../next/chat/Beside';
import { TaskAsk, useTaskAsk } from '../next/chat/TaskAsk';
import { questionAbove } from '../next/chat/place';
import '../next/chat/box.css';
import '../next/chat/question.css';
import { NoviePictures } from './NoviePictures';
import { FreshTalk, TalkMoved, TalksButton, useTalkPlace } from './NovieTalks';
import { NovieMadeCards, NovieMadeOpen } from './NovieMade';
import { AddThisDevice, HerKeys, useKeys } from './NovieKeys';
import { NovieLogButton, NovieLogPane, useLogPlace } from './NovieLog';
import { NovieLiveLine } from '../next/chat/NovieLiveLine';
import { HerPassword, Notices, UsePassword, canPasskey, mayType, usePassword } from './NoviePassword';
import { NovieThingCards, NovieThingClosedNotice, NovieThingHost, useThingSideLayout } from './NovieThings';
import { useNovieThings, type NovieThingsStore } from '../data/novie-things';
import type { NovieMadeStore } from '../data/novie-made';
import { previewTool } from './NoviePreview';
import { BehindContext } from './NovieView';
import { composerKeyAction, useAccountPreferences } from '../../shared/user-preferences';
import { showDirectionControls } from '../../shared/visible-controls';
import { activeLocale, useT } from '../i18n';
import { formatDay, formatList, formatLongDay, formatMonthDay, formatTime } from '../i18n/format';
import { NOTICE_KIND_NOVIE_WROTE, createHerePinger, fetchNotices, noticesAvailableCached, pingNoticesHere } from '../../shared/phone-notice';
import '../i18n/common';
import '../i18n/novie';
import '../i18n/password';
import './novie-chat.css';

export const WHY = {
  bad_request: 'novie.why.wrong', door_failed: 'novie.why.wrong', not_found: 'novie.why.wrong', already_sent: 'novie.why.wrong', too_large: 'novie.why.tooLarge', locked: 'novie.why.locked',
  touch_refused: 'novie.why.refused', need_passkey: 'password.need.this', need_https: 'password.https', challenge_over: 'novie.why.late', approval_over: 'novie.why.over', too_many: 'novie.why.tooMany', away: 'novie.why.away', lost: 'novie.why.lost',
  update: 'novie.why.update', cancelled: 'novie.why.cancelled', no_passkey: 'novie.why.noPasskey', not_now: 'novie.why.cancelled', full: 'novie.why.full', not_read: 'novie.why.notRead', unfinished: 'novie.why.filesAgain', no_older: 'novie.why.noOlder',
  moved_on: 'novie.why.wrong', other_text: 'novie.why.wrong', not_kept: 'novie.why.wrong', one_at_a_time: 'novie.why.tooMany', busy: 'novie.why.tooMany', wrong_number: 'novie.why.wrong', key_known: 'novie.why.wrong', keys_full: 'novie.why.wrong', other_chat: 'novie.why.otherChat', typed_on: 'novie.why.changed', changed: 'novie.ask.changed',
  wrong: 'password.wrong', weak: 'password.weak.any', code_needed: 'password.code',
} as const satisfies Record<Code, string>;
const FAILED = { kept: 'novie.failed.kept', back: 'novie.failed.back', silent: 'novie.failed.silent', away: 'novie.failed.away', gone: 'novie.failed.gone', model: 'novie.failed.model', too_long: 'novie.failed.tooLong', door: 'novie.failed', failed: 'novie.failed' } as const satisfies Record<Failed, string>;
const HEAR_WHY = {
  refused: 'novie.hear.refused', not_ready: 'novie.hear.notReady', reload: 'novie.hear.reload', none: 'novie.hear.none', in_use: 'novie.hear.inUse', cannot: 'novie.hear.cannot', nothing: 'novie.hear.nothing', too_long: 'novie.hear.tooLong',
  busy: 'novie.hear.busy', no_room: 'novie.hear.noRoom', away: 'novie.hear.away', broken: 'novie.hear.broken',
} as const satisfies Record<HearWhy, string>;
const TOLD = { going: 'novie.sending', step: 'novie.told.step', thought: 'novie.told.thought', read: 'novie.told.read', next: 'novie.told.next', asking: 'novie.told.asking' } as const;
const FILE_WHY = {
  too_large: 'novie.file.tooLarge', empty: 'novie.file.empty', heic: 'novie.file.heic', no_room: 'novie.file.noRoom', no_folder: 'novie.file.noFolder', file_broken: 'novie.file.broken',
  locked: 'novie.why.locked', lost: 'novie.file.lost', too_old: 'novie.file.tooOld', gone: 'novie.file.gone', wrong: 'novie.why.wrong',
} as const satisfies Record<FileWhy, string>;
const OUTCOME = { once: 'novie.over.once', deny: 'novie.over.deny', expired: 'novie.over.expired', stopped: 'novie.over.stopped' } as const;

/** The moving background: fetched only when somebody has switched it on, and her page is the same without it, also when it can't be fetched. */
const NovieDots = lazy(() => import('./NovieDots').then((m) => ({ default: m.NovieDots }), () => ({ default: (() => null) as unknown as typeof import('./NovieDots').NovieDots })));

/** Whatever goes wrong with it, her page goes on, as without it. */
class OnlyForTheEye extends Component<{ children: ReactNode }, { failed: boolean }> {
  state = { failed: false };
  static getDerivedStateFromError() { return { failed: true }; }
  render() { return this.state.failed ? null : this.props.children; }
}

function awayTime(iso: string, nowMs: number): string {
  const at = new Date(iso), now = new Date(nowMs);
  const sameDay = at.getFullYear() === now.getFullYear() && at.getMonth() === now.getMonth() && at.getDate() === now.getDate();
  return sameDay ? formatTime(at) : `${formatMonthDay(at)}, ${formatTime(at)}`;
}

/** The same in the narrow bar under her name: within twelve hours the time alone can't be misread, also past midnight; later, the day alone. The note on the page says both. */
function awayInBar(iso: string, nowMs: number): string {
  const at = new Date(iso), both = awayTime(iso, nowMs);
  return at.getTime() - nowMs < 12 * 3600_000 ? formatTime(at) : both === formatTime(at) ? both : formatMonthDay(at);
}

/** Who asks him something that waits five minutes at most, for a window or a page that lies where the talk would be. */
export function useWhoAsks(state: NovieState, tab: NovieTab): 'question' | 'device' | null {
  const asking = useKeys(tab.keys).asking !== null;
  // Her question waits until its time is over; from then on nothing in a window says that she asks, also before her door has been asked again.
  const ends = state.card ? state.cardEnds : 0, [ended, setEnded] = useState(0), over = !!state.card && (ended === ends || ends <= Date.now());
  useEffect(() => {
    if (!ends) return undefined;
    const timer = window.setTimeout(() => setEnded(ends), Math.max(0, ends - Date.now()));
    return () => window.clearTimeout(timer);
  }, [ends]);
  return state.at !== 'open' ? null : state.card ? (over ? null : 'question') : asking ? 'device' : null;
}

export function NovieChat({ tab: given }: { tab?: NovieTab }) {
  const t = useT();
  const user = useContext(SessionContext)?.user;
  const [all, tab] = useNovieTab(user?.id ?? '', given);
  // What she asks in the talk of a task stands there (NovieTasks.tsx) and nowhere else.
  const state = useMemo(() => (all.card?.task ? { ...all, card: null } : all), [all]);
  const isMobile = useIsMobile();
  const splitRef = useRef<HTMLDivElement>(null);
  const side = useThingSideLayout(splitRef);
  const { at } = state;
  const away = tab.awayUntil();
  const awayAt = away ? awayTime(away, tab.clock()) : '';
  const occluded = useSurfaceOccluded();
  // Without notices on this server nothing is asked about them.
  const notices = useFeature('notices').on;
  useNovieHerePing(notices && at === 'open' && !occluded);
  const up = at === 'open' && state.mood === 'awake' && !state.live && !state.card ? upTo(tab.doing(), t) : null;
  // Her hour is over when its time has come: then her door is asked how she is, and until it has said so there is no word at the top.
  const hour = hourOf(state), slept = useStillAhead(hour, tab, () => void tab.hourOver()) === null && hour !== null;
  // "Answering" only once she has begun, as below. Until her first sign the top says nothing: another message can be before his. The space keeps the line's height.
  const answers = state.live?.began === false ? '\u00a0' : t('novie.answering');
  const line = at === 'locked' ? t('novie.locked') : at === 'checking' ? t('novie.checking')
    : at === 'unreachable' ? t('novie.away')
    : state.live?.lost ? t('novie.noLine')
    : state.mood === 'away' && away ? t('novie.awayShort', { time: awayInBar(away, tab.clock()) })
    : state.mood === 'away' ? t('novie.away')
    : state.card ? t('novie.waitsForYou')
    : state.live && !state.live.run && !state.live.asleepUntil ? t('novie.sending')
    : state.live && !state.live.asleepUntil ? answers
    : slept && !state.card ? (tab.hourUnsaid() ? '\u00a0' : state.mood === 'answering' ? answers : t(state.mood === 'asleep' ? 'novie.asleep' : 'novie.here'))
    : !tab.sure() ? t('novie.checking')
    : state.mood === 'asleep' && state.wakes ? t('novie.asleepShort', { time: formatTime(new Date(state.wakes)) })
    : state.mood === 'asleep' ? t('novie.asleep') : up?.says ?? t('novie.here');
  // On a phone an open list lies over the whole page. What asks him something waits five minutes only, so it stands on the list then, one at a time and hers first, as on the page.
  const openThing = useNovieThings(tab.things).openId !== null, covered = openThing && !side;
  const behind = useWhoAsks(state, tab);
  const moving = useMovingBackground();
  // Locked, the page says it itself.
  const how = at === 'locked' ? null : <small>{line}</small>;
  // In the new front end the frame's header has her name and a word on what she is doing (next/Frame.tsx). What that word can't say, until when she sleeps or is away or that the line is
  // gone, stands in the quiet place below it.
  const framed = front() === 'next', until = framed && at === 'open' && !state.card && (state.live?.lost || (state.mood === 'away' && !!away) || (state.mood === 'asleep' && !!state.wakes && !slept)) ? line : null;
  // What she does, beside the talk or in its place: her question, and a device that asks, come before it. Opened with the password he can't answer that device: then the log doesn't wait for it, and it is said on the log.
  // Not in the new front end yet: it has no place for it.
  const canAnswer = usePassword(tab.password).with !== 'password', first = at !== 'open' ? null : state.card ? 'question' : behind === 'device' && canAnswer ? 'device' : null;
  const log = useLogPlace(tab.log, side, first), beneath = log.over && !framed, clock = useCallback(() => tab.clock(), [tab]), logs = at === 'open' && !framed;
  const logButton = logs && !(side && log.state.open) && <NovieLogButton log={tab.log} place={log} />, logPane = logs && (side ? log.state.open : log.over) && <NovieLogPane log={tab.log} state={log.state} side={side} clock={clock} top={beneath && <div className="nt-over-list"><Notices tab={tab} /></div>} />;
  return (
    <BehindContext.Provider value={behind}>
    <SurfaceLayout bare runs ownHeading calm actions={isMobile && (at === 'open' || logButton) ? <>{at === 'open' && <TalksButton talks={tab.chats} />}{logButton}</> : undefined} title={isMobile && !framed ? <span className="nt-bar"><b>Novie</b>{how}</span> : 'Novie'}>
      <div ref={splitRef} className="nt-split">
        <section className="nt" data-novie-tab={at} data-asks={state.card ? '' : undefined} data-log-over={beneath ? '' : undefined} aria-label="Novie">
          {isMobile || framed ? <h1 className="sr-only">Novie</h1> : <header className="nt-bar"><h1>Novie</h1>{how}{logButton}</header>}
          {/* The quiet place under her name. What she is doing stands in it, so nothing moves when that comes and goes. */}
          <div className="nt-sky">{up?.more && !logPane && <p className="nt-up" data-novie-doing={state.doing?.kind}>{up.more}</p>}{until && <p className="nt-up" data-next-until="">{until}</p>}{!logPane && <NovieLiveLine state={state} tab={tab} />}</div>
          {moving && at === 'open' && <OnlyForTheEye><Suspense fallback={null}><NovieDots state={state} tab={tab} asks={behind === 'question' ? state.card!.request : null} /></Suspense></OnlyForTheEye>}
          <p role="status" className="sr-only">{line}</p>
          {at === 'open' && !state.card && !covered && !beneath && <Notices tab={tab} />}
          {at === 'open' && (framed ? <OpensHerWanted tab={tab} /> : <HerKeys keys={tab.keys}><HerPassword tab={tab} /></HerKeys>)}
          {at === 'checking' ? null
            : at === 'locked' ? (framed ? <NextLocked state={state} tab={tab} /> : <Locked state={state} tab={tab} />)
            : at === 'unreachable' ? <Unreachable why={state.why ?? 'lost'} tab={tab} />
            : <Talk key={state.talk} state={state} tab={tab} name={user?.displayName || user?.username || ''} awayAt={awayAt} side={side} covered={covered} beneath={beneath} />}
          {!side && logPane}
        </section>
        {side && logPane}
        {framed && at === 'open' && !openThing && <Beside tab={tab} asks={!!state.card} />}
        {at === 'open' && <NovieThingHost store={tab.things} side={side} top={covered && <div className="nt-over-list">{state.card ? <Ask key={state.card.request} card={state.card} state={state} tab={tab} /> : <Notices tab={tab} />}</div>} />}
      </div>
    </SurfaceLayout>
    </BehindContext.Provider>
  );
}

/** The steps and places this page has words for. One from a newer door has none, and is not shown. */
const STEPS = new Set<unknown>(['planning', 'memory', 'reading', 'looking', 'listening', 'searching', 'browsing', 'writing', 'drawing', 'terminal', 'screen', 'helping', 'asking', 'tool', 'thinking'] satisfies NonNullable<Doing['step']>[]);
const PLACES = new Set<unknown>(['t3', 'phone', 'terminal', 'tab'] satisfies NonNullable<Doing['where']>[]);
/** What she is doing while she isn't here: a few words beside her name, and below what is known of it. Her own words are plain text. Nothing is said that nobody knows. */
function upTo(doing: Doing | null, t: ReturnType<typeof useT>): { says: string; more: string } | null {
  if (doing?.kind !== 'elsewhere' && doing?.kind !== 'own') return null;
  const { words, done, of, step, where, thread, since } = doing;
  const what = words ? (done !== null && of !== null ? t('novie.doing.counted', { words, done, of }) : words) : thread && doing.kind === 'elsewhere' ? t('novie.doing.thread', { thread }) : null;
  return {
    says: t(doing.kind === 'own' ? 'novie.doing.own' : where && PLACES.has(where) ? `novie.doing.in.${where}` : 'novie.doing.elsewhere'),
    more: [what, step && STEPS.has(step) && t(`novie.doing.${step}`), since !== null && t('novie.doing.since', { time: formatTime(new Date(since)) })].filter(Boolean).join(' · '),
  };
}

function Middle({ title, children }: { title?: string; children: ReactNode }) {
  return <div className="nt-middle">{title && <h2>{title}</h2>}{children}</div>;
}

/** Tells the server every 30 s while Novie's page is visible, unlocked, and notices are on for this account. */
function useNovieHerePing(unlocked: boolean) {
  const unlockedRef = useRef(unlocked);
  unlockedRef.current = unlocked;
  const pingerRef = useRef<ReturnType<typeof createHerePinger> | null>(null);
  useEffect(() => {
    const pinger = createHerePinger({
      isActive: () => unlockedRef.current && (typeof document === 'undefined' || document.visibilityState === 'visible'),
      ensureAvailable: async () => {
        const cached = noticesAvailableCached();
        if (cached !== null) return cached;
        const res = await fetchNotices();
        return res.status === 'ok' && res.data.kinds.includes(NOTICE_KIND_NOVIE_WROTE);
      },
      ping: () => pingNoticesHere(NOTICE_KIND_NOVIE_WROTE),
    });
    pingerRef.current = pinger;
    const onVisibility = () => { void pinger.sync(); };
    if (typeof document !== 'undefined') document.addEventListener('visibilitychange', onVisibility);
    void pinger.sync();
    return () => {
      if (typeof document !== 'undefined') document.removeEventListener('visibilitychange', onVisibility);
      pinger.dispose();
      pingerRef.current = null;
    };
  }, []);
  useEffect(() => { void pingerRef.current?.sync(); }, [unlocked]);
}

/** One button. The sentence about a finger asked for out of nowhere is there until he has unlocked once. */
/** Whether this browser can take the passkey from a phone beside it. One that doesn't say is asked all the same; one without passkeys can't. */
export function usePhoneKey(): boolean {
  const [can, setCan] = useState(() => typeof window.PublicKeyCredential === 'function');
  useEffect(() => {
    const ask = (window.PublicKeyCredential as unknown as { getClientCapabilities?: () => Promise<Record<string, boolean>> } | undefined)?.getClientCapabilities;
    if (!ask) return undefined;
    let here = true;
    Promise.resolve(ask.call(window.PublicKeyCredential)).then((c) => { if (here && c?.hybridTransport === false) setCan(false); }).catch(() => undefined);
    return () => { here = false; };
  }, []);
  return can;
}

export function Locked({ state, tab }: { state: NovieState; tab: NovieTab }) {
  const t = useT();
  const [first] = useState(() => !tab.heard());
  const phone = usePhoneKey(), { mine: adding, mineWhy } = useKeys(tab.keys), told = !!adding || !!mineWhy, asks = adding?.how === 'making' || adding?.how === 'waiting', why = state.unlockWhy, stuck = !asks && !state.unlocking && (why === 'cancelled' || why === 'no_passkey' || why === 'touch_refused');
  // A browser without passkeys: her password is the first way then, where her door has that.
  const can = usePassword(tab.password).can === true, only = can && !canPasskey();
  // Not https: neither of the two works here, and one sentence says where they do.
  const elsewhere = can && !mayType();
  const whyText = why && !elsewhere && !(only && why === 'no_passkey') ? t(WHY[why]) : '';
  return (
    <div className="nt-scroll">
      <Middle>
        {/* While this device shows its number there is nothing to unlock with yet. */}
        {!asks && !elsewhere && <p role="status" className="nt-one">{t(state.unlocking ? 'novie.lock.now' : only ? 'password.lock.body' : 'novie.lock.body')}</p>}
        {first && !told && !only && !elsewhere && <p className="nt-heard" data-novie-first="">{t(tab.asks === 'opening' ? 'novie.lock.firstOpening' : 'novie.lock.first')}</p>}
        {!asks && !only && !elsewhere && (
          <Button type="button" variant="brand" className="pointer-coarse:min-h-touch" data-novie-unlock="" disabled={state.unlocking} onClick={() => void tab.unlock()}>
            <KeyRound aria-hidden /> {t(state.unlocking ? 'novie.lock.waiting' : 'novie.lock.button')}
          </Button>
        )}
        <p role={whyText ? 'alert' : undefined} className="nt-why">{whyText}</p>
        {!asks && <UsePassword password={tab.password} first={only} />}
        {/* How adding this device went is the newest thing here: it comes before the older reason. */}
        {told && <AddThisDevice keys={tab.keys} offered={stuck} />}
        {(stuck || only) && !adding && !elsewhere && (
          <div className="nt-key" data-novie-key="">
            <p>{t(why === 'no_passkey' || only ? 'novie.key.cannot' : phone ? 'novie.key.phone' : 'novie.key.elsewhere')}</p>
            {phone && !only && why !== 'no_passkey' && <Button type="button" variant="secondary" className="pointer-coarse:min-h-touch" data-novie-phone="" onClick={() => void tab.unlock(false, true)}><Smartphone aria-hidden /> {t('novie.key.button')}</Button>}
          </div>
        )}
        {!told && !elsewhere && <AddThisDevice keys={tab.keys} offered={stuck} />}
        {state.card && <Ask key={state.card.request} card={state.card} state={state} tab={tab} locked />}
        {state.live?.run && <Button type="button" variant="secondary" className="pointer-coarse:min-h-touch" disabled={state.live.stopping} onClick={() => void tab.stop()}><Square aria-hidden className="fill-current" /> {t(state.live.stopping ? 'novie.stopping' : 'novie.stop')}</Button>}
      </Middle>
      {/* While she is locked there is no menu; what stops the old tasks needs no unlock. */}
      <div className="nt-stop"><AgentStopSection collapsed={false} /></div>
    </div>
  );
}

export function Unreachable({ why, tab }: { why: Code; tab: NovieTab }) {
  const t = useT();
  const [busy, setBusy] = useState(false);
  return (
    <div className="nt-scroll">
      <Middle title={t(why === 'update' ? 'novie.reach.updateTitle' : 'novie.reach.title')}>
        <p role="alert">{t(why === 'update' ? 'novie.why.update' : why === 'too_many' ? 'novie.why.tooMany' : why === 'lost' || why === 'away' ? 'novie.reach.body' : 'novie.why.wrong')}</p>
        <Button type="button" variant="secondary" className="pointer-coarse:min-h-touch" data-novie-retry="" disabled={busy} onClick={() => { setBusy(true); void tab.open().finally(() => setBusy(false)); }}>{t('common.tryAgain')}</Button>
      </Middle>
    </div>
  );
}

/** The last message of his that begins above what he sees now. */
const hisBefore = (el: HTMLElement) => [...el.querySelectorAll<HTMLElement>('[data-novie-message][data-who="him"]')].reverse().find((m) => m.offsetTop < el.scrollTop - 1);
/** How much of the page is still below. */
const stillBelow = (el: HTMLElement) => el.scrollHeight - el.scrollTop - el.clientHeight;

function Talk({ state, tab, name, awayAt, side, covered, beneath }: { state: NovieState; tab: NovieTab; name: string; awayAt: string; side: boolean; /** A list lies over the page, with her question on it. */ covered: boolean; /** What she does stands in the place of the talk: nothing in it is before him, and it keeps its place. */ beneath: boolean }) {
  // What waits for her: on a low view one line in the box stands for the list, and he opens it from there. While she asks something, her question needs the room: the list folds.
  const listId = useId(), [opened, setListOpen] = useState(false), waitingFor = state.waiting.length + state.more, asking = !!state.card, listOpen = opened && waitingFor > 0 && !asking;
  useEffect(() => { if (!waitingFor || asking) setListOpen(false); }, [waitingFor, asking]);
  const t = useT();
  const scroll = useRef<HTMLDivElement>(null);
  const atEnd = useRef(true);
  const asked = useRef<string | null>(null);
  const metFirst = useRef<string | null>(null);
  const followed = useRef(state.sent);
  const top = useRef(0);
  const { lines, live, card, waiting, sent, told, unread } = state;
  useTalkPlace(scroll, tab.chats, state.talk, lines, (el) => { atEnd.current = false; top.current = el.scrollTop; });
  // The new front end shows her question above the message box (next/chat/place.ts). `here`: it stands in the talk, as on today's page.
  const above = questionAbove(), here = above ? null : card;
  const saw = useCallback((id: string) => tab.saw(id), [tab]);
  const gone = useCallback((picture: string) => tab.pictureGone(picture), [tab]);
  const lastWaiting = waiting[waiting.length - 1]?.id;
  const days = useMemo(() => lines.map((_, i) => whenBefore(lines, i, front() === 'next')), [lines]);
  const drawn = useRef<Drawn[]>([]);
  const under = useMemo(() => (drawn.current = drawnUnder(drawn.current, lines)), [lines]);
  const last = lines[lines.length - 1];
  const newest = last?.id;
  // Further up: the way to his message before this place, and back to the end.
  const [ways, setWays] = useState({ up: false, before: false });
  const [metAgain, setMetAgain] = useState('');
  const quote = useCallback((words: string) => quoteIntoBox(tab, words), [tab]);
  const next = front() === 'next', row = useCallback((l: Extract<Line, { kind: 'said' }>) => <MessageActs line={l} tab={tab} />, [tab]);
  /** Asleep before she has begun with it: it is kept for her. (Found again, nobody knows whether she had: Doing says it.) */
  const sleeps = useStillAhead(live?.asleepUntil ?? null, tab), asleep = live && !live.lost && live.began === false ? sleeps : null;
  // Something new, or a question of hers, that is not in view: said so above the box, with a way there.
  const [below, setBelow] = useState<'question' | 'new' | null>(null);
  const fresh = useRef(false);
  const words = live?.text;
  const started = useRef(false);
  const way = useRef<HTMLDivElement>(null);
  const shape = useRef('');
  /** When he last had a finger, the wheel or a key on the talk. */
  const hand = useRef(-Infinity);
  const byHand = () => performance.now() - hand.current < 1000;
  /** A jump to his message before that waits for the earlier ones. Whatever he does himself takes it back, by one rule: a hand on the talk, a way he presses, a message he sends, and
   *  any place where the page has not put itself. */
  const goesBack = useRef<{ first: string | undefined } | null>(null);
  const byHim = () => { hand.current = performance.now(); goesBack.current = null; };
  const movedAway = () => { const el = scroll.current; if (el && goesBack.current && Math.abs(el.scrollTop - top.current) > 1) goesBack.current = null; return !goesBack.current; };
  const shapeOf = (el: HTMLElement) => `${el.clientHeight} ${way.current?.parentElement?.offsetHeight}`;
  const lookBelow = useCallback(() => {
    const el = scroll.current;
    if (!el) return;
    // Also without a scroll: an answered question goes and leaves the page shorter.
    if (stillBelow(el) < 48) atEnd.current = true;
    if (atEnd.current) fresh.current = false;
    top.current = el.scrollTop;
    shape.current = shapeOf(el);
    const ask = el.querySelector('[data-novie-ask]')?.getBoundingClientRect(), view = el.getBoundingClientRect();
    const hidden = !!ask && (ask.top > view.bottom - 48 || ask.bottom < view.top + 48);
    // The line lies over the talk. Where the top of her question shows already, it stands right above that, never on a button of it.
    way.current?.style.setProperty('--shows', `${ask && ask.top > view.bottom - 48 ? Math.max(0, Math.ceil(view.bottom - ask.top)) : 0}px`);
    setBelow(hidden ? 'question' : fresh.current ? 'new' : null);
    const up = stillBelow(el) >= 48, before = !!hisBefore(el);
    setWays((was) => (was.up === up && was.before === before ? was : { up, before }));
  }, []);
  useLayoutEffect(() => { movedAway(); });
  // A new message of his. One that waited and is taken up or read by now was here before.
  const his = useRef(new Set<string | null>());
  useLayoutEffect(() => { for (const id of [sent, ...waiting.map((w) => w.id), ...told.map((h) => h.id)]) if (!his.current.has(id)) { his.current.add(id); goesBack.current = null; } }, [sent, waiting, told]);
  // He has moved up and the browser has not said so yet: her next word must not take him back. With another box or window than before it can also be the browser,
  // which cuts the place when the talk gets more room for a moment: then only his hand on it says that it was him.
  useLayoutEffect(() => {
    const el = scroll.current;
    if (el && el.scrollTop < top.current - 1 && stillBelow(el) >= 48 && (shapeOf(el) === shape.current || byHand())) atEnd.current = false;
  });
  // The browser may just have moved the page by itself, still to the end (just-before.ts): that is where it stands now, and no way up of his.
  const stands = () => { const el = scroll.current; if (el && atEnd.current && stillBelow(el) < 48) top.current = el.scrollTop; };
  // Before the next one, which may move the page: what counts is where he was when it came.
  useLayoutEffect(() => {
    if (started.current && !atEnd.current) fresh.current = true;
    started.current = true;
  }, [newest, words]);
  const { remember, keep } = useHeldPlace(scroll);
  // Where the page has just put itself. The browser tells of that a moment later, once, and by then the box can have grown or the keyboard can be there, with the end further
  // down, or have shrunk, with the place cut to the new end: that is not him scrolling away.
  const put = useRef<number | null>(null);
  const toEnd = (el: HTMLElement) => { const was = el.scrollTop; el.scrollTop = el.scrollHeight; if (el.scrollTop !== was || put.current !== null) put.current = el.scrollTop; };
  // A question is met at its beginning; but where the row of buttons doesn't fit below that (large letters, the keyboard), "Deny" comes first. Also when the row grows by its line
  // afterwards, as long as he hasn't moved.
  const metAt = useRef<number | null>(null);
  const wholeRow = useCallback((el: HTMLElement) => {
    const row = el.querySelector('[data-novie-ask] .nt-foot'), cut = row ? Math.ceil(row.getBoundingClientRect().bottom - el.getBoundingClientRect().bottom) : 0;
    if (cut > 0) el.scrollTop += cut;
    metAt.current = el.scrollTop;
  }, []);
  const scrolled = (el: HTMLElement) => {
    movedAway();
    // Or the box has changed since the page last looked, and the place was cut in between.
    const own = atEnd.current && ((put.current !== null && Math.abs(el.scrollTop - put.current) < 1) || (shapeOf(el) !== shape.current && !byHand()));
    put.current = null;
    if (!own) atEnd.current = stillBelow(el) < 48; else if (!here && stillBelow(el) > 0) toEnd(el);
    lookBelow();
    remember();
  };
  // Follows her words while he is at the end; never pulls him down when he has scrolled up, and never past a question to its end (it must be read there).
  useLayoutEffect(() => {
    const el = scroll.current;
    if (!el) return;
    if (here && covered) return; // it stands on the list; when that is closed, it is met here
    if (here) { // once for each question: he may be reading its end
      const ask = asked.current === here.request ? null : el.querySelector<HTMLElement>('[data-novie-ask]');
      if (ask) metAt.current = null; // that was another question
      asked.current = here.request;
      if (ask && atEnd.current) {
        el.scrollTop = Math.min(ask.offsetTop - 24, el.scrollHeight);
        wholeRow(el);
        atEnd.current = false;
        remember();
      }
      return;
    }
    const justSent = followed.current !== sent;
    followed.current = sent;
    // What she writes first and is longer than the view is met at its beginning, once: at its end he would not see how it begins. With several, at the first he hasn't seen.
    const all = last?.kind === 'said' && last.began && unread.includes(last.id) && metFirst.current !== last.id ? [...el.querySelectorAll<HTMLElement>('[data-novie-began]')] : [];
    const hers = all.find((x) => unread.includes(x.dataset.line!)), end = all.at(-1);
    if (hers && end && atEnd.current && !justSent && end.offsetTop + end.offsetHeight - hers.offsetTop > el.clientHeight - (parseFloat(getComputedStyle(el).scrollPaddingBottom) || 0) - 24) {
      metFirst.current = last!.id;
      el.scrollTop = hers.offsetTop - 24;
      atEnd.current = false;
      remember();
      return;
    }
    if (atEnd.current || justSent) { toEnd(el); atEnd.current = true; }
  }, [newest, last, live, here, sent, waiting.length, unread, remember, covered]); // the list above the box takes room from the talk
  useLayoutEffect(lookBelow, [lookBelow, newest, live, card, lastWaiting]);
  // Further up, whatever is drawn leaves in its place what he reads.
  const asks = useRef(false);
  asks.current = !!here;
  const touched = useRef(-Infinity);
  const touch = (e: { target: EventTarget }) => { byHim(); if (e.target instanceof Element && e.target.closest('button, summary')) touched.current = performance.now(); };
  const loads = useRef(false);
  const room = useRef(0);
  const edges = useRef<{ top: number; bottom: number } | null>(null);
  const stay = useCallback(() => {
    const el = scroll.current;
    if (!el) return;
    // The list that he opens on a low view gets what the box leaves of the page, but for the last line of the talk (48 px with the fade above it) where there is room for both.
    const foot = way.current?.parentElement, box = foot?.querySelector('.nt-box');
    if (foot && box) {
      const free = foot.getBoundingClientRect().bottom - box.getBoundingClientRect().height - el.getBoundingClientRect().top, sky = el.parentElement?.querySelector('.nt-sky')?.getBoundingClientRect().height ?? 0;
      foot.style.setProperty('--list-h', `${Math.max(0, Math.floor(Math.max(Math.min(64, free + sky), free - 48)))}px`);
    }
    // What stands above the talk took room from it, or gave some back (three lines of what she is doing, on a narrow phone): further up he goes on reading in the same place.
    // Only while its lower edge stays: a phone that is turned is another page.
    const { top: from, bottom } = el.getBoundingClientRect(), was = edges.current;
    edges.current = { top: from, bottom };
    if (!atEnd.current && was?.bottom === bottom && was.top !== from) el.scrollTop += from - was.top;
    // The keyboard of a phone, or a box that grows, takes room from the talk: Safari sends no resize of the window for it. Its end stays in view, her question's too.
    // More room (the message box goes away for her question) must not take him from the beginning of that to its end.
    const had = room.current, has = el.clientHeight;
    room.current = has;
    if (atEnd.current && (asks.current ? has < had : has !== had)) toEnd(el);
    // What he opens or folds himself at the end moves nothing.
    else if (atEnd.current && performance.now() - touched.current < 1000) atEnd.current = stillBelow(el) < 48;
    else if (atEnd.current && !asks.current) toEnd(el);
    else if (asks.current && metAt.current !== null && Math.abs(el.scrollTop - metAt.current) < 1) wholeRow(el);
    else if (!atEnd.current) keep();
    lookBelow();
    remember();
  }, [keep, remember, lookBelow, wholeRow]);
  useLayoutEffect(() => { if (!atEnd.current || loads.current) keep(); else remember(); top.current = scroll.current?.scrollTop ?? 0; });
  // And what is ready later: a picture, a font, long Markdown.
  useEffect(() => {
    const el = scroll.current;
    if (!el?.firstElementChild || typeof ResizeObserver === 'undefined') return undefined;
    const watch = new ResizeObserver(stay);
    watch.observe(el, { box: 'border-box' }); watch.observe(el.firstElementChild);
    return () => watch.disconnect();
  }, [stay]);
  const foot = useRunFoot(stay); // the talk runs on beneath the box: a box that grows covers more of it
  // What he had the focus on (an entry of the list, or the line that stands for it) can go away by itself: then it is somewhere near, not nowhere. Never in the message box: on
  // a phone that opens the keyboard.
  const held = useRef<HTMLElement | null>(null);
  useLayoutEffect(() => {
    const was = held.current;
    // Gone, or put away with the list (then the browser takes the focus from it a moment later).
    if (!was || (was.isConnected && was.getClientRects().length > 0)) return;
    held.current = null;
    if (document.activeElement && document.activeElement !== document.body && document.activeElement !== was) return;
    const near = way.current?.parentElement?.querySelectorAll<HTMLElement>('[data-novie-took-back] button, [data-novie-waits] button, button[data-novie-waits-line]') ?? [];
    ([...near].find((b) => b.getClientRects().length > 0) ?? scroll.current)?.focus({ preventScroll: true });
  });
  const goBelow = () => {
    const el = scroll.current;
    if (!el) return;
    byHim();
    const ask = below === 'question' ? el.querySelector<HTMLElement>('[data-novie-ask]') : null;
    el.scrollTo({ top: ask ? ask.offsetTop - 24 : el.scrollHeight, behavior: window.matchMedia?.('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' });
  };
  const toHis = () => {
    const el = scroll.current, his = el && hisBefore(el);
    if (!el || !his) return false;
    atEnd.current = false;
    el.scrollTop = Math.max(0, his.offsetTop - 24);
    setMetAgain((his.querySelector('.msg-u')?.textContent ?? '').slice(0, 120));
    remember();
    lookBelow();
    return true;
  };
  // His message before may not be loaded yet: he gets there once, when the earlier ones are drawn (`goesBack`, above: unless he has moved the talk or sent something meanwhile).
  useLayoutEffect(() => { if (goesBack.current && lines[0]?.id !== goesBack.current.first && !movedAway()) { goesBack.current = null; toHis(); } });
  const back = () => {
    if (toHis() || !state.older) return;
    // Also while they are loading already: the newest press counts.
    const goes = goesBack.current = { first: lines[0]?.id };
    void older().finally(() => window.setTimeout(() => { if (goesBack.current === goes) goesBack.current = null; }, 300));
  };
  const backToEnd = () => { const el = scroll.current; if (!el) return; byHim(); toEnd(el); atEnd.current = true; setMetAgain(''); lookBelow(); remember(); };
  /** He has tapped a message for its time and "Copy": that moves nothing, and what he asked for is in view. */
  const tapped = useCallback((row: HTMLElement | null) => {
    touched.current = performance.now();
    const el = scroll.current, box = way.current?.getBoundingClientRect().top;
    if (!el || !row || box === undefined) return;
    // Where the way to his messages stands above the box, the row ends above that: "Copy" would lie under it.
    const ways = way.current?.parentElement?.querySelector('[data-novie-ways][data-up]')?.getBoundingClientRect(), last = (row.querySelector('button') ?? row).getBoundingClientRect();
    const low = ways && last.right > ways.left && last.left < ways.right ? Math.min(box, ways.top) : box, cut = Math.ceil(last.bottom - low);
    if (cut > 0) el.scrollTop += cut;
  }, []);
  const loading = useRef<Promise<void> | null>(null);
  const older = (): Promise<void> => (loading.current ??= loadOlder().finally(() => { loading.current = null; }));
  const loadOlder = async () => {
    remember();
    loads.current = true;
    await tab.loadOlder();
    loads.current = false;
    // A short talk stands at its top and its end at once. Now there is more above, and he is no longer at the end only because all of it fits.
    if (scroll.current) atEnd.current = stillBelow(scroll.current) < 48;
  };

  const notesById = useMemo(() => new Map(state.notes.notes.map((n) => [n.id, n])), [state.notes.notes]);
  const showLaid = state.notes.available !== false;
  return (
    <>
      <JustBefore look={stands} what={[lines, live, card, waiting]} />
      <NovieMadeOpen store={tab.made} />
      <div ref={scroll} className="nt-scroll run-scroll" data-sky-scroll={next ? '' : undefined} tabIndex={-1} inert={beneath} onPointerDownCapture={touch} onKeyDownCapture={touch} onWheel={byHim} onTouchMove={byHim} onScroll={(e) => scrolled(e.currentTarget)}>
        <div className="nt-col">
          {state.older && <Button type="button" variant="ghost" size="sm" className="nt-older pointer-coarse:min-h-touch" disabled={state.loadingOlder} onClick={() => void older()}>{t('novie.older')}</Button>}
          {state.begins && <p className="nt-under nt-begins" data-novie-begins="">{t('novie.begins')}</p>}
          {!lines.length && !live && (state.opening ? <p role="status" className="nt-doing">{t('common.loading')}</p> : <Hello name={name} talks={tab.chats} />)}
          <OwnRow.Provider value={next ? row : null}>{lines.map((l, i) => <Said key={under[i]!.key} line={l} when={days[i] ?? null} next={isNext(l) && lines.slice(i + 1).every(isNext)} saw={unread.includes(l.id) && !beneath ? saw : undefined} gone={gone} made={tab.made} things={tab.things} side={side} tapped={tapped} notesById={showLaid ? notesById : undefined} />)}</OwnRow.Provider>
          {asleep && last?.kind === 'said' && last.who === 'him' && <p className="nt-under" data-novie-kept="">{t('novie.keptUntil', { time: formatTime(new Date(asleep)) })}</p>}
          {live?.began && last?.kind === 'said' && last.who === 'him' && <p className="nt-under" data-novie-seen="">{t('novie.seen')}</p>}
          {live && !asleep && (
            <article aria-label="Novie" className="nt-her" data-novie-live="" data-line="live" aria-busy="true">
              {live.aside && <div className="nt-aside"><NovieRichText text={live.aside} at={new Date(tab.clock()).toISOString()} /></div>}
              {live.text && <div dir="auto" data-novie-words="" className="break-words text-prose text-fg nv-streaming-prose"><NovieRichText text={live.text} streaming /></div>}
              <Doing state={state} tab={tab} />
            </article>
          )}
          <NovieScreenCard shown={state.screenShown} openHref={next ? workspaceHash('novie-computer') : undefined} />
          {told.map((h) => (
            <Fragment key={h.id}>
              <div dir="auto" data-novie-told={h.how} data-sky-glass={next ? '' : undefined} className="msg-u forced-outline whitespace-pre-wrap break-words">{h.text}</div>
              <p className="nt-under" role="status">{t(TOLD[h.how === 'read' && !h.used && live?.stopping ? 'next' : h.how])}{h.cut && ` ${t('novie.cut')}`}</p>
            </Fragment>
          ))}
          {next && <ChatWaiting state={state} tab={tab} />}
          {next && !covered && <TaskOfferCard state={state} tab={tab} />}
          {/* Under the log it is silent: that has a quiet line of its own. */}
          {!beneath && <DoingSaid state={state} tab={tab} />}
          <p role="status" className="sr-only" data-novie-wrote-said="">{unread.length > 0 && t('novie.began.said')}</p>
          {awayAt && <p className="nt-away" data-novie-away="">{t('novie.awayKept', { time: awayAt })}</p>}
          {here && !covered && <Ask key={here.request} card={here} state={state} tab={tab} />}
        </div>
      </div>
      <div ref={foot} className="run-foot nt-foot-run"
        onFocus={(e) => { held.current = e.target.closest('.nt-queue, .nt-waits, .nt-jump') ? e.target : null; }}
        onBlur={(e) => { const was = e.target; window.setTimeout(() => { if (was.isConnected && held.current === was) held.current = null; }, 0); }}>
      <p role="status" className="sr-only" data-novie-waits-said="">{waitingFor > 0 && t.plural('novie.waits.short', waitingFor)}</p>
      <div ref={way} className="nt-below">
        {below && <button type="button" data-novie-below={below} onClick={goBelow}><ArrowDown aria-hidden className="size-4" /> {t(below === 'question' ? 'novie.newQuestion' : 'novie.new')}</button>}
      </div>
      {!card && (ways.up || ways.before || (state.older && lines.length > 0)) && (
        <div className="nt-jump">
          <div data-novie-ways="" data-up={ways.up ? '' : undefined}>
            <button type="button" data-novie-jump="his" aria-label={t('novie.jump.his')} title={t('novie.jump.his')} aria-disabled={!ways.before && !state.older} onClick={back}><ArrowUp aria-hidden className="size-4" /></button>
            <button type="button" data-novie-jump="end" aria-label={t('novie.jump.end')} title={t('novie.jump.end')} aria-disabled={!ways.up} onClick={backToEnd}><ArrowDown aria-hidden className="size-4" /></button>
          </div>
          <p role="status" className="sr-only" data-novie-met="">{metAgain}</p>
        </div>
      )}
      {!card && !beneath && <QuoteButton talk={scroll} foot={way} quote={quote} />}
      <NovieThingClosedNotice store={tab.things} />
      <TalkMoved talks={tab.chats} moved={state.moved} moving={state.moving} />
      {!next && <Queue state={state} tab={tab} id={listId} open={listOpen} />}
      {above && !covered && <AskAboveBox state={state} tab={tab} />}
      <Box state={state} tab={tab} covered={covered} sends={beneath ? () => tab.log.shut() : undefined} waits={waitingFor > 0 && !next ? { count: waitingFor, list: listId, open: listOpen, toggle: asking ? null : () => setListOpen(!listOpen) } : undefined} />
      </div>
    </>
  );
}

/** Nothing has been said yet. The page says so itself: words that she didn't say are not put in her mouth. */
function Hello({ name, talks }: { name: string; talks: NovieTab['chats'] }) {
  const t = useT();
  return (
    <article className="nt-her" data-novie-hello="">
      <h2 className="font-display font-display-greeting nt-hello">{name ? t('novie.hello.title', { name }) : t('novie.hello.titleNoName')}</h2>
      <FreshTalk talks={talks} />
    </article>
  );
}

/** For so long nothing new has to come before the page says that she is still at it. */
const STILL_MS = 5_000;
/** 0:40, 12:05, 1:02:05. */
const running = (ms: number): string => {
  const s = Math.max(0, Math.floor(ms / 1000)), two = (n: number) => String(n).padStart(2, '0');
  return s < 3600 ? `${Math.floor(s / 60)}:${two(s % 60)}` : `${Math.floor(s / 3600)}:${two(Math.floor(s / 60) % 60)}:${two(s % 60)}`;
};
/** What she is doing while there are no new words, and since when. Only what her door says: a step it names, that she answers, or that no sign of her has come.
 *  A step the page has no word for, like one in his Diary, is not named. */
function doingNow(state: NovieState, now: number, t: ReturnType<typeof useT>): { words: string; since?: number | null; /** The step as her door tells a page that has not read her line. How long that one runs it does not say, so the time stays with the answer. */ at?: string; still?: boolean } | null {
  const live = state.live;
  if (!live) return null;
  if (live.stopping) return { words: t('novie.stopping') };
  if (live.lost) return { words: t('novie.lostAnswer'), still: true };
  if (live.asleepUntil && Date.parse(live.asleepUntil) > now) return { words: t(live.began ? 'novie.goesOnAt' : 'novie.foundAsleep', { time: formatTime(new Date(live.asleepUntil)) }), still: true };
  if (state.card) return { words: t('novie.waitsForYou'), still: true };
  if (!live.run) return live.left !== null && now - live.left >= STILL_MS ? { words: t('novie.doing.noSign'), since: live.left } : { words: t('novie.sending') };
  if (state.mood === 'away') return { words: t('novie.away'), still: true };
  // Her hour is over, and nobody has heard of her yet: what was true before it, and no time.
  if (live.asleepUntil) return { words: t(live.began === false ? 'novie.thinking' : 'novie.stillAnswering') };
  // Another message can be before it, from another device too: until her first sign only this is known.
  if (live.began === false) return { words: t('novie.thinking'), since: live.since };
  const step = live.steps.at(-1);
  if (step && STEPS.has(step.kind)) return { words: upper(t(`novie.doing.${step.kind as NonNullable<Doing['step']>}`)), since: step.since };
  if (live.attached && !step && live.text && now - live.quiet < STILL_MS) return null;
  const told = !live.attached && state.doing?.kind === 'here' && state.doing.step;
  const doing = told && STEPS.has(told) ? t(`novie.doing.${told}`) : undefined;
  if (!live.attached && live.since === null) return { words: doing ? upper(doing) : t('novie.stillAnswering') };
  return { words: t('novie.doing.answering'), since: live.since, at: doing };
}
const upper = (words: string): string => words.charAt(0).toLocaleUpperCase() + words.slice(1);
/** This time as long as it is still to come, by her server's clock; then null, by itself. */
function useStillAhead(time: string | null, tab: NovieTab, whenOver?: () => void): string | null {
  const [, over] = useState(0), left = time ? Date.parse(time) - tab.clock() : 0, ahead = left > 0;
  useEffect(() => {
    if (!ahead) return undefined;
    // Looked at now and then as well: a phone that slept doesn't keep its appointments.
    const at = window.setTimeout(() => over((n) => n + 1), Math.min(left + 50, 2 ** 31 - 1)), look = window.setInterval(() => over((n) => n + 1), 30_000);
    return () => { window.clearTimeout(at); window.clearInterval(look); };
  }, [time, ahead]); // eslint-disable-line react-hooks/exhaustive-deps
  // Asked again now and then, if nobody has answered.
  const tell = useRef(whenOver); tell.current = whenOver;
  useEffect(() => {
    if (!time || ahead || !tell.current) return undefined;
    tell.current();
    const again = window.setInterval(() => tell.current?.(), 30_000);
    return () => window.clearInterval(again);
  }, [time, ahead]);
  return ahead ? time : null;
}
/** The same by the clock, every second as long as there is something to count. */
function useDoingNow(state: NovieState, tab: NovieTab) {
  const t = useT();
  const [, tick] = useState(0);
  useStillAhead(state.live?.asleepUntil ?? null, tab);
  const counts = !!state.live && !state.live.stopping && !state.live.lost && !state.live.asleepUntil && !state.card;
  useEffect(() => {
    if (!counts) return undefined;
    const every = window.setInterval(() => tick((n) => n + 1), 1000);
    return () => window.clearInterval(every);
  }, [counts]);
  const now = tab.clock();
  return { now, what: doingNow(state, now, t) };
}
function Doing({ state, tab }: { state: NovieState; tab: NovieTab }) {
  const { now, what } = useDoingNow(state, tab);
  if (!what) return null;
  return <p className="nt-doing" data-novie-now="">{!what.still && <i aria-hidden />}<span>{what.words}{typeof what.since === 'number' && <span aria-hidden className="nt-clock"> · {running(now - what.since)}</span>}{what.at && ` · ${what.at}`}</span></p>;
}
/** The same for a screen reader: each step once, and never the seconds. Outside the answer, which is busy and so not read out. */
function DoingSaid({ state, tab }: { state: NovieState; tab: NovieTab }) {
  const { what } = useDoingNow(state, tab);
  return <p role="status" className="sr-only" data-novie-now-said="">{what && !what.still ? [what.words, what.at].filter(Boolean).join(', ') : ''}</p>;
}

/** "2 messages wait"; on a narrow phone "2 wait", so that his words keep their room. */
function WaitsLine({ count }: { count: number }) {
  const t = useT();
  return <><span className="nt-waits-full">{t.plural('novie.waits.short', count)}</span><span className="nt-waits-brief" aria-hidden>{t.plural('novie.waits.brief', count)}</span></>;
}

/** What waits for her, above the box: in its order, with what becomes of it after Stop, and each can be changed or taken back. */
function Queue({ state, tab, id, open }: { state: NovieState; tab: NovieTab; id: string; /** On a low view the list is only there when he has opened it from the box. What became of one he took back is said all the same, but not while she asks. */ open: boolean }) {
  const t = useT();
  const { waiting, more, tookBack } = state;
  if (!waiting.length && !more && !tookBack) return null;
  return (
    <section id={id} className="nt-queue" data-novie-queue="" data-open={open ? '' : undefined} data-told={tookBack && !state.card ? '' : undefined} aria-label={t('novie.waits.label')}>
      {(waiting.length > 0 || more > 0) && <p className="nt-over" data-novie-after-stop="">{t('novie.waits.head')}</p>}
      {more > 0 && <p className="nt-over" data-novie-more-wait="">{t.plural('novie.waits.more', more)}</p>}
      {waiting.length > 0 && <ol>{waiting.map((w, i) => <Waits key={w.id} it={w} first={i === 0 && !more} tab={tab} />)}</ol>}
      {tookBack && <p role="status" className="nt-over" data-novie-took-back=""><span>{t('novie.waits.taken')}</span> <button type="button" onClick={() => tab.putBack()}>{t('novie.waits.toBox')}</button></p>}
    </section>
  );
}
function Waits({ it, first, tab }: { it: Waiting; first: boolean; tab: NovieTab }) {
  const t = useT();
  const text = (it.text || it.files.join(', ')).slice(0, 60);
  return (
    <li data-novie-waits={it.run ? 'there' : 'going'}>
      {it.text && <div dir="auto" className="nt-queued">{it.text}</div>}
      <Went files={it.files} previews={it.previews} />
      <p className="nt-over">
        <span>{t(it.taking ? 'novie.waits.taking' : !it.run ? 'novie.sending' : first ? 'novie.waits.next' : 'novie.waits.then')}</span>
        {it.cut && <span>{t('novie.cut')}</span>}
        {it.run && !it.cut && !it.taking && (
          <>
            <button type="button" data-novie-change="" aria-label={t('novie.waits.changeThis', { text })} onClick={() => { void tab.takeBack(it.id); document.querySelector<HTMLTextAreaElement>('[data-novie-box]')?.focus(); }}>{t('novie.waits.change')}</button>
            <button type="button" data-novie-take-back="" aria-label={t('novie.waits.takeBackThis', { text })} onClick={() => void tab.takeBack(it.id, false)}>{t('novie.waits.takeBack')}</button>
          </>
        )}
      </p>
    </li>
  );
}

/** What a line is drawn under. A message gets another id once the history has it: it is the same one all the same, and a window that he has opened from it stays. */
type Drawn = { key: string; line: Line };
export function drawnUnder(before: readonly Drawn[], lines: readonly Line[]): Drawn[] {
  const had = new Map(before.map((d) => [d.line.id, d.key])), now = new Set(lines.map((l) => l.id));
  // Only in the same place: behind the same line that is still there. An "ok" that has left the page at its top is not the one he says now.
  const words = (l: Line, behind: string) => (l.kind === 'said' ? JSON.stringify([behind, l.who, l.text.trim(), (l.shown ?? []).map((p) => p.picture)]) : null);
  const places = (all: readonly Line[], stays: (id: string) => boolean) => { let behind = ''; return all.map((l) => { if (!stays(l.id)) return words(l, behind); behind = l.id; return null; }); };
  const was = places(before.map((d) => d.line), (id) => now.has(id)), is = places(lines, (id) => had.has(id));
  const lost = before.map((d, i) => ({ key: d.key, words: was[i]! })).filter((d) => d.words !== null), used = new Set(lines.map((l) => had.get(l.id)).filter(Boolean));
  // From the end: what has just been said is what gets another id.
  const keys = [...lines].map((l, i) => ({ l, words: is[i]! })).reverse().map(({ l, words: w }) => {
    const same = had.get(l.id);
    if (same) return same;
    const at = w === null ? -1 : lost.map((d) => d.words).lastIndexOf(w), key = at === -1 ? l.id : lost.splice(at, 1)[0]!.key;
    if (used.has(key)) return `${l.id} again`;
    used.add(key);
    return key;
  }).reverse();
  return lines.map((line, i) => ({ key: keys[i]!, line }));
}
const isNext = (l: Line): boolean => l.kind === 'said' && !!l.next;
const PAUSE = 30 * 60_000;
/** "Yesterday, 7:50 PM", where a new day or a longer pause begins. */
function whenBefore(lines: Line[], i: number, daysOnly = false): string | null {
  const line = lines[i]!;
  if (line.kind !== 'said') return null;
  const before = lines.slice(0, i).reverse().find((l) => l.kind === 'said');
  const at = new Date(line.at);
  // The new front end says a day where it changes, and nothing at its beginning for today; the time of a message comes with a tap on it.
  if (daysOnly && formatDay(before ? new Date(before.at) : new Date()) === formatDay(at)) return null;
  // What she writes first answers nothing: when that was belongs to it, unless it follows another one of these at once.
  const first = line.began && !(before?.kind === 'said' && before.began && at.getTime() - Date.parse(before.at) < PAUSE);
  if (!first && before && formatDay(new Date(before.at)) === formatDay(at) && at.getTime() - Date.parse(before.at) < PAUSE) return null;
  const midnight = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const ago = Math.round((midnight(new Date()) - midnight(at)) / 86_400_000);
  const day = ago === 0 || ago === 1 ? new Intl.RelativeTimeFormat(activeLocale(), { numeric: 'auto' }).format(-ago, 'day') : formatLongDay(at, at.getFullYear() !== new Date().getFullYear());
  const said = `${day[0]!.toLocaleUpperCase(activeLocale())}${day.slice(1)}`;
  return daysOnly ? said : `${said}, ${formatTime(at)}`;
}

/** Drawn once: a long talk is not drawn again for every letter he types or every piece of her answer. */
/** She wrote it first and he hasn't seen it: a dot beside it, which takes no room, so that nothing moves when it goes. It goes once the message was before him from its beginning
 *  to its end, by the rule of every question (use-seen.ts). */
function Began({ id, saw, children }: { id: string; /** Only while it is unread. */ saw?: (id: string) => void; children: ReactNode }) {
  const t = useT();
  const start = useRef<HTMLSpanElement>(null), end = useRef<HTMLSpanElement>(null);
  const says = useSeen(saw ? id : '', end, false, start);
  useEffect(() => {
    if (says !== 'seen' || !saw) return undefined;
    // The page can be gone in the very moment in which he has seen it: then it is told when he is back.
    const tell = () => saw(id);
    tell();
    document.addEventListener('visibilitychange', tell);
    return () => document.removeEventListener('visibilitychange', tell);
  }, [says, id, saw]);
  return (
    <div className="nt-began">
      <span ref={start} aria-hidden data-novie-began-start="" className="nt-mark" />
      {saw && <span className="nt-new" data-novie-new=""><span className="sr-only">{t('novie.began.new')}</span></span>}
      {children}
      <span ref={end} aria-hidden data-novie-began-end="" className="nt-mark" />
    </div>
  );
}

/** What went with his message: names, and small pictures of his own until the history has the real ones. */
function Went({ files, previews, line }: { files: string[]; previews: string[]; /** His whole message, when there is no word with it. */ line?: string }) {
  const t = useT();
  if (!files.length && !previews.length) return null;
  return (
    <div className="nt-went" data-novie-went="" data-line={line}>
      {previews.map((src, i) => <img key={i} src={src} alt={t('novie.picture.his')} />)}
      {files.map((name, i) => <span key={i} className="nt-file"><FileText aria-hidden className="size-4 shrink-0" /><bdi>{showDirectionControls(name)}</bdi></span>)}
    </div>
  );
}

const Said = memo(function Said({ line, when, next, saw, gone, made: madeStore, things: thingsStore, side, tapped, notesById }: { line: Line; when: string | null; /** Nothing has been said since, so she still has it for his next message. */ next: boolean; /** Only while it is unread. */ saw?: (id: string) => void; /** A picture that can't be fetched. */ gone: (picture: string) => Promise<void>; made: NovieMadeStore; things: NovieThingsStore; side: boolean; tapped: (row: HTMLElement | null) => void; notesById?: Map<string, NoteSummary> }) {
  const t = useT();
  if (line.kind === 'answered') return <p className="nt-over" data-novie-answered={line.outcome}>{t(OUTCOME[line.outcome])}</p>;
  const words = line.text && <div dir="auto" data-novie-words={line.who === 'novie' ? '' : undefined} className="break-words text-prose text-fg">{line.who === 'novie' ? <NovieRichText text={line.text} at={line.at} cut={line.cut} codeTools={previewTool} /> : null}</div>;
  const went = line.who === 'him' && <Went files={line.files ?? []} previews={line.previews ?? []} line={line.text || line.shown?.length ? undefined : line.id} />;
  const unseen = line.pictures - (line.shown?.length ?? 0), pictures = line.shown && <NoviePictures shown={line.shown} his={line.who === 'him'} line={line.who === 'him' && !line.text && !line.files?.length && !line.previews?.length ? line.id : undefined} at={line.at} gone={gone} />;
  const cards = line.who === 'novie' && line.things && <NovieThingCards things={line.things} store={thingsStore} side={side} />, made = line.who === 'novie' && line.made && <NovieMadeCards made={line.made} store={madeStore} />;
  const more = [line.cut && t('novie.cut'), unseen > 0 && t.plural('novie.pictures', unseen)].filter(Boolean).join(' '), over = more && <p className="nt-over">{more}</p>;
  const laidNotes = line.who === 'him' && line.laid?.length && notesById
    ? line.laid.map((id) => notesById.get(id)).filter((n): n is NoteSummary => !!n)
    : [];
  return (
    <>
      {when && <p className="nt-day"><time dateTime={line.at}>{when}</time></p>}
      {line.who === 'him'
        ? (
          <>
            {line.text || (!line.shown?.length && !line.files?.length && !line.previews?.length)
              ? <><Message line={line} tapped={tapped}><div dir="auto" data-novie-him="" data-sky-glass={front() === 'next' ? '' : undefined} data-line={line.id} className="msg-u forced-outline whitespace-pre-wrap break-words">{line.text}</div></Message>{went}{pictures}</>
              : pictures ? <>{went}<Message line={line} tapped={tapped}>{pictures}</Message></> : <Message line={line} tapped={tapped}>{went}</Message>}
            {laidNotes.length > 0 && (
              <p className="nt-laid" data-novie-laid="">
                <span>{t('novie.laid')}</span>
                {laidNotes.map((n) => (
                  <button key={n.id} type="button" className="nt-laid-link" onClick={() => goPath('agents', 'notes', n.id)}>{n.title}</button>
                ))}
              </p>
            )}
          </>
        )
        : (
          <Message line={line} tapped={tapped} after={!line.began && over}>
            <article aria-label="Novie" className="nt-her" data-line={line.id} data-novie-said={line.result ?? 'completed'} data-novie-began={line.began ? '' : undefined}>
              {line.began ? <Began id={line.id} saw={saw}>{words}{pictures}{made}{cards}{over}</Began> : <>{words}{pictures}{made}{cards}</>}
              {line.result === 'stopped' && <p className="nt-over">{t('novie.stopped')}</p>}
              {line.result === 'failed' && <p className="nt-over" role="alert" data-novie-failed={line.why}>{t(FAILED[line.why ?? 'failed'])}</p>}
            </article>
          </Message>
        )}
      {next && <p className="nt-under" role="status" data-novie-next="">{t(TOLD.next)}</p>}
      {line.who === 'him' && over}
    </>
  );
});

const may = (card: Card): boolean => card.choices.includes('once');
/**
 * Her question. The command is plain text and whole, empty lines too; "Allow once" works only after its beginning and its end were in view, and a line says where the rest is. The
 * two buttons stay in sight meanwhile, so "Deny" is always one press away.
 */
/** Her question, one surface with the message box below it. It shares nothing with that: it stands beside the form, not in it, and the box knows neither `allow` nor `deny`. One at a time; and one that ends without him
 *  (its time, another device) stays where it is, with both answers dead, until he does something. That something answers nothing. */
export function AskAboveBox({ state, tab, stop }: { state: NovieState; tab: NovieTab; /** In a task: its own Stop. In the talk it isn't said, and Stop is the talk's. */ stop?: Stops | null }) {
  const card = useOneAtATime(state.card, questionOf), [ended, setEnded] = useState<Card | null>(null), was = useRef<{ card: Card; his: boolean } | null>(null);
  useLayoutEffect(() => {
    const before = was.current;
    if (state.card) { was.current = { card: state.card, his: state.cardBusy || !!(stop ? stop.under : state.live?.stopping) }; setEnded(null); return; }
    was.current = null;
    if (before && !before.his) setEnded(before.card);
  }, [state.card, state.cardBusy, state.live?.stopping, stop?.under]);
  useEffect(() => {
    if (!ended) return undefined;
    // Once that is done, so that nothing moves away under his finger.
    const gone = () => { window.setTimeout(() => setEnded(null), 0); };
    document.addEventListener('click', gone, true); document.addEventListener('keyup', gone, true);
    return () => { document.removeEventListener('click', gone, true); document.removeEventListener('keyup', gone, true); };
  }, [ended]);
  const shown = card ?? ended;
  return shown ? <Ask key={shown.request} card={shown} state={state} tab={tab} docked ended={!card} stop={stop} /> : null;
}

export function Ask({ card, state, tab, locked = false, docked = false, ended = false, stop }: { /** In a task: its own Stop (AskAboveBox). */ stop?: Stops | null; card: Card; state: NovieState; tab: NovieTab; locked?: boolean; /** Above the message box. */ docked?: boolean; /** It is over, and not by him. */ ended?: boolean }) {
  const t = useT();
  const start = useRef<HTMLSpanElement>(null), end = useRef<HTMLSpanElement>(null);
  // One rule for every question (use-seen.ts): its beginning and its end were before him, as they stand there now. That a press does nothing for the first half second
  // is the buttons' own (use-armed.ts).
  // Above the box a gate of its own stands beside that (lib/question-room.ts): it can only keep "Allow" off, and what he had read before it shut is to be read anew.
  const surface = useRef<HTMLElement>(null);
  useLayoutEffect(() => { surface.current = docked ? end.current?.closest<HTMLElement>('[data-novie-ask]') ?? null : null; });
  const { room, shut, times: shuts } = useQuestionRoom(surface, docked && !ended);
  const seen = useSeen(`${questionOf(card)}${docked ? ` ${shuts}` : ''}`, end, false, start), says = seen === 'seen' && shut !== null ? 'shut' : seen, byPassword = usePassword(tab.password).with === 'password' && !state.byTap, more = may(card) && (says === 'below' || says === 'above');
  const [left, setLeft] = useState(() => Math.max(0, state.cardEnds - Date.now()));
  useEffect(() => {
    const timer = window.setInterval(() => setLeft(Math.max(0, state.cardEnds - Date.now())), 500);
    return () => window.clearInterval(timer);
  }, [state.cardEnds]);
  const over = left === 0 || ended, stopped = tab.halts(card);
  // A press on "Allow once" always says something, also when it allowed nothing.
  const [missed, setMissed] = useState<Missed | null>(null), phone = usePhoneKey(), why = state.cardWhy, noKey = !state.byTap && typeof window.PublicKeyCredential !== 'function';
  useEffect(() => setMissed(null), [questionOf(card)]); // other words under the same number: nobody has pressed on these yet
  const lead = () => (says === 'above' ? showStart(start.current, end.current) : showEnd(end.current, start.current));
  const miss = (what: Missed) => { setMissed((was) => (what === 'counted' ? null : what === 'read' ? (was === 'unread' ? null : was) : what)); /* Only a press is news. That it was read is none: the same words would be said once more. */ if (what === 'moved' || what === 'unread') setTimes((n) => n + 1); if (what === 'unread') setLeads((n) => n + 1); };
  // Only once the line that says so is drawn: it makes the row with the answers higher, and that row would lie over the end he was just led to.
  const [leads, setLeads] = useState(0), [times, setTimes] = useState(0);
  useLayoutEffect(() => { if (leads) lead(); }, [leads]);
  /** His passkey didn't come: maybe this device has none for her. */
  const stuck = !state.cardBusy && !over && (why === 'cancelled' || why === 'no_passkey' || why === 'touch_refused');
  const command = showDirectionControls(card.command);
  const count = card.command.split('\n').length;
  const minutes = `${Math.floor(Math.ceil(left / 1000) / 60)}:${String(Math.ceil(left / 1000) % 60).padStart(2, '0')}`;
  const answers = (
    <div className="nt-foot">
      {/* The line goes away once he has been there: the focus stays with the question, not nowhere. */}
      {docked && room === 'compact' && !over && <button type="button" className="nt-more" data-novie-read="" onClick={() => (document.activeElement as HTMLElement | null)?.blur?.()}><ArrowUp aria-hidden className="size-4" /> {t('novie.ask.read')}</button>}
      {more && !ended && !(docked && room === 'compact') && (
        <button type="button" className="nt-more" data-novie-more={says} onClick={(e) => { if (mayTakeFocus(e)) e.currentTarget.closest<HTMLElement>('[data-novie-ask]')?.focus({ preventScroll: true }); lead(); }}>
          {says === 'above' ? <><ArrowUp aria-hidden className="size-4" /> {t('common.beginsAbove')}</> : <><ArrowDown aria-hidden className="size-4" /> {t.plural('novie.ask.goesOn', count)}</>}
        </button>
      )}
      <div className="nt-acts">
        {may(card) && !locked && !byPassword && !(docked && room === 'compact') && <ApproveButton data-novie-allow="" disabled={over || stopped || state.cardBusy} unread={says !== 'seen'} title={more ? t('novie.ask.readFirst') : undefined} onClick={() => void tab.allow()}>{t('novie.ask.allow')}</ApproveButton>}
        <DenyButton data-novie-deny="" disabled={over || state.cardBusy} onClick={() => void tab.deny()}>{t('novie.ask.deny')}</DenyButton>
        {docked && (stop !== undefined || room === 'alone' || room === 'low') && <StopSign stop={stop === undefined ? stopOf(state, tab) : stop} />}
        <span className="nt-left" role="timer" aria-live="off">{ended && left > 0 ? t('novie.ask.ended') : over ? t('novie.ask.over') : t('novie.ask.left', { time: minutes })}</span>
      </div>
      {docked && <p role="status" className="nt-reason empty:sr-only" data-novie-ask-shut={shut ?? undefined}>{over || !may(card) || byPassword ? '' : shut === 'zoom' ? t('novie.ask.zoomOut') : shut === 'covered' ? t('novie.ask.covered') : shut === 'room' && room !== 'compact' ? t('novie.ask.room') : ''}</p>}
      {docked && stop && <p role={stop.why ? 'alert' : undefined} className="nt-reason empty:sr-only" data-novie-stop-why="">{stop.why ?? ''}</p>}
      <p role="status" className="nt-reason empty:sr-only" data-novie-ask-waits="">{state.cardTouch ? t('novie.lock.waiting') : ''}</p>
      <p role="alert" className="nt-why" data-novie-missed={missed ?? undefined}>{/* What a press said since is newer than why the one before came to nothing: one that counts clears it. */ missed && !state.cardBusy && !over ? <span key={times}>{t(missed === 'moved' ? 'common.pressMoved' : 'novie.ask.readFirst')}</span> : why ? t(why === 'cancelled' ? 'novie.ask.cancelled' : WHY[why]) : ''}</p>
      {may(card) && !locked && !byPassword && <CanAllow question={questionOf(card)} waits={more} on={says === 'seen' && !over && !stopped} />}
      {stuck && !stopped && !noKey && !locked && !byPassword && may(card) && (
        <div className="nt-key" data-novie-key="">
          <p>{t('novie.ask.elsewhere')}</p>
          {phone && <ApproveButton quiet data-novie-phone="" unread={says !== 'seen'} onClick={() => void tab.allow(true)}><Smartphone aria-hidden /> {t('novie.key.button')}</ApproveButton>}
        </div>
      )}
    </div>
  );
  return (
    <ApprovalCard as="section" which={`${card.request} ${card.generation}`} start={start} tabIndex={-1} data-novie-ask={card.request} aria-label={t('novie.ask.label')} title={t('novie.ask.title')} onMissed={miss} className={cn('nt-ask', docked && 'nt-docked')} data-ended={ended ? '' : undefined} below={docked ? answers : undefined}>
      {card.reason && <p className="nt-reason">{t('novie.ask.why')} <bdi>{showDirectionControls(card.reason)}</bdi></p>}
      {card.command && <pre aria-label={t('novie.ask.command')} tabIndex={0} className="nt-command">{command}</pre>}
      {!may(card) && <p className="nt-reason">{t('novie.ask.unreadable')}</p>}
      {may(card) && !locked && byPassword && <p className="nt-reason" data-novie-ask-less="">{t('password.need.allow')}</p>}
      <span ref={end} data-novie-end="" aria-hidden className="nt-end" />
      {/* Before he presses, and not in the row that stays in sight: on a small phone that would lie over the command. That there is no passkey for her here is something no browser tells. */}
      {may(card) && (locked || (noKey && !byPassword)) && <p className="nt-reason" data-novie-ask-key={noKey ? 'cannot' : 'locked'}>{t(noKey ? 'novie.key.cannot' : 'novie.ask.unlock')}</p>}
      {!docked && answers}
    </ApprovalCard>
  );
}

/** Speaking into the box, while this page is in view and unlocked. What was said goes where the cursor is. */
function useHearing(tab: NovieTab, box: RefObject<HTMLTextAreaElement | null>, deps?: HearDeps) {
  const [hearing] = useState(() => new Hearing((sound, signal) => tab.writeDown(sound, signal), (heard) => {
    if (tab.snapshot().at !== 'open') return;
    const { draft } = tab.snapshot();
    const el = box.current;
    // The cursor stays where it was when the box is left. A box nobody has been in yet has none: then it goes to the end.
    const own = el && el.value === draft && (document.activeElement === el || el.selectionEnd > 0);
    const { text, end } = putIn(draft, own ? el.selectionStart : draft.length, own ? el.selectionEnd : draft.length, heard);
    tab.type(text);
    // A keyboard goes on from there. On a phone nothing is focused, or its keyboard would cover what he wants to read.
    if (el && window.matchMedia?.('(pointer: fine)').matches) requestAnimationFrame(() => { el.focus(); el.setSelectionRange(end, end); });
  }, deps));
  const state = useSyncExternalStore(hearing.subscribe, hearing.snapshot, hearing.snapshot);
  useEffect(() => {
    const hidden = () => { if (document.visibilityState === 'hidden') hearing.hidden(); };
    const gone = () => hearing.cancel();
    document.addEventListener('visibilitychange', hidden);
    window.addEventListener('pagehide', gone);
    // Also when the chat locks and at a sign-out: this box goes away then.
    return () => { document.removeEventListener('visibilitychange', hidden); window.removeEventListener('pagehide', gone); hearing.cancel(); };
  }, [hearing]);
  return { hearing, ...state };
}

const clock = (seconds: number) => `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`;

/** The message box. While she answers there is Stop, and Send beside it as soon as he writes: what he sends then waits for her. Otherwise, while it is empty, the button is the microphone. */
export function Box({ state, tab, covered = false, waits: list, sends, deps, away }: { state: NovieState; tab: NovieTab; /** On another page than the talk (next/chat/HerFoot.tsx): her questions keep to theirs, and it is told of each message that goes. */ away?: () => void; /** A list lies over the page. */ covered?: boolean; /** The list of what waits, for the line that stands for it on a low view. */ waits?: { count: number; list: string; open: boolean; /** Not while she asks something. */ toggle: (() => void) | null }; /** He sends something. */ sends?: () => void; /** For tests: a made-up microphone. */ deps?: HearDeps }) {
  const t = useT();
  const { sendKey } = useAccountPreferences();
  const { draft, live, note, files } = state;
  const picker = useRef<HTMLInputElement>(null);
  const [tooMany, setTooMany] = useState(false);
  const [dropping, setDropping] = useState(false);
  const dragDepth = useRef(0);
  useEffect(() => { if (!state.takesFiles) { dragDepth.current = 0; setDropping(false); } }, [state.takesFiles]);
  const add = (chosen: File[]) => { if (chosen.length) setTooMany(!tab.addFiles(chosen)); };
  const hasFiles = (e: DragEvent) => Array.from(e.dataTransfer?.types ?? []).includes('Files');
  const ready = files.every((f) => f.id !== null);
  const something = !!draft.trim() || files.length > 0;
  // On a computer the box is ready to write in; on a phone that would push the keyboard into view.
  const box = useRef<HTMLTextAreaElement>(null), form = useRef<HTMLFormElement>(null);
  useEffect(() => {
    if (window.matchMedia?.('(hover: hover) and (pointer: fine)').matches && (!document.activeElement || document.activeElement === document.body)) box.current?.focus({ preventScroll: true });
  }, []);
  // She is at something: what he sends now waits until she is done, and the button says so.
  const waits = !!live && !live.lost && something;
  // Or he tells her now, and she reads it after the step she is at. Only where her door can, and not while she sleeps.
  const now = waits && !!draft.trim() && !files.length && state.steers && !!live.run && !live.stopping && !live.asleepUntil;
  const long = now && tooLongForNow(draft);
  // The new front end: under the box he chooses when she gets it, and Send does that.
  const next = front() === 'next', [when, setWhen] = useState<When>('after');
  const send = () => { if (something) { sends?.(); away?.(); } void (next && when === 'now' && now && !notNow(state, long) ? tab.tellNow() : tab.send()); };
  const minutes = note?.retryAfter ? Math.max(1, Math.ceil(note.retryAfter / 60)) : 0;
  const { hearing, at, seconds, why } = useHearing(tab, box, deps);
  const mayHear = useFeature('novieHears').on || !!deps;
  // Her answer has begun: its Stop needs the button.
  const answering = !!live && !live.lost;
  useEffect(() => { if (!answering) setWhen('after'); }, [answering]);
  useEffect(() => { if (answering) hearing.hidden(); }, [answering, hearing]);
  // Nor may it stay open where he can't see it: a list that lies over the page lies over its "Cancel" too. What he has said so far is written down.
  useEffect(() => { if (covered) hearing.hidden(); }, [covered, hearing]);
  // What he says belongs to this talk: until it is written down, no other one is opened.
  useEffect(() => { tab.speaks(at !== 'off'); return () => tab.speaks(false); }, [at, tab]);
  const listening = at === 'listening';
  // From the first moment there is a line that says so, and a way out beside it.
  const doing = at === 'off' ? '' : t(listening ? 'novie.hear.listening' : at === 'asking' ? 'novie.hear.asking' : 'novie.hear.writing');
  const speak = mayHear && !answering && (listening || !something);
  // What stands beside his words takes width from them.
  const none = useRef<HTMLFormElement>(null); // today's box keeps its height
  // A question about a task, never beside one for a permission.
  const asked = useTaskAsk(tab), taskAsk = next && !away && !state.card && !covered ? asked : null;
  useTallBox(next ? form : none, box, draft, waits, now, answering, state.takesFiles, list?.count, speak);
  return (
    <div className={next ? cn('nt-box nx-box', taskAsk && 'nx-box-asks') : 'nt-box'} data-sky-floor={next ? '' : undefined} data-sky-glass={next && !state.card && !taskAsk ? 'thick' : undefined} data-novie-hears={at}>
      {taskAsk && <TaskAsk key={`${taskAsk.task} ${taskAsk.round}`} tab={tab} row={taskAsk} />}
      <p role={note ? 'alert' : undefined} className="nt-note" data-novie-note={note?.code}>{note && <>{note.names ? t('novie.why.chooseAgain', { names: formatList(note.names.map(showDirectionControls)) }) : t(WHY[note.code])} {minutes > 0 && note.code === 'too_many' && t.plural('novie.why.inMinutes', minutes)} {note.cameBack && t('novie.why.kept')} {note.cut && t('novie.cut')}</>}</p>
      {long && <p role="status" className="nt-note" data-novie-long="">{t('novie.send.long')}</p>}
      {mayHear && (
        <>
          <p role={why ? 'alert' : undefined} className="nt-note" data-novie-hear-why={why ?? undefined}>{why && t(HEAR_WHY[why])}</p>
          {why === 'reload' && <Button type="button" variant="secondary" size="sm" className="nt-reload pointer-coarse:min-h-touch" onClick={() => window.location.reload()}>{t('novie.hear.reloadNow')}</Button>}
          <p role="status" className="sr-only">{doing}</p>
          {doing && (
            <div className="nt-hear">
              <span aria-hidden>{listening && <i />}{doing}</span>
              {listening && <span role="timer" aria-live="off">{t('novie.hear.time', { time: clock(seconds), max: clock(LONGEST_S) })}</span>}
              <Button type="button" variant="ghost" size="sm" className="pointer-coarse:min-h-touch" data-novie-hear-cancel="" onClick={() => hearing.cancel()}><X aria-hidden /> {t('common.cancel')}</Button>
            </div>
          )}
        </>
      )}
      {state.takesFiles && files.length > 0 && (
        <ul className="nt-files" aria-label={t('novie.file.list')}>
          {files.map((f) => <OneFile key={f.key} file={f} tab={tab} />)}
        </ul>
      )}
      <p role={state.leftOut ? 'alert' : undefined} className="nt-note" data-novie-left-out={state.leftOut ? '' : undefined}>{state.leftOut && t('novie.file.leftOut')}</p>
      <p role="status" className="nt-note" data-novie-holding={state.holding ? '' : undefined}>{state.holding && t('novie.think.going')}</p>
      {tooMany && <p role="alert" className="nt-note">{t('novie.file.tooMany', { count: MOST_FILES })}</p>}
      <form
        ref={form}
        className="composer forced-outline"
        data-novie-composer={waits && !next ? 'waits' : undefined}
        data-novie-dropping={dropping ? '' : undefined}
        onSubmit={(e) => { e.preventDefault(); send(); }}
        onKeyDown={(e) => { if (e.key === 'Escape' && at !== 'off') { e.preventDefault(); hearing.cancel(); } }}
        onDragEnter={(e) => { if (!state.takesFiles || !hasFiles(e)) return; e.preventDefault(); dragDepth.current += 1; setDropping(true); }}
        onDragOver={(e) => { if (!state.takesFiles || !hasFiles(e)) return; e.preventDefault(); e.dataTransfer.dropEffect = 'copy'; }}
        onDragLeave={(e) => { if (!state.takesFiles || !hasFiles(e)) return; dragDepth.current = Math.max(0, dragDepth.current - 1); if (!dragDepth.current) setDropping(false); }}
        onDrop={(e) => { if (!state.takesFiles) return; const dropped = Array.from(e.dataTransfer?.files ?? []); if (!dropped.length && !hasFiles(e)) return; e.preventDefault(); dragDepth.current = 0; setDropping(false); add(dropped); }}
      >
        {state.takesFiles && (
          <>
            <input ref={picker} type="file" multiple hidden data-novie-files="" aria-label={t('novie.file.add')} onChange={(e) => { const chosen = Array.from(e.target.files ?? []); e.target.value = ''; add(chosen); }} />
            <button type="button" className={next ? 'nt-plus nx-chip nx-chip-quiet' : 'nt-plus'} data-novie-plus="" aria-label={t('novie.file.add')} disabled={files.length >= MOST_FILES || state.moving} onClick={() => picker.current?.click()}>{next ? '+' : <Plus aria-hidden className="size-5" />}</button>
          </>
        )}
        <Textarea
          ref={box}
          rows={1} autoComplete="off" value={draft} placeholder={t('novie.box.placeholder')} aria-label={t('novie.box.placeholder')} data-novie-box="" readOnly={state.moving} aria-busy={state.moving || undefined}
          className={next ? 'overflow-y-auto px-0.5' : 'max-h-96 max-md:max-h-composer-mobile max-md:overflow-y-auto px-0.5'}
          onChange={(e) => tab.type(e.target.value)}
          onPaste={(e) => { const pasted = Array.from(e.clipboardData?.files ?? []); if (state.takesFiles && pasted.length) { e.preventDefault(); add(pasted); } }}
          onKeyDown={(e) => {
            if (composerKeyAction({ key: e.key, shiftKey: e.shiftKey, metaKey: e.metaKey, ctrlKey: e.ctrlKey, isComposing: e.nativeEvent.isComposing }, sendKey) !== 'send') return;
            e.preventDefault();
            send();
          }}
        />
        {list && (list.toggle ? (
          <button type="button" className="nt-waits" data-novie-waits-line="" aria-expanded={list.open} aria-controls={list.list} onClick={list.toggle}>
            <WaitsLine count={list.count} /> {list.open ? <ChevronDown aria-hidden className="size-4" /> : <ChevronUp aria-hidden className="size-4" />}
          </button>
        ) : <span className="nt-waits" data-novie-waits-line=""><WaitsLine count={list.count} /></span>)}
        <div className="comp-row">
          {/* One group: what she may do and how long she thinks get their places before it (feat/novie-choices). */}
          {next ? <ChatBoxEnd hearing={{ may: mayHear, at, start: () => void hearing.start(), finish: () => void hearing.finish() }} answering={answering} ready={something && ready} /> : <div className="nt-acts">
          <LevelButton level={tab.level} answering={answering} />
          {live && !live.lost && <button type="button" className="send stop" data-novie-stop="" aria-label={t(live.stopping ? 'novie.stopping' : 'novie.stop')} disabled={!live.run || live.stopping} onClick={() => void tab.stop()}><Square className="i s fill-current" strokeWidth={2} /></button>}
          {now && !long && <button type="button" className="nt-send-now" data-novie-tell="" onClick={() => { sends?.(); void tab.tellNow(); }}>{t('novie.send.now')}</button>}
          {waits ? <button type="submit" className="nt-send-later" data-novie-send="later" disabled={!ready || state.holding}>{t('novie.send.later')}</button>
            : speak
              ? (
                <button type="button" className="send stop" data-novie-speak={at} aria-label={t(listening ? 'novie.hear.stop' : 'novie.hear.start')} title={t(listening ? 'novie.hear.stop' : 'novie.hear.start')}
                  disabled={at === 'asking' || at === 'writing' || state.moving} onClick={() => void (listening ? hearing.finish() : hearing.start())}>
                  {listening ? <Square className="i s fill-current" strokeWidth={2} aria-hidden /> : <Mic className="i s" aria-hidden />}
                </button>
              )
              : !answering && <button type="submit" className="send" data-novie-send="" aria-label={t('common.send')} disabled={!something || !ready || state.moving || state.holding}><ArrowUp className="i s" /></button>}
          </div>}
        </div>
      </form>
      {next && <ChatTools state={state} tab={tab} when={when} choose={setWhen} long={long} />}
    </div>
  );
}

/** One file on its way: how far it is, why it didn't go, and a way to leave it out. */
function OneFile({ file, tab }: { file: Attached; tab: NovieTab }) {
  const t = useT();
  const percent = Math.round(file.part * 100);
  return (
    <li className="nt-file" data-novie-file={file.why ?? (file.id ? 'there' : 'going')}>
      {file.preview ? <img src={file.preview} alt="" /> : <FileText aria-hidden className="size-5 shrink-0" />}
      <span className="nt-file-name"><bdi>{showDirectionControls(file.name)}</bdi>
        <small role={file.why ? 'alert' : undefined}>{file.why ? t(FILE_WHY[file.why]) : file.id ? t('novie.file.there') : t('novie.file.going', { percent })}</small>
        {!file.id && !file.why && <progress max={100} value={percent} aria-label={file.name} />}
      </span>
      {file.why && !['heic', 'empty', 'too_large', 'too_old', 'gone'].includes(file.why) && <button type="button" aria-label={t('novie.file.retry', { name: file.name })} onClick={() => tab.files.retry(file.key)}><RotateCw aria-hidden className="size-4" /></button>}
      <button type="button" data-novie-file-remove="" aria-label={t('novie.file.remove', { name: file.name })} onClick={() => tab.files.remove(file.key)}><X aria-hidden className="size-4" /></button>
    </li>
  );
}
