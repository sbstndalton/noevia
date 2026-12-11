import type { Message } from '../../shared/types';
import '../i18n/chat';
import { t } from '../i18n';
import { formatCount, formatFixed, formatPct } from '../i18n/format';

// C16 The speed line under a reply. Classic's live stats bar (StatsBar.tsx) shows tokens per second, time to the first word, the GPU and the speed-up
// ("MTP") acceptance. v2 shows the reply's own figures in one quiet line, in plain words; the engine and GPU figures stay in the Engine page's strip. A figure
// the stream did not report is left out, never shown as zero. Pure, no React.

type Usage = { timeToFirstToken?: unknown; drafted?: unknown; accepted?: unknown };
const finite = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v);
const count = (v: unknown): v is number => finite(v) && Number.isSafeInteger(v) && v >= 0;

/** What the stream's usage event adds to a reply: seconds to the first word, and the share of speed-up guesses that were right (only when some were made). */
export function replyExtrasFromUsage(ev: Usage): Message['replyExtras'] | null {
  const first = finite(ev.timeToFirstToken) && ev.timeToFirstToken >= 0 ? ev.timeToFirstToken : null;
  const rate = count(ev.drafted) && ev.drafted > 0 && count(ev.accepted) && ev.accepted <= ev.drafted ? ev.accepted / ev.drafted : null;
  return first === null && rate === null ? null : { firstTokenSeconds: first, mtpRate: rate };
}

/** The line: speed, size, total time, then the extras. */
export function statsLine(m: Pick<Message, 'stats' | 'replyExtras'>): string {
  const s = m.stats;
  const x = m.replyExtras;
  return [
    s?.tokensPerSecond ? t('chat.stats.tokensPerSecond', { value: formatFixed(s.tokensPerSecond, 1) }) : null,
    s?.completionTokens ? t('chat.stats.tokens', { count: formatCount(s.completionTokens, undefined, 0) }) : null,
    s?.elapsedMs ? t('chat.stats.seconds', { value: formatFixed(s.elapsedMs / 1000, 1) }) : null,
    x?.firstTokenSeconds != null ? t('chat.stats.firstWord', { value: formatFixed(x.firstTokenSeconds, x.firstTokenSeconds < 10 ? 2 : 1) }) : null,
    x?.mtpRate != null ? t('chat.stats.speedUp', { percent: formatPct(Math.round(x.mtpRate * 100)) }) : null,
  ].filter(Boolean).join(' · ');
}
