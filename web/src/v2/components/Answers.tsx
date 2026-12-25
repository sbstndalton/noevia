import { useContext, type ReactNode } from 'react';
import type { AnswerKind } from '../lib/answer-guard';
import '../i18n/common';
import { useT } from '../i18n';
import { Folded, Reading } from './ApprovalCard';
import { useArmed } from './use-armed';
import './answers.css';

// The answers to a permission question, the same on every page: Decline left, Allow once right, where Send is, and the lasting one in a row of its own above them.
// What is asked about stays where it is; this is only the buttons. Only the app draws them: a card written by the model (src/v2/genui) must never import this file.
// - A press counts only on a button that has stood still for a moment (use-armed.ts).
// - What allows stays off until the request was in view (use-seen.ts); Decline always works.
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
  /** Whether the request was in view. Left out inside an ApprovalCard with `asks`: the card knows. Without either, nothing can be allowed. */
  read?: boolean;
  /** The element that says why nothing can be allowed yet. */
  why?: string;
  /** Other buttons of the question, which answer nothing ("Try again", "Open in Code"). */
  extra?: ReactNode;
}

/** One answer. A press counts as use-armed.ts says; another question makes it a new button. */
function One({ kind, name, question, answer, off, why, children }: { kind: AnswerKind; name: string; question: string; answer: Answer; off: boolean; why?: string; children: ReactNode }) {
  const armed = useArmed(kind, question, answer.onAnswer);
  return <button type="button" {...answer.attrs} {...armed} data-answer={name} disabled={off} aria-describedby={why}>{children}</button>;
}

export function Answers({ id, decline, once, always, busy = false, read, why, extra }: AnswersProps) {
  const t = useT();
  const card = useContext(Reading);
  const folded = useContext(Folded);
  const open = !busy && !folded && (read ?? card?.seen ?? false);
  const says = open ? undefined : why ?? card?.way;
  return (
    // In the code, and for the Tab key, the lasting answer comes last; it is drawn above.
    <div className="answers" data-answers={id}>
      <div className="answers-main">
        <One kind="decline" name="deny" question={id} answer={decline} off={busy}>{decline.label ?? t('common.answer.decline')}</One>
        {once && <One kind="once" name="approve" question={id} answer={once} off={!open} why={says}>{once.label ?? t('common.answer.once')}</One>}
      </div>
      {(always || extra) && (
        <div className="answers-apart">
          {extra}
          {always && <One kind="always" name="more" question={id} answer={always} off={!open} why={says}>{t('common.answer.always')} <span>{always.scope}</span></One>}
        </div>
      )}
    </div>
  );
}
