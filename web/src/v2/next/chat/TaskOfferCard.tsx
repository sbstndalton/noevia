// "Shall I make this a task?" card in Novie's talk (prototype novie-v62 `idea()` / `.idea`).
// Only shown when POST /api/chat/task-offer returns an offer (feature is off by default on the server).
// Nothing becomes a task without his press on Start; Start uses the Tasks page's own `tab.tasks.add()`.
// "Plan first" is intentionally omitted until the server's Act::Add supports a plan mode.
import { useEffect, useRef, useState } from 'react';
import type { NovieState, NovieTab } from '../../data/novie-tab';
import { useFeature } from '../../data/features';
import { sendable, useTasksOf, type TaskTry } from '../../data/novie-tasks';
import { showDirectionControls } from '../../../shared/visible-controls';
import { useT } from '../../i18n';
import { canRequestTaskOffer, isDiaryLocation, offerHelperKey, offerOutcomeKey, requestTaskOffer, type TaskOffer } from './task-offer';
import { useTaskAsk } from './TaskAsk';
import { useTooSoon } from './too-soon';
import '../../i18n/common';
import '../../i18n/novie';
import '../../i18n/nextChat';
import './chat.css';

type Outcome = 'going' | 'made' | 'back' | 'lost';

/** Returns a message to consider for a task offer ONLY if it is a new waiting message or the exact `him` line for `state.sent`.
 *  Never falls back to an older message (so a "Tell her now" hint in `state.told` can never re-offer a previous message). */
export function nextOfferCandidate(state: NovieState, seen: ReadonlySet<string>): { id: string; text: string } | null {
  for (let i = state.waiting.length - 1; i >= 0; i -= 1) {
    const w = state.waiting[i]!;
    if (!w.cut && w.text.trim() && !seen.has(w.id)) return { id: w.id, text: w.text };
  }
  const sentId = state.sent;
  if (!sentId || seen.has(sentId)) return null;
  if (state.told.some((h) => h.id === sentId)) return null;
  for (let i = state.lines.length - 1; i >= 0; i -= 1) {
    const l = state.lines[i]!;
    if (l.kind === 'said' && l.who === 'him' && l.id === sentId && !l.cut && l.text.trim()) return { id: l.id, text: l.text };
  }
  return null;
}

export function TaskOfferCard({ state, tab }: { state: NovieState; tab: NovieTab }) {
  const t = useT();
  const featureOn = useFeature('taskOffer').on;
  const tasksState = useTasksOf(tab.tasks);
  const asked = useTaskAsk(tab);
  const blockedByQuestion = !!state.card || !!asked;
  const [offer, setOffer] = useState<TaskOffer | null>(null);
  const [outcome, setOutcome] = useState<Outcome | null>(null);
  const [startedText, setStartedText] = useState<string | null>(null);
  // Seeded with all IDs present at mount so opening old history never triggers a request.
  const seenIds = useRef<Set<string> | null>(null);
  if (seenIds.current === null) {
    const init = new Set<string>();
    if (state.sent) init.add(state.sent);
    for (const l of state.lines) init.add(l.id);
    for (const w of state.waiting) init.add(w.id);
    for (const h of state.told) init.add(h.id);
    seenIds.current = init;
  }
  const abortRef = useRef<AbortController | null>(null);
  const wasTry = useRef<TaskTry | null>(null);

  const cancel = () => {
    abortRef.current?.abort();
    abortRef.current = null;
  };

  // Clear immediately if feature off, locked, in Diary, or Tasks becomes unavailable.
  useEffect(() => {
    if (!featureOn || state.at !== 'open' || !tasksState.on || isDiaryLocation()) {
      cancel();
      setOffer(null);
      setOutcome(null);
      setStartedText(null);
    }
  }, [featureOn, state.at, tasksState.on]);

  // Also abort and clear on hash navigation into Diary.
  useEffect(() => {
    const onHash = () => {
      if (isDiaryLocation()) {
        cancel();
        setOffer(null);
        setOutcome(null);
        setStartedText(null);
      }
    };
    window.addEventListener('hashchange', onHash);
    return () => {
      window.removeEventListener('hashchange', onHash);
      cancel();
    };
  }, []);

  // Ask POST /api/chat/task-offer when he sends a new message in this session (including queued while she replies).
  // Each message id is added to seenIds once so it can never be offered a second time.
  useEffect(() => {
    const seen = seenIds.current!;
    for (const h of state.told) seen.add(h.id);
    if (state.sent && state.told.some((h) => h.id === state.sent)) {
      seen.add(state.sent);
      return;
    }
    const found = nextOfferCandidate(state, seen);
    if (!found) return;
    seen.add(found.id);
    if (!featureOn || state.at !== 'open' || !tasksState.on || isDiaryLocation()) return;
    const text = found.text;
    if (!canRequestTaskOffer({ featureOn, at: state.at, tasksOn: tasksState.on, message: text, userId: tab.userId })) {
      setOffer(null);
      setOutcome(null);
      setStartedText(null);
      return;
    }
    cancel();
    const ac = new AbortController();
    abortRef.current = ac;
    setOffer(null);
    setOutcome(null);
    setStartedText(null);
    void requestTaskOffer(text, {
      featureOn,
      userId: tab.userId,
      at: state.at,
      tasksOn: tasksState.on,
      signal: ac.signal,
    }).then((res) => {
      if (ac.signal.aborted || isDiaryLocation()) return;
      if (res.status === 'offer') setOffer(res.offer);
    });
  }, [featureOn, state.sent, state.lines, state.waiting, state.told, state.at, tasksState.on, tab.userId]);

  // Track the fate of a Start press using the same NovieTasksStore try entry as MessageActs.
  const mine = startedText ? sendable(startedText) : null;
  const currentTry = mine ? tasksState.tries.find((x) => x.act === 'add' && x.body.text === mine) ?? null : null;
  const addFailed = !!tasksState.why[''];
  useEffect(() => {
    const before = wasTry.current;
    wasTry.current = currentTry;
    if (currentTry) setOutcome(currentTry.how === 'lost' ? 'lost' : 'going');
    else if (before) setOutcome(addFailed || before.how === 'lost' ? 'back' : 'made');
  }, [currentTry, addFailed]);

  const visibleOffer = featureOn && state.at === 'open' && tasksState.on && !isDiaryLocation() && !blockedByQuestion && !!offer;
  const shownKey = useRef(0);
  const wasVisible = useRef(false);
  if (visibleOffer && !wasVisible.current) shownKey.current += 1;
  wasVisible.current = visibleOffer;
  const tooSoon = useTooSoon(visibleOffer ? `offer:${shownKey.current}:${offer?.message ?? ''}` : '');

  if (!featureOn || state.at !== 'open' || !tasksState.on || isDiaryLocation() || blockedByQuestion) return null;
  if (!offer && !outcome) return null;

  const dismiss = () => {
    cancel();
    setOffer(null);
    setOutcome(null);
    setStartedText(null);
  };

  if (outcome && !offer) {
    const key = outcome === 'going' ? 'nextChat.taskGoing' : outcome === 'made' ? 'nextChat.taskMade' : outcome === 'back' ? 'nextChat.taskBack' : 'nextChat.taskLost';
    return (
      <div className="nx-group nxc-idea nxc-idea-done" data-sky-glass="" data-next-offer={outcome}>
        <p role="status" className="nx-row-meta">{t(key)}</p>
        {outcome !== 'going' && (
          <div className="nx-actions nxc-idea-acts">
            <button type="button" className="nx-chip nx-chip-quiet" data-next-offer-dismiss="" onClick={dismiss}>{t('common.dismiss')}</button>
          </div>
        )}
      </div>
    );
  }

  if (!offer) return null;

  const busy = tab.tasks.busy('add');
  const start = () => {
    if (busy || tooSoon || blockedByQuestion || state.at !== 'open' || !tasksState.on || isDiaryLocation()) return;
    const raw = offer.message;
    setStartedText(raw);
    setOffer(null);
    setOutcome('going');
    tab.tasks.add(raw);
  };

  return (
    <div className="nx-group nxc-idea" data-sky-glass="" data-next-offer="shown" role="region" aria-label={t('nextChat.offer.from')}>
      <div className="nx-row nxc-idea-row">
        <span className="nx-mark nxc-idea-seat" aria-hidden="true" />
        <small className="nxc-idea-from">{t('nextChat.offer.from')}</small>
        <b className="nx-row-title">{t('nextChat.offer.title')}</b>
        <small className="nx-row-meta" dir="auto">{showDirectionControls(offer.title)}</small>
        <span className="nxc-idea-how">
          <span>{t('nextChat.offer.who')} <b>{t(offerHelperKey(offer.helpers))}</b></span>
          <span>{t('nextChat.offer.get')} <b>{t(offerOutcomeKey(offer.helpers))}</b></span>
        </span>
      </div>
      <div className="nx-actions nxc-idea-acts">
        <button type="button" className="nx-chip nx-chip-main" data-next-offer-start="" disabled={busy || tooSoon} onClick={start}>{t('nextChat.offer.start')}</button>
        <button type="button" className="nx-chip nx-chip-quiet" data-next-offer-dismiss="" onClick={dismiss}>{t('nextChat.offer.justTalking')}</button>
      </div>
    </div>
  );
}
