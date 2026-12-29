// What she did in an answer that is over: one quiet line under it. A press asks her door for the steps, a press on a step opens the short piece of what the tool
// said (server: rs/bins/noevia-server/src/novie_tab/past.rs). Nothing is asked before that, and nothing is kept: with the talk it is gone.
//
// EVERY string of a step is foreign and only ever text: no Markdown, no link, no picture, and signs that turn the line are shown as what they are.
import { useEffect, useId, useRef, useState } from 'react';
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
const wordOf = (kind: string) => (Object.hasOwn(WORDS, kind) ? WORDS[kind as keyof typeof WORDS] : null);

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
    if (!open) { reading(); if (got === null || got === 'lost') void ask(); }
    setOpen(!open);
  };
  const steps = typeof got === 'object' ? got : null;
  return (
    <div className="nt-steps" data-novie-steps={open ? 'open' : 'shut'}>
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
  const [open, setOpen] = useState(false);
  const word = wordOf(step.kind);
  const line = (
    <span className="nt-step-line">
      <span className="nt-step-what">{word ? t(word) : <bdi>{showDirectionControls(step.title)}</bdi>}</span>
      {step.detail && <> <bdi className="nt-step-detail">{showDirectionControls(step.detail)}</bdi></>}
      {step.failed && <> <span className="nt-step-failed">{t('novie.steps.failed')}</span></>}
    </span>
  );
  // Nothing is shown of it, so there is nothing to open.
  if (step.output === null) return <li className="nt-step" data-novie-step={step.kind}><span className="nt-step-row">{line}</span></li>;
  return (
    <li className="nt-step" data-novie-step={step.kind}>
      <button type="button" className="nt-step-row" aria-expanded={open} aria-controls={id} onClick={() => setOpen(!open)}><ChevronRight aria-hidden className="size-4" />{line}</button>
      <div id={id} hidden={!open} className="nt-step-out">
        <pre dir="auto">{showDirectionControls(step.output)}</pre>
        {step.more && <p>{t('novie.steps.more')}</p>}
      </div>
    </li>
  );
}
