// `#/agents/our-tasks` and `#/agents/our-tasks/<id>` in today's look: the list, or one task, with a head and the way back.
import { MessageCircle } from 'lucide-react';
import { HerButton } from '../components/HerButton';
import type { NovieTab } from '../data/novie-tab';
import { useT } from '../i18n';
import { goPath } from '../shell/routes';
import { SurfaceLayout } from '../shell/SurfaceLayout';
import { NovieChat, useWhoAsks } from './NovieChat';
import { NovieTask, NovieTasks, openTasks, useHers } from './NovieTasks';
import { BehindContext } from './NovieView';
import '../i18n/novie';

/** It stands in the place of the talk and never over it: nothing of the talk is drawn then, so nothing there counts as seen, and no question of hers can be allowed from here. Locked, or out
 *  of reach from the start, it is the talk itself, with its lock. The switch in Settings only shows this page: whether her side has tasks says her door alone. */
export function OurTasks({ id, tab: given }: { id?: string; tab?: NovieTab }) {
  const t = useT(), { tab, her, open, state } = useHers(given), asks = useWhoAsks(her, tab), back = id ? tab.tasks.wayBack(id) : null;
  const none = her.at === 'open' && !state.on;
  if (!none && (!open || !state.on)) return <NovieChat tab={given} />;
  return (
    <SurfaceLayout bare runs calm title={id && !none ? '' : t('novie.task.list')} back={id && !none ? { label: t('novie.task.list'), onClick: openTasks } : { label: 'Novie', onClick: () => goPath('agents') }}
      actions={back && <HerButton kind="round" icon={<MessageCircle />} label={t('novie.task.back')} data-task-from="" onClick={back} />}>
      <BehindContext.Provider value={asks}>
        {/* Said here, answered only in the talk: this page has no "Allow". */}
        <div role="status" className="nk-asks" data-asks={asks ? '' : undefined}>{asks && <HerButton kind="go" data-novie-behind={asks} onClick={() => goPath('agents')}>{t(asks === 'question' ? 'novie.newQuestion' : 'novie.new.title')}</HerButton>}</div>
        {none ? <p className="nk-off" data-task-off="">{t('novie.task.off')}</p> : id ? <NovieTask key={id} id={id} tab={given} /> : <NovieTasks tab={given} />}
      </BehindContext.Provider>
    </SurfaceLayout>
  );
}
