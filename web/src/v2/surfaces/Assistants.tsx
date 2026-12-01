import { memo, useCallback, useEffect, useMemo, useState } from 'react';
import { MessageCircle, Plus, Settings as SettingsIcon } from 'lucide-react';
import { Button } from '../components/ui/button';
import { Card } from '../components/ui/card';
import { Composer } from '../components/Composer';
import { Column, SurfaceLayout } from '../shell/SurfaceLayout';
import { go, goPath, useHashParts } from '../shell/routes';
import { useSpaceList } from '../data/spaces-data';
import { shortAge, useWorkspace } from '../data/workspace';
import { queueProjectChat } from '../data/new-chat';
import { uid } from '../data/use-chat';
import { listSpecialists, readSpecialist, type Specialist, type SpecialistList } from '../../shared/specialists-api';
import { statusOf, validId } from '../lib/spaces-model';
import { assistantLoadFailed, statusLine } from '../lib/assistants-model';
import { useT } from '../i18n';
import '../i18n/spaces';
import '../i18n/common';
import { BackLink, Notice } from './space-parts';
import { AssistantForm, type AssistantRecord } from './AssistantForm';
import { AssistantMark } from './AssistantMark';

// Assistants (H2): named assistants with their own instructions, tools and default Space, each with a conversation. Routes: #/assistants (the list) and
// #/assistants/<id> (one assistant: its settings, a box to message it, its chats and the Spaces it may write to). The server keeps the assistant's own
// conversation and a backing project; a chat started here is filed in that project, so it opens as an ordinary chat that carries the assistant's instructions.

export function AssistantsSurface() {
  const t = useT();
  const [id] = useHashParts();
  return (
    <SurfaceLayout title={t('spaces.asst.title')}>
      <Column width="page" className="flex min-w-0 flex-col gap-6 py-10">
        {id ? (validId(id) ? <AssistantPage key={id} id={id} /> : <Missing />) : <AssistantList />}
      </Column>
    </SurfaceLayout>
  );
}

function Missing() {
  const t = useT();
  return <><BackLink label={t('spaces.asst.all')} onClick={() => goPath('assistants')} /><Notice title={t('spaces.asst.missingTitle')} action={<Button variant="brand" onClick={() => goPath('assistants')}>{t('spaces.asst.all')}</Button>}>{t('spaces.missingBody')}</Notice></>;
}

// ── The list ──────────────────────────────────────────────────────────────────────────────────

function AssistantList() {
  const t = useT();
  const [list, setList] = useState<SpecialistList | null>(null);
  const [state, setState] = useState<'loading' | 'failed' | 'ready'>('loading');
  const [attempt, setAttempt] = useState(0);
  const [creating, setCreating] = useState(false);
  const spaces = useSpaceList();
  useEffect(() => {
    const c = new AbortController();
    listSpecialists(c.signal).then((l) => { setList(l); setState('ready'); }).catch(() => { if (!c.signal.aborted) setState((s) => (s === 'ready' ? s : 'failed')); });
    return () => c.abort();
  }, [attempt]);
  const items = list?.specialists ?? [];
  const open = useCallback((id: string) => goPath('assistants', id), []);
  const newButton = <Button variant="brand" onClick={() => setCreating(true)}><Plus /> {t('spaces.asst.new')}</Button>;
  return (
    <>
      <div className="flex flex-col gap-1">
        <h1 className="font-display text-display">{t('spaces.asst.title')}</h1>
        <p className="text-base text-fg-muted">{t('spaces.asst.intro')}</p>
      </div>
      {state === 'ready' && items.length > 0 && <div className="flex">{newButton}</div>}
      {state === 'loading' && <p role="status" className="text-sm text-fg-subtle">{t('spaces.asst.loading')}</p>}
      {state === 'failed' && <Notice alert title={assistantLoadFailed()} action={<Button variant="outline" onClick={() => { setState('loading'); setAttempt((n) => n + 1); }}>{t('common.tryAgain')}</Button>}>{t('spaces.asst.loadFailedBody')}</Notice>}
      {state === 'ready' && items.length === 0 && <Notice title={t('spaces.asst.noneTitle')} action={newButton}>{t('spaces.asst.noneBody')}</Notice>}
      {state === 'ready' && items.length > 0 && (
        <ul aria-label={t('spaces.asst.listAria')} className="grid min-w-0 gap-3 sm:grid-cols-2 lg:grid-cols-3">
          {items.map((c) => <AssistantCard key={c.id} assistant={c} spaces={spaces.list?.spaces ?? null} onOpen={open} />)}
        </ul>
      )}
      {creating && <AssistantForm mode={{ kind: 'create' }} spaces={spaces.list?.spaces ?? null} onClose={() => setCreating(false)} onSaved={(r) => { setAttempt((n) => n + 1); open(r.specialist.id); }} />}
    </>
  );
}

const AssistantCard = memo(function AssistantCard({ assistant: c, spaces, onOpen }: { assistant: Specialist; spaces: { id: string; name: string }[] | null; onOpen: (id: string) => void }) {
  const t = useT();
  return (
    <li className="min-w-0">
      <Card className="h-full gap-2">
        <div className="flex min-w-0 items-center gap-3">
          <AssistantMark assistant={c} />
          <button type="button" aria-label={t('spaces.open', { name: c.name })} onClick={() => onOpen(c.id)} className="min-w-0 flex-1 truncate text-left text-base font-medium text-fg outline-none hover:underline focus-visible:ring-2 focus-visible:ring-ring">{c.name}</button>
        </div>
        <p className="text-xs text-fg-subtle">{statusLine(c, spaces)}</p>
      </Card>
    </li>
  );
});

// ── One assistant ──────────────────────────────────────────────────────────────────────────────

function AssistantPage({ id }: { id: string }) {
  const t = useT();
  const [record, setRecord] = useState<AssistantRecord | null>(null);
  const [problem, setProblem] = useState<'missing' | 'failed' | null>(null);
  const [attempt, setAttempt] = useState(0);
  const [editing, setEditing] = useState(false);
  const spaces = useSpaceList();
  const { projects } = useWorkspace();
  useEffect(() => {
    const c = new AbortController();
    setProblem(null);
    readSpecialist(id, c.signal).then(setRecord).catch((e: unknown) => { if (!c.signal.aborted) setProblem(statusOf(e) === 404 ? 'missing' : 'failed'); });
    return () => c.abort();
  }, [id, attempt]);

  const c = record?.specialist ?? null;
  const project = useMemo(() => (c?.projectId ? projects.find((p) => p.id === c.projectId) ?? null : null), [c?.projectId, projects]);
  const chats = useMemo(() => [...(project?.chats ?? [])].sort((a, b) => (b.updatedAt || 0) - (a.updatedAt || 0)).slice(0, 12), [project]);
  const grants = useMemo(() => (c ? c.spaces.map((sid) => ({ id: sid, name: spaces.list?.spaces.find((s) => s.id === sid)?.name })) : []), [c, spaces.list]);

  if (problem === 'missing') return <Missing />;
  if (problem === 'failed') return <><BackLink label={t('spaces.asst.all')} onClick={() => goPath('assistants')} /><Notice alert title={assistantLoadFailed()} action={<Button variant="outline" onClick={() => setAttempt((n) => n + 1)}>{t('common.tryAgain')}</Button>}>{t('spaces.asst.pageFailedBody')}</Notice></>;
  if (!c || !record) return <p role="status" className="py-6 text-sm text-fg-subtle">{t('spaces.asst.loadingOne')}</p>;

  const projectId = c.projectId;
  return (
    <>
      <BackLink label={t('spaces.asst.all')} onClick={() => goPath('assistants')} />
      <header className="flex min-w-0 flex-wrap items-center gap-3">
        <AssistantMark assistant={c} large />
        <div className="min-w-0 flex-1">
          <h1 className="break-words font-display text-display">{c.name}</h1>
          <p className="text-sm text-fg-muted">{statusLine(c, spaces.list?.spaces ?? null)}</p>
        </div>
        <Button variant="outline" aria-label={t('spaces.asst.settingsFor', { name: c.name })} onClick={() => setEditing(true)}><SettingsIcon /> {t('common.settings')}</Button>
      </header>
      <p className="line-clamp-4 break-words text-sm text-fg-muted">{c.brief || t('spaces.asst.noBrief')}</p>

      <section aria-label={t('spaces.asst.message', { name: c.name })} className="flex min-w-0 flex-col gap-2">
        <h2 className="text-sm font-medium text-fg">{t('spaces.asst.message', { name: c.name })}</h2>
        {projectId ? (
          <>
            <Composer placeholder={t('spaces.asst.ask', { name: c.name })} project={project} onSend={(text) => { const chatId = uid(); queueProjectChat({ chatId, projectId, text }); go('chat', chatId); }} />
            {c.chatId && <div><Button variant="outline" size="sm" onClick={() => go('chat', c.chatId!)}><MessageCircle /> {t('spaces.asst.openOngoing')}</Button></div>}
          </>
        ) : <Notice title={t('spaces.asst.notReadyTitle')}>{t('spaces.asst.notReadyBody')}</Notice>}
      </section>

      {chats.length > 0 && (
        <section aria-label={t('spaces.asst.chatsWith', { name: c.name })} className="flex min-w-0 flex-col gap-2">
          <h2 className="text-sm font-medium text-fg">{t('spaces.asst.chatsWith', { name: c.name })}</h2>
          <ul className="flex min-w-0 flex-col gap-1">
            {chats.map((chat) => (
              <li key={chat.id} className="min-w-0">
                <button type="button" onClick={() => go('chat', chat.id)} className="flex w-full min-w-0 items-center gap-2 rounded-md px-2 py-2 text-left text-sm text-fg outline-none hover:bg-hover focus-visible:ring-2 focus-visible:ring-ring">
                  <span className="min-w-0 flex-1 truncate">{chat.title || t('spaces.asst.untitledChat')}</span>
                  <span className="shrink-0 text-xs text-fg-subtle">{shortAge(chat.updatedAt)}</span>
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}

      {grants.length > 0 && (
        <section aria-label={t('spaces.asst.mayWrite')} className="flex min-w-0 flex-col gap-2">
          <h2 className="text-sm font-medium text-fg">{t('spaces.asst.mayWrite')}</h2>
          <ul className="flex min-w-0 flex-wrap gap-2">
            {grants.map((g) => (
              <li key={g.id} className="min-w-0 max-w-full">
                {g.name ? <Button variant="outline" size="sm" className="max-w-full" onClick={() => goPath('spaces', g.id)}><span className="truncate">{g.name}</span></Button> : <span className="text-sm text-fg-subtle">{t('spaces.asst.spaceGone')}</span>}
              </li>
            ))}
          </ul>
        </section>
      )}

      {editing && <AssistantForm mode={{ kind: 'edit', record }} spaces={spaces.list?.spaces ?? null} onClose={() => setEditing(false)} onSaved={setRecord} onDeleted={() => goPath('assistants')} />}
    </>
  );
}
