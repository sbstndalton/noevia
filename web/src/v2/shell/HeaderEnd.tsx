import { useContext } from 'react';
import { MessageCircle } from 'lucide-react';
import { NovieSays, NovieSign } from '../components/NovieSign';
import { useEngineStats } from '../data/engine-status';
import { SessionContext } from '../data/session';
import { useT } from '../i18n';
import '../i18n/common';
import '../i18n/shell';
import { MODE_LABEL } from './ModeSwitch';
import { ShellContext } from './shell-context';
import './one-nav.css';

/** The last thing in every page's header in the one navigation, always at the same place: Settings, or in Code the way back. Nothing in today's look. */
export function HeaderEnd() {
  const one = useContext(ShellContext)?.one;
  if (!one?.end) return null;
  return one.end === 'back' ? <Back hers={one.back === 'agent'} onPress={one.onEnd} /> : <ToSettings onPress={one.onEnd} />;
}

function Back({ hers, onPress }: { hers: boolean; onPress: () => void }) {
  const t = useT();
  const name = t(hers ? 'shell.mode.novie' : MODE_LABEL.classic);
  return (
    <button type="button" className="one-back" data-one-back="" onClick={onPress}>
      <span className="sr-only">{t('common.back')}: </span>
      {hers ? <NovieSign /> : <MessageCircle className="i" strokeWidth={1.6} aria-hidden />}
      <span>{name}</span>
      {hers && <NovieSays />}
    </button>
  );
}

function ToSettings({ onPress }: { onPress: () => void }) {
  const t = useT();
  const user = useContext(SessionContext)?.user;
  const name = user?.displayName || user?.username || '';
  // "All fine" needs no light: the mark is there only while the models' engine is down.
  const down = useEngineStats()?.up === false;
  return (
    <button type="button" className="one-end" data-one-settings="" aria-label={down ? `${t('common.settings')}, ${t('rail.engineDown')}` : t('common.settings')} onClick={onPress}>
      <span aria-hidden className="one-s">{name.slice(0, 1).toUpperCase()}{down && <i className="one-down" data-one-down="" />}</span>
    </button>
  );
}
