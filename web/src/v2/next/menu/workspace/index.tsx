// Workspace pages in the next front end: today's components wrapped whole with no controls removed and no old addresses broken.
import type { ReactNode } from 'react';
import type { AgentTask } from '../../../data/agents-types';
import { useT } from '../../../i18n';
import '../../../i18n/nextMenu';
import '../menu.css';
import { Later, lazyNamed } from '../../../shell/lazy';
import { TasksTab } from '../../../surfaces/Agents';

const ProjectsSurface = lazyNamed(() => import('../../../surfaces/Projects'), 'ProjectsSurface');
const SpacesSurface = lazyNamed(() => import('../../../surfaces/Spaces'), 'SpacesSurface');
const AssistantsSurface = lazyNamed(() => import('../../../surfaces/Assistants'), 'AssistantsSurface');
const ChatSurface = lazyNamed(() => import('../../../surfaces/Chat'), 'ChatSurface');
const MakeSurface = lazyNamed(() => import('../../../surfaces/Make'), 'MakeSurface');
const EngineSurface = lazyNamed(() => import('../../../surfaces/Engine'), 'EngineSurface');
const AiSurface = lazyNamed(() => import('../../../surfaces/Ai'), 'AiSurface');
const WaitingSurface = lazyNamed(() => import('../../../surfaces/Waiting'), 'WaitingSurface');

export type WorkspacePageId = 'projects' | 'spaces' | 'assistants' | 'chat' | 'make' | 'models' | 'ai' | 'waiting' | 'earlier-tasks';

function Frame({ id, children }: { id: WorkspacePageId; children: ReactNode }) {
  return (
    <div className="flex min-h-0 flex-1 flex-col" data-nx-workspace={id}>
      <Later>{children}</Later>
    </div>
  );
}

/** `#/projects`, `#/projects/<id>` — today's ProjectsSurface whole. */
export function NextProjectsPage() {
  return <Frame id="projects"><ProjectsSurface /></Frame>;
}

/** `#/spaces`, `#/spaces/<space>/<page>` — today's SpacesSurface whole. */
export function NextSpacesPage() {
  return <Frame id="spaces"><SpacesSurface /></Frame>;
}

/** `#/assistants`, `#/assistants/<id>` — today's AssistantsSurface whole. */
export function NextAssistantsPage() {
  return <Frame id="assistants"><AssistantsSurface /></Frame>;
}

/** `#/chat`, `#/chat/<id>` — today's Chat with a model (distinct from Novie at `#/agents`). */
export function NextModelChatPage() {
  return <Frame id="chat"><ChatSurface /></Frame>;
}

/** `#/make` — today's MakeSurface whole. */
export function NextMakePage() {
  return <Frame id="make"><MakeSurface /></Frame>;
}

/** `#/engine` and its parts — today's EngineSurface whole. */
export function NextModelsPage({ defaultTab }: { defaultTab?: string } = {}) {
  return <Frame id="models"><EngineSurface defaultTab={defaultTab} /></Frame>;
}

/** `#/ai/...` — today's AiSurface whole. */
export function NextAiPage({ sub }: { sub?: string } = {}) {
  return <Frame id="ai"><AiSurface sub={sub} /></Frame>;
}

/** `#/waiting` — today's WaitingSurface whole. */
export function NextWaitingPage() {
  return <Frame id="waiting"><WaitingSurface /></Frame>;
}

/** `#/agents/tasks` — earlier tasks from before Novie, using today's TasksTab whole. */
export function NextEarlierTasksPage(props: {
  onOpen?: (id: string) => void;
  live?: boolean;
  liveRuns?: AgentTask[];
  onCancelRun?: (id: string) => Promise<void>;
  onArchiveRun?: (id: string, archived?: boolean) => Promise<void>;
}) {
  const t = useT();
  return (
    <div className="flex min-h-0 flex-1 flex-col" data-nx-workspace="earlier-tasks">
      <div className="nx-page">
        <h1 className="nx-title">{t('nextMenu.workspace.earlierTasks')}</h1>
        <TasksTab old {...props} />
      </div>
    </div>
  );
}

/** Dispatches any workspace page id to its wrapped component. */
export function NextWorkspacePage({ page, defaultTab, sub }: { page: WorkspacePageId; defaultTab?: string; sub?: string }) {
  switch (page) {
    case 'projects': return <NextProjectsPage />;
    case 'spaces': return <NextSpacesPage />;
    case 'assistants': return <NextAssistantsPage />;
    case 'chat': return <NextModelChatPage />;
    case 'make': return <NextMakePage />;
    case 'models': return <NextModelsPage defaultTab={defaultTab} />;
    case 'ai': return <NextAiPage sub={sub} />;
    case 'waiting': return <NextWaitingPage />;
    case 'earlier-tasks': return <NextEarlierTasksPage />;
  }
}
