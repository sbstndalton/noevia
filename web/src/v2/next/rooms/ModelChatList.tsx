// Reusable Chat-with-a-model side-bar list for the /next place side bar (SIDE.md, point 1).
// Reads only data already held by WorkspaceProvider and NavFacts — zero extra fetches, never touches the Diary.
import { useMemo } from 'react';
import { Bot, Cpu, Folder, FolderOpen, MessageSquarePlus, Pin, Sparkles } from 'lucide-react';
import { useWorkspace } from '../../data/workspace';
import { useNavFacts } from '../../shell/nav-facts';
import { surfaceVisible } from '../../lib/unfinished-model';
import { go } from '../../shell/routes';
import { useT } from '../../i18n';
import '../../i18n/common';
import '../../i18n/shell';
import '../../i18n/nextMenu';

export interface ModelChatListProps {
  /** Filter typed into the side bar's per-place search field. */
  query?: string;
  /** Currently open chat id (`#/chat/<id>`). */
  activeChatId?: string;
  /** Optional configured workspace apps to show so no menu line is lost (SIDE-LINES.md). */
  apps?: readonly { id: string; name: string; href: string; onOpen?: () => void }[];
  /** Called after choosing a destination so a phone sheet can close itself. */
  onNavigate?: () => void;
}

const DAY_MS = 86_400_000;

function dayStart(ms: number): number {
  const d = new Date(ms);
  return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
}

export function ModelChatList({ query = '', activeChatId, apps = [], onNavigate }: ModelChatListProps) {
  const t = useT();
  const facts = useNavFacts();
  const { chats, loaded } = useWorkspace();
  const q = query.trim().toLocaleLowerCase(t.locale);

  const { pinned, today, yesterday, earlier } = useMemo(() => {
    const startToday = dayStart(Date.now());
    const startYesterday = startToday - DAY_MS;
    const live = chats
      .filter((c) => !c.archived)
      .filter((c) => !q || (c.title || t('rail.untitledChat')).toLocaleLowerCase(t.locale).includes(q))
      .sort((a, b) => (b.updatedAt || 0) - (a.updatedAt || 0));
    const pinnedList = live.filter((c) => c.pinned);
    const rest = live.filter((c) => !c.pinned);
    return {
      pinned: pinnedList,
      today: rest.filter((c) => (c.updatedAt || 0) >= startToday),
      yesterday: rest.filter((c) => (c.updatedAt || 0) >= startYesterday && (c.updatedAt || 0) < startToday),
      earlier: rest.filter((c) => (c.updatedAt || 0) < startYesterday),
    };
  }, [chats, q, t]);

  const openChat = (id?: string) => {
    if (id) go('chat', id);
    else go('chat');
    onNavigate?.();
  };
  const openPlace = (place: 'projects' | 'spaces' | 'assistants' | 'make' | 'engine') => {
    go(place);
    onNavigate?.();
  };

  const renderGroup = (heading: string, rows: typeof pinned, iconPin = false) => {
    if (!rows.length) return null;
    return (
      <section className="nxr-side-group" aria-label={heading}>
        <p className="nx-cat">{heading}</p>
        {rows.map((c) => (
          <a
            key={c.id}
            href={`#/chat/${encodeURIComponent(c.id)}`}
            className="nx-line"
            aria-current={activeChatId === c.id ? 'page' : undefined}
            data-next-chat-item={c.id}
            onClick={(e) => {
              if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) return;
              e.preventDefault();
              openChat(c.id);
            }}
          >
            {iconPin && <Pin className="nx-icon" aria-hidden />}
            <span>{c.title || t('rail.untitledChat')}</span>
          </a>
        ))}
      </section>
    );
  };

  const hasAnyChat = pinned.length + today.length + yesterday.length + earlier.length > 0;
  const folders = [
    surfaceVisible('projects', facts) && { id: 'projects' as const, label: t('shell.nav.projects'), Icon: Folder },
    surfaceVisible('spaces', facts) && { id: 'spaces' as const, label: t('shell.nav.spaces'), Icon: FolderOpen },
    surfaceVisible('assistants', facts) && { id: 'assistants' as const, label: t('shell.nav.assistants'), Icon: Bot },
    surfaceVisible('make', facts) && { id: 'make' as const, label: t('shell.make.title'), Icon: Sparkles },
  ].filter(Boolean) as { id: 'projects' | 'spaces' | 'assistants' | 'make'; label: string; Icon: typeof Folder }[];

  return (
    <div className="nxr-chat-list" data-next-model-chat-list="">
      <a
        href="#/chat"
        className="nx-line"
        data-next-line="model"
        data-next-chat-new=""
        onClick={(e) => {
          if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) return;
          e.preventDefault();
          openChat();
        }}
      >
        <MessageSquarePlus className="nx-icon" aria-hidden />
        <span>{t('rail.newChat')}</span>
      </a>

      {renderGroup(t('rail.pinned'), pinned, true)}
      {renderGroup(t('nextMenu.chatList.today'), today)}
      {renderGroup(t('nextMenu.chatList.yesterday'), yesterday)}
      {renderGroup(t('nextMenu.chatList.earlier'), earlier)}
      {loaded && !hasAnyChat && (
        <p className="nx-cat">{q ? t('nextMenu.earlier.emptyMatch') : t('nextMenu.earlier.empty')}</p>
      )}

      {folders.length > 0 && (
        <section className="nxr-side-group" aria-label={t('nextMenu.chatList.folders')}>
          <p className="nx-cat">{t('nextMenu.chatList.folders')}</p>
          {folders.map(({ id, label, Icon }) => (
            <a
              key={id}
              href={`#/${id}`}
              className="nx-line"
              data-next-line={id}
              data-next-chat-folder={id}
              onClick={(e) => {
                if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) return;
                e.preventDefault();
                openPlace(id);
              }}
            >
              <Icon className="nx-icon" aria-hidden />
              <span>{label}</span>
            </a>
          ))}
          {apps.map((app) => (
            <a
              key={app.id}
              href={app.href}
              className="nx-line"
              data-next-line={`app:${app.id}`}
              onClick={(e) => {
                if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) return;
                if (app.onOpen) {
                  e.preventDefault();
                  app.onOpen();
                }
                onNavigate?.();
              }}
            >
              <Folder className="nx-icon" aria-hidden />
              <span>{app.name}</span>
            </a>
          ))}
        </section>
      )}

      <a
        href="#/engine"
        className="nx-line"
        data-next-line="models"
        data-next-chat-models=""
        onClick={(e) => {
          if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) return;
          e.preventDefault();
          openPlace('engine');
        }}
      >
        <Cpu className="nx-icon" aria-hidden />
        <span>{t('shell.nav.engine')}</span>
      </a>
    </div>
  );
}
