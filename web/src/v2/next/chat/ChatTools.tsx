// Under the message box while Novie answers: when she gets what he writes, and Stop (UI-MAP, "Chat"). What each does is today's (data/novie-tab.ts); nothing here answers a question of hers.
import { useState } from 'react';
import { Square } from 'lucide-react';
import type { NovieState, NovieTab } from '../../data/novie-tab';
import { useT } from '../../i18n';
import '../../i18n/common';
import '../../i18n/nextChat';
import './chat.css';

/** `now`: she reads it after the step she is at. `after`: when she is done. */
export type When = 'now' | 'after';

/** Why what he writes can't reach her now, if it can't. */
export function notNow(state: NovieState, long: boolean): 'files' | 'long' | 'other' | null {
  const { live, files, steers } = state;
  return files.length ? 'files' : long ? 'long' : !steers || !live?.run || live.stopping || live.asleepUntil ? 'other' : null;
}

export function ChatTools({ state, tab, when, choose, long }: { state: NovieState; tab: NovieTab; when: When; choose: (when: When) => void; long: boolean }) {
  const t = useT(), { live } = state;
  if (!live || live.lost) return null;
  const why = notNow(state, long), is: When = why ? 'after' : when;
  return (
    <div className="nxc-tools" data-next-tools="">
      <div role="group" aria-label={t('nextChat.how')}>
        <button type="button" className="nx-chip" data-novie-when="now" aria-pressed={is === 'now'} disabled={!!why} aria-describedby={why ? 'nxc-not-now' : undefined} onClick={() => choose('now')}>{t('nextChat.tell')}</button>
        <button type="button" className="nx-chip" data-novie-when="after" aria-pressed={is === 'after'} onClick={() => choose('after')}>{t('nextChat.after')}</button>
      </div>
      <button type="button" className="nx-chip" data-novie-stop="" disabled={!live.run || live.stopping} onClick={() => void tab.stop()}><Square aria-hidden className="nxc-sign" /><span>{t(live.stopping ? 'nextChat.stopping' : 'nextChat.stop')}</span></button>
      {/* "Too long" has its own sentence above the box. */}
      {why && why !== 'long' && <p id="nxc-not-now">{t(why === 'files' ? 'nextChat.nowFiles' : 'nextChat.nowNot')}</p>}
    </div>
  );
}

/** What a Stop does and whether it can: that of the talk, or a task's own. */
export interface Stops { off: boolean; under: boolean; go: () => void; /** Why the last press came to nothing, where only the question has room to say it. */ why?: string | null }
export const stopOf = ({ live }: NovieState, tab: NovieTab): Stops | null => (live && !live.lost ? { off: !live.run || !!live.stopping, under: !!live.stopping, go: () => void tab.stop() } : null);
/** Stop as a sign, in the row with the answers: in the talk while the box waits (`alone`, `low`), in a task always. It is never out of reach, and it answers nothing. */
export function StopSign({ stop }: { stop: Stops | null }) {
  const t = useT();
  return stop && <button type="button" className="nx-chip nxc-stop" data-novie-stop="sign" aria-label={t(stop.under ? 'nextChat.stopping' : 'nextChat.stop')} disabled={stop.off} onClick={stop.go}><Square aria-hidden className="nxc-sign" /></button>;
}

/** At the end of the box: "Talk" and Send, in words. Where talking isn't switched on it says so when he presses. While she answers the microphone is off, as on today's page. */
export function ChatBoxEnd({ hearing, answering, ready }: { hearing: { may: boolean; at: string; start: () => void; finish: () => void }; answering: boolean; ready: boolean }) {
  const t = useT(), [told, setTold] = useState(false), listens = hearing.at === 'listening';
  return (
    <div className="nt-acts nxc-end">
      {!answering && (
        <button type="button" className="nx-chip" data-novie-speak={hearing.at} aria-pressed={listens} disabled={hearing.at === 'asking' || hearing.at === 'writing'}
          onClick={() => (!hearing.may ? setTold(true) : listens ? hearing.finish() : hearing.start())}>{t(listens ? 'nextChat.talkEnd' : 'nextChat.talk')}</button>
      )}
      <button type="submit" className="nx-chip nx-chip-main" data-novie-send={answering ? 'later' : ''} disabled={!ready}>{t('common.send')}</button>
      {told && !hearing.may && <p role="status" className="nxc-told">{t('nextChat.talkNot')}</p>}
    </div>
  );
}
