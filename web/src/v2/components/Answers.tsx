import { useContext, useEffect, useLayoutEffect, useRef, type ReactNode } from 'react';
import { AnswerGuard, type AnswerKind } from '../lib/answer-guard';
import '../i18n/common';
import { useT } from '../i18n';
import { Folded, Reading } from './ApprovalCard';
import './answers.css';

// The answers to a permission question, the same on every page: Decline left, Allow once right, where Send is, and the lasting one in a row of its own above them.
// What is asked about stays where it is; this is only the buttons. Only the app draws them: a card written by the model (src/v2/genui) must never import this file.
// - A press counts only on a button that has stood still for a moment (lib/answer-guard.ts).
// - What allows stays off until the end of the request was in view; Decline always works.
// - The focus is never put on an answer here, and a key held down allows nothing.

export interface Answer {
  onAnswer: () => void;
  /** Its own words, only where it is no permission ("Approve the plan"). */
  label?: string;
  /** data-… names a page's own tests or styles look for. */
  attrs?: Record<`data-${string}`, string>;
}
export interface AnswersProps {
  /** Which question this is: an answer belongs to the one that was on screen. */
  id: string;
  decline: Answer;
  /** Absent when nothing can be allowed. */
  once?: Answer;
  /** The lasting one, only where there is one; `scope` says how far it goes ("in this chat"), because it isn't for ever. */
  always?: Answer & { scope: string };
  busy?: boolean;
  /** Whether the end of the request was in view. Left out inside an ApprovalCard with `asks`: the card knows. Without either, nothing can be allowed. */
  read?: boolean;
  /** The element that says why nothing can be allowed yet. */
  why?: string;
  /** Other buttons of the question, which answer nothing ("Try again", "Open in Code"). */
  extra?: ReactNode;
}

export function Answers({ id, decline, once, always, busy = false, read, why, extra }: AnswersProps) {
  const t = useT();
  const card = useContext(Reading);
  const folded = useContext(Folded);
  const open = !busy && !folded && (read ?? card?.seen === 'seen');
  const guard = useRef<AnswerGuard | null>(null);
  guard.current ??= new AnswerGuard();
  const buttons = useRef<Partial<Record<AnswerKind, HTMLButtonElement | null>>>({});
  const down = useRef<{ kind: AnswerKind; counts: boolean } | null>(null);
  const look = useRef(() => undefined as void);
  look.current = () => {
    for (const kind of ['decline', 'once', 'always'] as const) {
      const b = buttons.current[kind];
      const r = b?.getBoundingClientRect();
      guard.current!.see(kind, b && r ? { x: r.x, y: r.y, w: r.width, h: r.height } : null, !!b && !b.disabled);
    }
  };
  useLayoutEffect(() => { guard.current!.reset(); down.current = null; }, [id]);
  useLayoutEffect(() => look.current());
  useEffect(() => {
    const timer = window.setInterval(() => look.current(), 100);
    return () => window.clearInterval(timer);
  }, []);

  const button = (kind: AnswerKind, name: string, a: Answer, words: ReactNode, off: boolean) => (
    <button
      type="button" ref={(el) => { buttons.current[kind] = el; }} {...a.attrs} data-answer={name} disabled={off} aria-describedby={kind !== 'decline' && !open ? why : undefined}
      onPointerDown={() => { look.current(); down.current = { kind, counts: guard.current!.counts(kind) }; }}
      onKeyDown={(e) => { if (e.repeat && kind !== 'decline' && (e.key === 'Enter' || e.key === ' ')) e.preventDefault(); }}
      onClick={(e) => {
        look.current();
        const began = down.current;
        down.current = null;
        // A finger that came down before the button stood still doesn't count, however late it is lifted. A key has no such beginning (detail 0).
        if (!guard.current!.counts(kind) || (e.detail > 0 && began && !(began.kind === kind && began.counts))) return;
        a.onAnswer();
      }}
    >{words}</button>
  );
  return (
    // In the code, and for the Tab key, the lasting answer comes last; it is drawn above.
    <div className="answers" data-answers={id}>
      <div className="answers-main">
        {button('decline', 'deny', decline, decline.label ?? t('common.answer.decline'), busy)}
        {once && button('once', 'approve', once, once.label ?? t('common.answer.once'), !open)}
      </div>
      {(always || extra) && (
        <div className="answers-apart">
          {extra}
          {always && button('always', 'more', always, <>{t('common.answer.always')} <span>{always.scope}</span></>, !open)}
        </div>
      )}
    </div>
  );
}
