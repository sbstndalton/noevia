// What she did in an answer that is over: one quiet line under it. A press asks her door for the steps, a press on a step opens the short piece of what the tool
// said (server: rs/bins/noevia-server/src/novie_tab/past.rs). Nothing is asked before that, and nothing is kept: with the talk it is gone.
//
// EVERY string of a step is foreign and only ever text: no Markdown, no link, no picture, and signs that turn the line are shown as what they are.
import { useEffect, useId, useLayoutEffect, useRef, useState } from 'react';
import { ChevronRight } from 'lucide-react';
import { showDirectionControls } from '../../shared/visible-controls';
import { Button } from '../components/ui/button';
import type { NovieTab, Step, Steps } from '../data/novie-tab';
import { useT } from '../i18n';
import '../i18n/common';
import '../i18n/novie';
import './novie-steps.css';

/** The kinds this page has words for. Another one has only its title. */
const WORDS = {
  planning: 'novie.doing.planning', memory: 'novie.doing.memory', reading: 'novie.doing.reading', looking: 'novie.doing.looking', listening: 'novie.doing.listening',
  searching: 'novie.doing.searching', browsing: 'novie.doing.browsing', writing: 'novie.doing.writing', drawing: 'novie.doing.drawing', terminal: 'novie.doing.terminal',
  screen: 'novie.doing.screen', helping: 'novie.doing.helping', asking: 'novie.doing.asking', thinking: 'novie.doing.thinking', diary: 'novie.steps.diary', shortening: 'novie.steps.shortening',
} as const;
/** `tool` is also what our server makes of a kind it doesn't know: then her door's own title says more. */
const wordOf = ({ kind, title }: Step) => (Object.hasOwn(WORDS, kind) ? WORDS[kind as keyof typeof WORDS] : kind === 'tool' && title === 'Using a tool' ? 'novie.doing.tool' as const : null);

/** What he has opened stands below the edge, at the end of the talk above all: the talk moves up just so far that it is in view, and never so far that the line he pressed is not. */
function showWhole(all: HTMLElement | null) {
  const talk = all?.closest<HTMLElement>('.nt-scroll');
  if (!all || !talk) return;
  const view = talk.getBoundingClientRect(), box = all.getBoundingClientRect(), end = view.bottom - (parseFloat(getComputedStyle(talk).paddingBottom) || 0);
  // The two arrows stand over the talk at its right, above the box: on a narrow phone they would lie on the last line of it.
  const ways = talk.parentElement?.querySelector('[data-novie-ways]')?.getBoundingClientRect(), under = ways && ways.height > 0 && box.right > ways.left ? ways.top - 4 : end, edge = Math.min(end, under);
  const by = Math.min(box.bottom - edge, box.top - view.top - 24);
  if (by > 0) talk.scrollTop += by;
}

export function NovieSteps({ line, did, tab, reading }: { line: string; /** How many. */ did: number; tab: NovieTab; /** He opens it to read: the talk stays where it is. */ reading: () => void }) {
  const t = useT();
  const id = useId();
  const [open, setOpen] = useState(false);
  const [got, setGot] = useState<Steps | 'gone' | 'lost' | 'asking' | null>(null);
  const here = useRef(true);
  useEffect(() => { here.current = true; return () => { here.current = false; }; }, []);
  const ask = async () => {
    setGot('asking');
    const said = await tab.stepsOf(line);
    if (here.current) setGot(said);
  };
  const press = () => {
    pressed.current = !open;
    if (!open) { reading(); if (got === null || got === 'lost') void ask(); }
    setOpen(!open);
  };
  const all = useRef<HTMLDivElement>(null);
  // Once for each press: when the answer is there, or at once when it has been there before.
  const pressed = useRef(false);
  useLayoutEffect(() => {
    if (!open || !pressed.current || got === 'asking' || got === null) return;
    pressed.current = false;
    showWhole(all.current);
  }, [open, got]);
  const steps = typeof got === 'object' ? got : null;
  return (
    <div ref={all} className="nt-steps" data-novie-steps={open ? 'open' : 'shut'}>
      <button type="button" className="nt-steps-line" aria-expanded={open} aria-controls={id} onClick={press}>
        <ChevronRight aria-hidden className="size-4" /> {t.plural('novie.steps.count', steps?.list.length || did)}
      </button>
      <div id={id} hidden={!open} className="nt-steps-in">
        <p role="status" className="nt-steps-said">
          {got === 'asking' ? t('novie.thing.loading') : got === 'gone' ? t('novie.steps.gone') : got === 'lost' ? t('novie.steps.lost') : steps?.private ? t('novie.steps.private') : steps && !steps.list.length ? t('novie.steps.none') : ''}
        </p>
        {got === 'lost' && <Button type="button" variant="ghost" size="sm" className="pointer-coarse:min-h-touch" data-novie-steps-again="" onClick={() => void ask()}>{t('common.tryAgain')}</Button>}
        {steps && steps.list.length > 0 && <ol className="nt-steps-list">{steps.list.map((s, i) => <One key={i} step={s} />)}</ol>}
      </div>
    </div>
  );
}

function One({ step }: { step: Step }) {
  const t = useT();
  const id = useId();
  const [open, setOpen] = useState(false), whole = useRef<HTMLLIElement>(null);
  useLayoutEffect(() => { if (open) showWhole(whole.current); }, [open]);
  const word = wordOf(step);
  const line = (
    <span className="nt-step-line">
      <span className="nt-step-what">{word ? t(word) : <bdi>{showDirectionControls(step.title)}</bdi>}</span>
      {step.detail && <> · <bdi className="nt-step-detail">{showDirectionControls(step.detail)}</bdi></>}
      {step.failed && <> · <span className="nt-step-failed">{t('novie.steps.failed')}</span></>}
    </span>
  );
  // Nothing is shown of it, so there is nothing to open.
  if (step.output === null) return <li className="nt-step" data-novie-step={step.kind}><span className="nt-step-row">{line}</span></li>;
  return (
    <li ref={whole} className="nt-step" data-novie-step={step.kind}>
      <button type="button" className="nt-step-row" aria-expanded={open} aria-controls={id} onClick={() => setOpen(!open)}><ChevronRight aria-hidden className="size-4" />{line}</button>
      <div id={id} hidden={!open} className="nt-step-out">
        <pre dir="auto">{showDirectionControls(step.output)}</pre>
        {step.more && <p>{t('novie.steps.more')}</p>}
      </div>
    </li>
  );
}
