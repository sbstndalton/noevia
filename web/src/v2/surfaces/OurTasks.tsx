// `#/agents/our-tasks` and `#/agents/our-tasks/<id>` in today's look: the list, or one task, with a head and the way back.
import { useEffect } from 'react';
import { MessageCircle } from 'lucide-react';
import { HerButton } from '../components/HerButton';
import type { NovieTab } from '../data/novie-tab';
import { useT } from '../i18n';
import { goPath } from '../shell/routes';
import { SurfaceLayout } from '../shell/SurfaceLayout';
import { NovieChat, useWhoAsks } from './NovieChat';
import { NovieTask, NovieTasks, openTasks, Unreached, useHers } from './NovieTasks';
import { BehindContext } from './NovieView';
import '../i18n/common';
import '../i18n/novie';

/** It stands in the place of the talk and never over it: nothing of the talk is drawn then, so nothing there counts as seen, and no question of hers can be allowed from here. Locked it
 *  is the talk itself, with its lock. The switch in Settings only shows this page: whether her side has tasks says her door alone. */
export function OurTasks({ id, tab: given }: { id?: string; tab?: NovieTab }) {
  const t = useT(), { tab, her, open, state } = useHers(given), asks = useWhoAsks(her, tab), back = id ? tab.tasks.wayBack(id) : null;
  const { tasks } = tab;
  useEffect(() => tasks.looks(), [tasks]);
  // Her door has said it, or it hasn't said anything yet: only the first is a sentence.
  const none = her.at === 'open' && state.none, soon = her.at === 'open' && !state.on && !none && !state.lost;
  // Never been here, and she can't be reached: said so, and nothing else. An app too old for her door is another thing, and the talk says that.
  const unreached = !state.on && !none && ((her.at === 'unreachable' && her.why !== 'update') || (her.at === 'open' && state.lost));
  if (!none && !soon && !unreached && (!open || !state.on)) return <NovieChat tab={given} />;
  return (
    <SurfaceLayout bare runs calm title={id && !none && !unreached ? '' : t('novie.task.list')} back={id && !none && !unreached ? { label: t('novie.task.list'), onClick: openTasks } : { label: 'Novie', onClick: () => goPath('agents') }}
      actions={back && <HerButton kind="round" icon={<MessageCircle />} label={t('novie.task.back')} data-task-from="" onClick={back} />}>
      <BehindContext.Provider value={asks}>
        {/* A new device that wants to open her: said here, answered only in the talk. Her own question is said by the line above every page (WaitingLine). This page has no "Allow". */}
        <div role="status" className="nk-asks" data-asks={asks === 'device' ? '' : undefined}>{asks === 'device' && <HerButton kind="go" data-novie-behind={asks} onClick={() => goPath('agents')}>{t('novie.new.title')}</HerButton>}</div>
        {unreached ? <section className="nk"><Unreached unloaded={her.at === 'open' && state.unloaded} again={() => tab.open()} /></section> : none ? <p className="nk-off" data-task-off="">{t('novie.task.off')}</p> : soon ? <p role="status" className="nk-off" data-task-soon="">{t('common.loading')}</p> : id ? <NovieTask key={id} id={id} tab={given} /> : <NovieTasks tab={given} />}
      </BehindContext.Provider>
    </SurfaceLayout>
  );
}
