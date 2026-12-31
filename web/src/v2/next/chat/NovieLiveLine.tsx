// NV-1: Honest quiet live status line in Novie's section.
// Shows real non-private working status ("Novie is working, since HH:MM" + her words if present) or the last non-private finished item when idle.
// Shows NOTHING (null) during private rounds, sleep hour, Stop, locked, away, lost/unsure, or Diary.
// Zero animations, zero moving dots, zero fake timestamps.
import { useNovieLog, type NovieLogState } from '../../data/novie-log';
import type { Doing, NovieState, NovieTab } from '../../data/novie-tab';
import { isNext } from '../../front';
import { formatClock } from '../../i18n/format';
import { isDiaryLocation } from './task-offer';
import './novie-live-line.css';

export interface LiveLineInput {
  doing: Doing | null;
  away: string | null;
  sure: boolean;
  log?: Pick<NovieLogState, 'running' | 'rows' | 'lost'> | null;
  inDiary?: boolean;
  locale?: string;
}

export interface LiveLineResult {
  mode: 'working' | 'idle';
  text: string;
  since: number | null;
  words: string | null;
}

const MAX_WORDS = 160;

const validMs = (v: unknown): number | null =>
  typeof v === 'number' && Number.isFinite(v) && v > 0 ? v : null;

const parseIsoMs = (v: unknown): number | null => {
  if (typeof v !== 'string' || !v.trim()) return null;
  const parsed = Date.parse(v);
  return Number.isFinite(parsed) && parsed > 0 ? parsed : null;
};

const cleanWords = (v: unknown): string | null => {
  if (typeof v !== 'string') return null;
  const cleaned = v.replace(/[\u0000-\u001f\u007f]+/g, ' ').replace(/\s+/g, ' ').trim();
  if (!cleaned) return null;
  return cleaned.length > MAX_WORDS ? `${cleaned.slice(0, MAX_WORDS - 1).trimEnd()}…` : cleaned;
};

const joinParts = (head: string, words: string | null): string =>
  words ? `${head} · ${words}` : head;

/** Pure resolver for Novie's live status line. Never fabricates a clock and fails closed on every privacy/charter border. */
export function resolveNovieLiveLine(state: NovieState, input: LiveLineInput): LiveLineResult | null {
  const { doing, away, sure, log = null, inDiary = false, locale } = input;

  // Hard privacy & charter borders: show NOTHING.
  if (inDiary) return null;
  if (state.at !== 'open') return null;
  if (!sure) return null;
  if (away || state.mood === 'away') return null;
  if (state.mood === 'asleep' || state.live?.asleepUntil) return null;
  if (state.live?.stopping) return null;
  if (state.live?.lost) return null;
  if (doing?.kind === 'own' || doing?.kind === 'night') return null;

  const formatWorking = (since: number | null, words: string | null): LiveLineResult => {
    const clock = since !== null ? formatClock(since, locale) : '';
    const head = clock ? `Novie is working, since ${clock}` : 'Novie is working';
    return { mode: 'working', text: joinParts(head, words), since, words };
  };

  // 1) Active live round on this page (once she has actually begun).
  if (state.live && state.live.run && state.live.began !== false) {
    const runningLog = log && !log.lost ? log.rows.find((e) => e.kind === 'chat' && !e.end) : undefined;
    const since =
      validMs(state.live.since) ??
      validMs(state.live.steps[0]?.since) ??
      (doing?.kind === 'here' || doing?.kind === 'elsewhere' ? validMs(doing.since) : null) ??
      (runningLog ? parseIsoMs(runningLog.at) : null);
    const words =
      (doing?.kind === 'here' || doing?.kind === 'elsewhere' ? cleanWords(doing.words) : null) ??
      cleanWords(runningLog?.line);
    return formatWorking(since, words);
  }

  // 2) Active non-private round elsewhere (her own words & real start time only).
  if (state.mood === 'awake' && doing?.kind === 'elsewhere') {
    const since = validMs(doing.since);
    const words = cleanWords(doing.words);
    return formatWorking(since, words);
  }

  // 3) Active non-private log run (server-scrubbed of all private/Diary entries).
  if (log && !log.lost && typeof log.running === 'number' && log.running > 0) {
    const runningEntry = log.rows.find((e) => e.kind === 'chat' && !e.end);
    const since = runningEntry ? parseIsoMs(runningEntry.at) : null;
    const words = runningEntry ? cleanWords(runningEntry.line) : null;
    return formatWorking(since, words);
  }

  // 4) Idle: show the last non-private finished item from her scrubbed log. If stopped or none, show nothing.
  if (log && !log.lost && log.rows.length > 0) {
    if (log.rows[0]?.end === 'stopped') return null;
    const lastDone = log.rows.find((e) => e.end === 'done' && cleanWords(e.line) !== null);
    if (!lastDone) return null;
    const words = cleanWords(lastDone.line);
    if (!words) return null;
    const since = parseIsoMs(lastDone.at);
    const clock = since !== null ? formatClock(since, locale) : '';
    const text = clock ? `Last finished ${clock}: ${words}` : `Last finished: ${words}`;
    return { mode: 'idle', text, since, words };
  }

  return null;
}

/** Quiet, static status line rendered underneath her thinking picture in Novie's section (/next). */
export function NovieLiveLine({ state, tab }: { state: NovieState; tab: NovieTab }) {
  const log = useNovieLog(tab.log);
  if (!isNext()) return null;
  const resolved = resolveNovieLiveLine(state, {
    doing: tab.doing(),
    away: tab.awayUntil(),
    sure: tab.sure(),
    log,
    inDiary: isDiaryLocation(),
  });
  if (!resolved) return null;
  return (
    <p className="nv-live-line" data-novie-live-line={resolved.mode}>
      {resolved.text}
    </p>
  );
}
