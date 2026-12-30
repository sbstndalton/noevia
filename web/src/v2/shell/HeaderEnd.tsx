import { useContext } from 'react';
import { MessageCircle } from 'lucide-react';
import { HerButton } from '../components/HerButton';
import { NovieSign } from '../components/NovieSign';
import { useEngineStats } from '../data/engine-status';
import { useHer } from '../data/novie-mood';
import { SessionContext } from '../data/session';
import { useT } from '../i18n';
import '../i18n/common';
import '../i18n/shell';
import { MODE_LABEL } from './ModeSwitch';
import { ShellContext } from './shell-context';
import '../look.css';
import './one-nav.css';

/** The last thing in every page's header in the one navigation, always at the same place: Settings, or in Code the way back. Nothing in today's look. */
export function HeaderEnd() {
  const one = useContext(ShellContext)?.one;
  if (!one?.end) return null;
  return one.end === 'back' ? <Back hers={one.back === 'agent'} onPress={one.onEnd} /> : <ToSettings onPress={one.onEnd} />;
}

function Back({ hers, onPress }: { hers: boolean; onPress: () => void }) {
  const t = useT();
  const { mood, wrote } = useHer();
  const says = hers ? [mood && t(mood === 'awake' ? 'rail.hers.awake' : 'rail.hers.asleep'), wrote && t('rail.hers.wrote')].filter(Boolean) : [];
  const label = [`${t('common.back')}: ${t(hers ? 'shell.mode.novie' : MODE_LABEL.classic)}`, ...says].join(', ');
  return <HerButton kind="round" data-one-back="" label={label} icon={hers ? <NovieSign /> : <MessageCircle strokeWidth={1.6} />} onClick={onPress} />;
}

function ToSettings({ onPress }: { onPress: () => void }) {
  const t = useT();
  const user = useContext(SessionContext)?.user;
  const name = user?.displayName || user?.username || '';
  // "All fine" needs no light: the mark is there only while the models' engine is down.
  const down = useEngineStats()?.up === false;
  return (
    <HerButton kind="round" data-one-settings="" label={down ? `${t('common.settings')}, ${t('rail.engineDown')}` : t('common.settings')} onClick={onPress}
      icon={<span className="avatar one-s">{name.slice(0, 1).toUpperCase()}{down && <i className="one-down" data-one-down="" />}</span>} />
  );
}
