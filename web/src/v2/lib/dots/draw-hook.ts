// Small hook connecting draw-client.ts + local photo picture to NovieDots.tsx without touching engine.ts.
// Runs ONLY on /next (`isNext() === true`); today's Novie page is untouched.
// Server requests are gated strictly on GET /api/features (`drawBlocks === true`), while on-device
// photo-to-dots stays available on /next regardless of the server flag (still blocked when locked,
// in Diary, during private time, or while she asks for Allow).
// Steps aside while Novie is actively replying by remembering the latest safe step across the reply
// ending, shows it for at most STEP_HOLD_MS after she finishes so the sun always comes back over
// "Here", and retries up to DRAW_MAX_BUSY_RETRIES times when the server answers reason "busy".
import { useEffect, useRef, useState } from 'react';
import { useFeature } from '../../data/features';
import { isNext } from '../../front';
import type { NovieState, NovieTab } from '../../data/novie-tab';
import { isDiaryLocation } from '../../next/chat/task-offer';
import {
  clearDrawCache,
  DRAW_BUSY_RETRY_MS,
  DRAW_MAX_BUSY_RETRIES,
  drawWordsOf,
  isPrivateTime,
  requestDrawBlocks,
  useLocalPhotoPicture,
  useWhoDraws,
} from './draw-client';
import type { Picture } from './pictures';

/** How long a deferred step picture may linger after a reply ends before returning to the sun. */
export const STEP_HOLD_MS = 4_000;

export function useDrawnPicture(state: NovieState, tab: NovieTab, asks: string | null): Picture | null {
  const nextFace = isNext();
  const featureOn = useFeature('drawBlocks').on;
  const whoDraws = useWhoDraws();
  const photo = useLocalPhotoPicture();
  const [drawn, setDrawn] = useState<{ words: string; pic: Picture } | null>(null);
  const [heldStep, setHeldStep] = useState<string | null>(null);
  const [retryTick, setRetryTick] = useState(0);
  const pendingStepRef = useRef<string | null>(null);
  const holdTimerRef = useRef<number | null>(null);
  const retryCountRef = useRef<{ words: string; count: number }>({ words: '', count: 0 });
  const retryTimerRef = useRef<number | null>(null);
  const abortRef = useRef<AbortController | null>(null);
  const wasReplyingRef = useRef(false);

  const inDiary = isDiaryLocation();
  const priv = isPrivateTime(state, tab);
  const lost = !!state.live?.lost;
  const replying = !!state.live && !lost;
  const safetyBlocked = !nextFace || state.at !== 'open' || inDiary || priv || !!asks || !!state.card;
  const netBlocked = safetyBlocked || !featureOn || lost;
  const liveWords = safetyBlocked || lost ? null : drawWordsOf(state, tab);

  const clearHold = () => {
    if (holdTimerRef.current !== null) {
      window.clearTimeout(holdTimerRef.current);
      holdTimerRef.current = null;
    }
  };

  const cancelRetry = () => {
    if (retryTimerRef.current !== null) {
      window.clearTimeout(retryTimerRef.current);
      retryTimerRef.current = null;
    }
  };

  // Remember the latest safe step while replying so it can be requested once her reply ends.
  if (netBlocked || whoDraws !== 'tiny') {
    pendingStepRef.current = null;
  } else if (replying && liveWords) {
    pendingStepRef.current = liveWords;
  }

  // Transition replying -> idle: hold the deferred step for STEP_HOLD_MS only, then return to the sun.
  useEffect(() => {
    const wasReplying = wasReplyingRef.current;
    wasReplyingRef.current = replying;
    if (netBlocked || whoDraws !== 'tiny') {
      clearHold();
      setHeldStep(null);
      pendingStepRef.current = null;
      return;
    }
    if (liveWords && !replying) {
      // She has an active step elsewhere: show it as long as it is true.
      clearHold();
      setHeldStep(null);
      pendingStepRef.current = null;
      return;
    }
    if (wasReplying && !replying && pendingStepRef.current) {
      const step = pendingStepRef.current;
      pendingStepRef.current = null;
      clearHold();
      setHeldStep(step);
      holdTimerRef.current = window.setTimeout(() => {
        holdTimerRef.current = null;
        setHeldStep(null);
        setDrawn(null);
      }, STEP_HOLD_MS);
    } else if (!replying && !liveWords && !heldStep) {
      clearHold();
      setDrawn(null);
    }
  }, [netBlocked, whoDraws, replying, liveWords, heldStep]);

  const targetWords = netBlocked ? null : replying ? null : (liveWords ?? heldStep);

  // Clear drawn cache & abort immediately on non-/next / feature off / Diary / private time / Allow / lock / lost.
  useEffect(() => {
    if (netBlocked || whoDraws !== 'tiny') {
      cancelRetry();
      clearHold();
      abortRef.current?.abort();
      abortRef.current = null;
      if (netBlocked) {
        setDrawn(null);
        setHeldStep(null);
        pendingStepRef.current = null;
        retryCountRef.current = { words: '', count: 0 };
        if (!featureOn || inDiary || state.at !== 'open') clearDrawCache();
      }
    }
  }, [netBlocked, featureOn, inDiary, state.at, whoDraws]);

  // Also abort on hash navigation into Diary.
  useEffect(() => {
    const onHash = () => {
      if (isDiaryLocation()) {
        cancelRetry();
        clearHold();
        abortRef.current?.abort();
        abortRef.current = null;
        setDrawn(null);
        setHeldStep(null);
        pendingStepRef.current = null;
        clearDrawCache();
      }
    };
    window.addEventListener('hashchange', onHash);
    return () => {
      window.removeEventListener('hashchange', onHash);
      cancelRetry();
      clearHold();
      abortRef.current?.abort();
    };
  }, []);

  useEffect(() => {
    if (!nextFace || !featureOn || whoDraws !== 'tiny' || netBlocked || photo) {
      cancelRetry();
      abortRef.current?.abort();
      abortRef.current = null;
      if (!nextFace || whoDraws !== 'tiny' || !featureOn) setDrawn(null);
      return;
    }
    if (!targetWords) {
      cancelRetry();
      abortRef.current?.abort();
      abortRef.current = null;
      if (!replying) setDrawn(null);
      return;
    }
    if (drawn?.words === targetWords) return;
    if (retryCountRef.current.words !== targetWords) {
      retryCountRef.current = { words: targetWords, count: 0 };
    }
    cancelRetry();
    abortRef.current?.abort();
    const ac = new AbortController();
    abortRef.current = ac;
    void requestDrawBlocks(targetWords, {
      featureOn,
      userId: tab.userId,
      whoDraws,
      at: state.at,
      privateTime: priv,
      asksAllow: !!asks || !!state.card,
      signal: ac.signal,
    }).then((res) => {
      if (ac.signal.aborted || isDiaryLocation()) return;
      if (res.status === 'ok') {
        retryCountRef.current = { words: targetWords, count: 0 };
        setDrawn({ words: targetWords, pic: res.picture });
      } else if (res.status === 'busy' && retryCountRef.current.count < DRAW_MAX_BUSY_RETRIES) {
        retryCountRef.current = { words: targetWords, count: retryCountRef.current.count + 1 };
        retryTimerRef.current = window.setTimeout(() => {
          retryTimerRef.current = null;
          if (!ac.signal.aborted && !isDiaryLocation()) setRetryTick((n) => n + 1);
        }, DRAW_BUSY_RETRY_MS);
      } else {
        setDrawn(null);
      }
    });
  }, [nextFace, featureOn, whoDraws, netBlocked, replying, targetWords, photo, tab.userId, state.at, priv, asks, state.card, drawn?.words, retryTick]);

  if (safetyBlocked) return null;
  if (photo) return photo;
  if (!featureOn || whoDraws !== 'tiny') return null;
  if (drawn && targetWords && drawn.words === targetWords) return drawn.pic;
  return null;
}
