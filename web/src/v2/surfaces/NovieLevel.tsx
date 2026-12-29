// How much she thinks, at her message box: one small word for what is set. A press opens the thinking slider of the model menu with the levels her door names.
import { useEffect, useState, useSyncExternalStore } from 'react';
import { X } from 'lucide-react';
import { ModelMenu } from '../components/ModelMenu';
import { StepSlider } from '../components/StepSlider';
import type { NovieLevel, LevelState } from '../data/novie-level';
import { BehindLine } from './NovieView';
import { useT } from '../i18n';
import '../i18n/common';
import '../i18n/novie';
import './novie-level.css';

const WORD = { off: 'novie.think.off', minimal: 'novie.think.minimal', low: 'novie.think.low', medium: 'novie.think.medium', high: 'novie.think.high', xhigh: 'novie.think.xhigh', max: 'novie.think.max' } as const;
type T = ReturnType<typeof useT>;
/** A level this page has no word for keeps the name her door gave it. */
const nameOf = (id: string, t: T): string => (Object.hasOwn(WORD, id) ? t(WORD[id as keyof typeof WORD]) : id);

export function LevelButton({ level, answering }: { level: NovieLevel; /** She is giving an answer now: that one keeps its level. */ answering: boolean }) {
  const t = useT();
  const state = useSyncExternalStore(level.subscribe, level.snapshot, level.snapshot), { set } = state;
  if (!set) return null;
  const now = nameOf(set.now, t), label = t('novie.think.now', { level: now });
  // Nothing to choose: a plain word.
  if (set.list.length < 2 || !set.list.includes(set.now)) return <span className="nt-level nt-level-word" data-novie-level={set.now}><span className="sr-only">{label}</span><span aria-hidden>{now}</span></span>;
  return (
    <span className="nt-level" data-novie-level={set.now} >
      <ModelMenu short label={label} level={now} title={t('novie.think.title')} hint={holdsOf(state, answering, t)}>
        {(isMobile, done) => <Levels level={level} state={state} answering={answering} isMobile={isMobile} done={done} />}
      </ModelMenu>
    </span>
  );
}

/** From when it counts, and what it costs: said before he chooses. */
const holdsOf = ({ set }: LevelState, answering: boolean, t: T): string =>
  [answering && t('novie.think.running'), t(set?.holds === 'everywhere' ? 'novie.think.everywhere' : 'novie.think.next'), set?.rereads && t('novie.think.rereads')].filter(Boolean).join(' ');

function Levels({ level, state, answering, isMobile, done }: { level: NovieLevel; state: LevelState; answering: boolean; isMobile: boolean; done: () => void }) {
  const t = useT();
  /** Under his finger. It is not set before her door says so. */
  const [over, setOver] = useState<string | null>(null);
  // Which levels there are can have changed without a choice of his: with another model of hers.
  useEffect(() => { level.read(); void level.look(); }, [level]);
  const { set, busy, why } = state;
  if (!set) return null;
  return (
    <div data-novie-levels="" className="nt-levels">
      <div className="nt-levels-head">
        <span>{t('novie.think.title')}</span>
        <span data-novie-levels-now="" className="nt-levels-now">{busy ? t('novie.think.going') : nameOf(over ?? set.now, t)}</span>
        {isMobile && <button type="button" aria-label={t('common.close')} onClick={done} className="model-picker-close"><X aria-hidden className="size-4" /></button>}
      </div>
      <BehindLine close={done} />
      <StepSlider title={t('novie.think.title')} steps={set.list.map((id) => ({ id, name: nameOf(id, t) }))} now={set.now} busy={busy} onStep={(id) => level.choose(id)} onOver={setOver} />
      <p className="nt-levels-note">{holdsOf(state, answering, t)}</p>
      <p role="status" className="nt-levels-note" data-novie-level-why={why ?? undefined}>{why ? t(why === 'refused' ? 'novie.think.refused' : 'novie.think.unknown') : ''}</p>
    </div>
  );
}
