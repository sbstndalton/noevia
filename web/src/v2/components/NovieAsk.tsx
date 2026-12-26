// Her question before she runs something, with "Allow once" and "Deny": the same card in "Our talk" and in the Diary. What she asks to run is shown as plain
// text, by this app, from the real command.
import { useEffect, useRef, useState } from 'react';
import { ArrowDown, ArrowUp } from 'lucide-react';
import { questionOf, type Card, type Code } from '../data/novie-tab';
import { showDirectionControls } from '../../shared/visible-controls';
import { useT } from '../i18n';
import { ApprovalCard, ApproveButton, DenyButton } from './ApprovalCard';
import { showEnd, showStart, useSeen } from './use-seen';
import '../i18n/common';
import '../i18n/novie';
import './novie-ask.css';

/** Why something with her did not work. */
export const WHY = {
  bad_request: 'novie.why.wrong', door_failed: 'novie.why.wrong', not_found: 'novie.why.wrong', already_sent: 'novie.why.wrong', too_large: 'novie.why.tooLarge', locked: 'novie.why.locked',
  touch_refused: 'novie.why.refused', challenge_over: 'novie.why.late', approval_over: 'novie.why.over', too_many: 'novie.why.tooMany', away: 'novie.why.away', lost: 'novie.why.lost',
  update: 'novie.why.update', cancelled: 'novie.why.cancelled', no_passkey: 'novie.why.noPasskey', not_now: 'novie.why.cancelled', full: 'novie.why.full', not_read: 'novie.why.notRead', no_older: 'novie.why.noOlder',
} as const satisfies Record<Code, string>;

export const may = (card: Card): boolean => card.choices.includes('once');
/**
 * Her question. The command is plain text and whole, empty lines too; "Allow once" works only after its beginning and its end were in view, and a line says where the rest is. The
 * two buttons stay in sight meanwhile, so "Deny" is always one press away.
 */
export function NovieAsk({ card, ends, busy, why, locked = false, onAllow, onDeny }: { card: Card; /** On this device's clock. */ ends: number; busy: boolean; why: Code | null; locked?: boolean; onAllow: () => void; onDeny: () => void }) {
  const t = useT();
  const start = useRef<HTMLSpanElement>(null), end = useRef<HTMLSpanElement>(null);
  // One rule for every question (use-seen.ts): its beginning and its end were before him, as they stand there now. That a press does nothing for the first half second
  // is the buttons' own (use-armed.ts).
  const says = useSeen(questionOf(card), end, false, start), more = may(card) && (says === 'below' || says === 'above');
  const [left, setLeft] = useState(() => Math.max(0, ends - Date.now()));
  useEffect(() => {
    const timer = window.setInterval(() => setLeft(Math.max(0, ends - Date.now())), 500);
    return () => window.clearInterval(timer);
  }, [ends]);
  const over = left === 0;
  const command = showDirectionControls(card.command);
  const count = card.command.split('\n').length;
  const minutes = `${Math.floor(Math.ceil(left / 1000) / 60)}:${String(Math.ceil(left / 1000) % 60).padStart(2, '0')}`;
  return (
    <ApprovalCard as="section" which={`${card.request} ${card.generation}`} start={start} tabIndex={-1} data-novie-ask={card.request} aria-label={t('novie.ask.label')} title={t('novie.ask.title')} className="nt-ask">
      {card.reason && <p className="nt-reason">{t('novie.ask.why')} <bdi>{showDirectionControls(card.reason)}</bdi></p>}
      {card.command && <pre aria-label={t('novie.ask.command')} tabIndex={0} className="nt-command">{command}</pre>}
      {!may(card) && <p className="nt-reason">{t('novie.ask.unreadable')}</p>}
      <span ref={end} data-novie-end="" aria-hidden className="nt-end" />
      <div className="nt-foot">
        {/* The line goes away once he has been there: the focus stays with the question, not nowhere. */}
        {more && (
          <button type="button" className="nt-more" data-novie-more={says} onClick={(e) => { e.currentTarget.closest<HTMLElement>('[data-novie-ask]')?.focus({ preventScroll: true }); if (says === 'above') showStart(start.current, end.current); else showEnd(end.current, start.current); }}>
            {says === 'above' ? <><ArrowUp aria-hidden className="size-4" /> {t('common.beginsAbove')}</> : <><ArrowDown aria-hidden className="size-4" /> {t.plural('novie.ask.goesOn', count)}</>}
          </button>
        )}
        <div className="nt-acts">
          {may(card) && !locked && <ApproveButton data-novie-allow="" disabled={says !== 'seen' || over || busy} title={more ? t('novie.ask.readFirst') : undefined} onClick={() => onAllow()}>{t('novie.ask.allow')}</ApproveButton>}
          <DenyButton data-novie-deny="" disabled={over || busy} onClick={() => onDeny()}>{t('novie.ask.deny')}</DenyButton>
          <span className="nt-left" role="timer" aria-live="off">{over ? t('novie.ask.over') : t('novie.ask.left', { time: minutes })}</span>
        </div>
        <p role="alert" className="nt-why">{why ? t(why === 'cancelled' ? 'novie.ask.cancelled' : WHY[why]) : ''}</p>
      </div>
    </ApprovalCard>
  );
}
