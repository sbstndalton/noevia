import { useCallback, useEffect, useState, type ReactNode } from 'react';
import {
  AlertDialog, AlertDialogAction, AlertDialogCancel, AlertDialogContent, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader, AlertDialogTitle,
} from '../components/ui/alert-dialog';
import { buttonVariants } from '../components/ui/button';
import { useAgentsAvailable } from '../data/agents-availability';
import { AGENTS_CHANGED, announceAgentsChanged, fetchAgentsSettings, putAgentsSettings, stopAllAgents, type AgentsSettings } from '../data/agents-api';
import { useT } from '../i18n';
import { formatList } from '../i18n/format';
import { useHer } from '../data/novie-mood';
import { useNovieHome } from './novie-home';
import '../i18n/common';
import '../i18n/shell';

export interface AgentStop {
  /** False while unread, and when the agents API answers 404 (off, or this account is not allowed): then nothing is shown. */
  shown: boolean;
  paused: boolean;
  busy: boolean;
  /** The last result, for a polite status line. */
  note: { tone: 'ok' | 'error'; text: string } | null;
  askStop: () => void;
  resume: () => void;
  /** The confirmation; render it once next to the control. */
  dialog: ReactNode;
  /** What the two controls are called. */
  names: { stop: string; resume: string };
}

/** Beside Novie what this stops is called tasks. It says exactly what it stops: her answer too, but only while the app knows of one; locked, it can't know. */
const WORDS = {
  agents: { stop: 'rail.agent.stop', resume: 'rail.agent.resume', title: 'rail.agent.stopTitle', body: 'rail.agent.stopBody', stopped: 'rail.agent.stopped', resumed: 'rail.agent.resumed' },
  answering: { stop: 'rail.hers.stopAll', resume: 'rail.hers.resume', title: 'rail.hers.stopAllTitle', body: 'rail.hers.stopAllBody', stopped: 'rail.hers.stopped', resumed: 'rail.hers.resumed' },
  asleep: { stop: 'rail.hers.stopAll', resume: 'rail.hers.resume', title: 'rail.hers.stopAllTitle', body: 'rail.hers.stopAsleepBody', stopped: 'rail.hers.stopped', resumed: 'rail.hers.resumed' },
  idle: { stop: 'rail.hers.stop', resume: 'rail.hers.resume', title: 'rail.hers.stopTitle', body: 'rail.hers.stopBody', stopped: 'rail.hers.stopped', resumed: 'rail.hers.resumed' },
  everything: { stop: 'rail.hers.stopEverything', resume: 'rail.hers.resume', title: 'rail.hers.stopEverythingTitle', body: 'rail.hers.stopEverythingBody', stopped: 'rail.hers.stopped', resumed: 'rail.hers.resumed' },
  locked: { stop: 'rail.hers.stop', resume: 'rail.hers.resume', title: 'rail.hers.stopTitle', body: 'rail.hers.stopLockedBody', stopped: 'rail.hers.stopped', resumed: 'rail.hers.resumed' },
} as const;
const PLACES = {
  t3: 'rail.hers.at.t3', phone: 'rail.hers.at.phone', terminal: 'rail.hers.at.terminal', tab: 'rail.hers.at.tab', beat: 'rail.hers.at.beat', elsewhere: 'rail.hers.at.elsewhere',
  job: 'rail.hers.at.job', helper: 'rail.hers.at.helper', program: 'rail.hers.at.program', night: 'rail.hers.at.night',
} as const;
/** Only an empty list means that everything has stopped. A place without a name here counts as something nobody knows. */
function whatGoesOn(left: string[], t: ReturnType<typeof useT>): string {
  if (!left.length) return t('rail.hers.allStopped');
  const named = [...new Set(left)].flatMap((p) => (p in PLACES ? [t(PLACES[p as keyof typeof PLACES])] : []));
  return [named.length > 0 && t('rail.hers.goesOn', { list: formatList(named) }), left.some((p) => !(p in PLACES)) && t('rail.hers.notKnown')].filter(Boolean).join(' ');
}

/**
 * The global agent Stop, kept outside the customizable Agents layout (redesign 1G slice 07): Stop all cancels every running run of this
 * person and pauses agents (POST /api/agents/stop, confirmed first); Resume lifts the pause (PUT /api/agents/settings). Reads the settings
 * once, on window focus, and when any control announces a change; no polling.
 */
export function useAgentStop(): AgentStop {
  const t = useT();
  const her = useHer();
  const home = useNovieHome().on;
  const words = WORDS[!home ? 'agents' : her.stopAll ? 'everything' : her.at === 'open' && her.running ? (her.asleepOver ? 'asleep' : 'answering') : her.at === 'open' ? 'idle' : 'locked'];
  // Nothing is requested until the availability probe says the agents API answers for this account (no request that can only be a 404).
  const available = useAgentsAvailable();
  const [settings, setSettings] = useState<AgentsSettings | null>(null);
  const [busy, setBusy] = useState(false);
  const [confirm, setConfirm] = useState(false);
  const [note, setNote] = useState<AgentStop['note']>(null);
  const load = useCallback(async () => {
    try { setSettings(await fetchAgentsSettings()); } catch { /* keep what was read last */ }
  }, []);
  useEffect(() => {
    if (!available) { setSettings(null); return; }
    void load();
    const on = () => void load();
    window.addEventListener(AGENTS_CHANGED, on);
    window.addEventListener('focus', on);
    return () => { window.removeEventListener(AGENTS_CHANGED, on); window.removeEventListener('focus', on); };
  }, [available, load]);

  const stop = async () => {
    setBusy(true); setNote(null);
    try {
      if (words === WORDS.everything && her.stopAll) {
        // The old tasks only where there are any to stop.
        const [she, tasks] = await Promise.all([her.stopAll().catch(() => 'lost'), settings ? stopAllAgents().catch(() => null) : { cancelled: 0 }]);
        if (tasks && settings) announceAgentsChanged('shell');
        const said = typeof she === 'string' ? t('rail.hers.everythingFailed') : whatGoesOn(she.left, t);
        setNote({ tone: typeof she === 'string' || !tasks ? 'error' : 'ok', text: [said, tasks ? tasks.cancelled > 0 && t.plural('rail.hers.tasksEnded', tasks.cancelled) : t('rail.hers.tasksNot')].filter(Boolean).join(' ') });
        return;
      }
      const hers = words === WORDS.answering || words === WORDS.asleep;
      // Side by side: neither waits for the other, and each says for itself whether it worked.
      const [she, tasks] = await Promise.all([hers && her.stop ? her.stop().catch(() => false) : true, stopAllAgents().catch(() => null)]);
      if (tasks) announceAgentsChanged('shell');
      if (she === 'waits' && tasks) setNote({ tone: 'error', text: `${t.plural(words.stopped, tasks.cancelled)} ${t('rail.hers.longWaits')}` });
      else if (she && tasks) setNote({ tone: 'ok', text: t.plural(words.stopped, tasks.cancelled) });
      else if (tasks) setNote({ tone: 'error', text: t.plural('rail.hers.notStopped', tasks.cancelled) });
      else setNote({ tone: 'error', text: t(hers && she ? 'rail.hers.onlyHers' : 'rail.agent.failed') });
    } catch { setNote({ tone: 'error', text: t('rail.agent.failed') }); } finally { setBusy(false); }
  };
  const resume = async () => {
    setBusy(true); setNote(null);
    try {
      setSettings(await putAgentsSettings({ paused: false }));
      setNote({ tone: 'ok', text: t(words.resumed) });
      announceAgentsChanged('shell');
    } catch { setNote({ tone: 'error', text: t('rail.agent.failed') }); } finally { setBusy(false); }
  };

  const dialog = (
    <AlertDialog open={confirm} onOpenChange={setConfirm}>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>{t(words.title)}</AlertDialogTitle>
          <AlertDialogDescription>{t(words.body)}{words === WORDS.everything && her.long && ` ${t('rail.hers.longGoes')}`}</AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel>{t('common.cancel')}</AlertDialogCancel>
          <AlertDialogAction className={buttonVariants({ variant: 'destructive' })} onClick={() => { setConfirm(false); void stop(); }}>{t('rail.agent.stopConfirm')}</AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
  return { shown: settings !== null || words === WORDS.everything, paused: settings?.paused === true, busy, note, askStop: () => setConfirm(true), resume: () => void resume(), dialog, names: { stop: t(words.stop), resume: t(words.resume) } };
}
