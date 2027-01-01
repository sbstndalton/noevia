// Sky-and-dots wrapper for Chat with a model in /next.
// Quiet state shows the living Saturn (never the flat grey half sun). While a model streams,
// real running tool calls drive the scene (look/read/code/weigh), falling back to write.
// While any tool approval is pending, the sky stands still (asks=true, works=false).
import { createContext, useState, type ReactNode } from 'react';
import { useHer } from '../../data/novie-mood';
import { useBehindHer } from '../../lib/dots/shown';
import { useT } from '../../i18n';
import '../../i18n/nextChat';
import { SurfaceLayout } from '../../shell/SurfaceLayout';
import { useSurface } from '../../shell/routes';
import { useSurfaceOccluded } from '../../shell/surface-occluded';
import type { ToolCallView } from '../../../shared/types';
import { useT3BridgeStatus } from '../menu/code/t3-bridge';
import { Sky, type SkyPicture } from '../Sky';
import { SkyRoom } from '../sky-room';
import { T3ChatHost, T3ChatStatusCard } from './T3ChatHost';
import '../menu/menu.css';
import './model-chat.css';

type ChatScene = Exclude<SkyPicture, 'moon' | 'last'>;

export interface ChatSkyState {
  writing: boolean;
  picture: ChatScene | null;
  asks: string | null;
}

/** Real state & interactive model picker shown on the second line of Chat's header in /next (never Novie's state). */
export interface ChatHeaderState {
  node: ReactNode;
}

export const ChatWritingContext = createContext<(next: ChatSkyState) => void>(() => {});
export const ChatHeaderContext = createContext<ChatHeaderState | null>(null);
export const ChatSetHeaderContext = createContext<(next: ChatHeaderState | null) => void>(() => {});

/** Maps the real active tool call to a dot picture without leaking Diary activity.
 *  Returns null when idle or when any call waits for approval (status === 'pending'). */
export function chatToolScene(
  calls: readonly ToolCallView[] | undefined,
  streaming: boolean,
  hasReasoning: boolean,
): ChatScene | null {
  if (calls?.some((c) => c.status === 'pending')) return null;
  if (!streaming) return null;
  if (calls?.length) {
    for (let i = calls.length - 1; i >= 0; i -= 1) {
      const c = calls[i];
      if (c.status && c.status !== 'running') continue;
      const name = (c.name || '').toLowerCase();
      // Never leak Diary activity through the sky picture.
      if (name.includes('diary')) return 'write';
      if (/(search|browse|fetch|web|http|look|screen|image|vision|url)/.test(name)) return 'look';
      if (/(read|file|list|glob|grep|memory|recall|space_page_read|doc)/.test(name)) return 'read';
      if (/(shell|bash|exec|run|code|python|node|git|terminal|edit|patch|write_file|create|save)/.test(name)) return 'code';
      if (/(plan|think|reason|ask|route|weigh)/.test(name)) return 'weigh';
    }
  }
  return hasReasoning ? 'weigh' : 'write';
}

export function NextChatGround({ children }: { children: ReactNode }) {
  const t = useT();
  const occluded = useSurfaceOccluded();
  const surface = useSurface();
  const isChatRoute = surface === 'chat';
  const [t3, retryT3] = useT3BridgeStatus('chat', isChatRoute && !occluded);
  const [useClassic, setUseClassic] = useState(false);
  const herState = useHer();
  const her = useBehindHer();
  const [sky, setSky] = useState<ChatSkyState>({ writing: false, picture: null, asks: null });
  const [header, setHeader] = useState<ChatHeaderState | null>(null);

  if (isChatRoute && !occluded && !useClassic && t3.status === 'ready') {
    return (
      <div className="nxm-ground" data-next-chat-ground="" data-t3-chat-active="ready">
        <SurfaceLayout bare title={t('nextChat.t3.title')} ownHeading>
          <T3ChatHost
            basePath={t3.basePath}
            frameOrigin={t3.origin}
            handoverPath={t3.handoverPath}
            onUseClassic={() => setUseClassic(true)}
            onRetry={retryT3}
          />
        </SurfaceLayout>
      </div>
    );
  }

  if (isChatRoute && !occluded && !useClassic && (t3.status === 'not-ready' || t3.status === 'error')) {
    return (
      <div className="nxm-ground" data-next-chat-ground="" data-t3-chat-active={t3.status}>
        <SurfaceLayout title={t('nextChat.t3.title')} ownHeading>
          <T3ChatStatusCard
            state={t3.status}
            code={t3.status === 'error' ? t3.code : undefined}
            onRetry={retryT3}
            onUseClassic={() => setUseClassic(true)}
          />
        </SurfaceLayout>
      </div>
    );
  }

  const showUnifiedBanner = isChatRoute && !occluded && useClassic && t3.status === 'ready';

  const quietPic: ChatScene = her.picture === 'rest' ? 'planet' : her.picture;
  const asking = Boolean(sky.asks);
  const activePic: ChatScene = asking ? quietPic : sky.writing ? (sky.picture ?? 'write') : quietPic;
  // Novie's lock is hers, not Chat's: in a quiet model chat Saturn turns (still only while an approval waits — Chat's or Novie's — or under reduced motion).
  const activeWorks = asking || herState.asks ? false : sky.writing ? true : activePic === 'planet' ? true : (!her.between && her.works);
  const activeCalm = asking || herState.asks ? false : sky.writing ? false : !!her.between;
  return (
    <div
      className="nxm-ground"
      data-next-chat-ground=""
      data-chat-sky={activePic}
      data-chat-asks={asking ? 'open' : undefined}
      data-chat-works={activeWorks ? 'true' : undefined}
    >
      <Sky picture={activePic} works={activeWorks} calm={activeCalm} asks={asking} />
      {showUnifiedBanner && (
        <div className="nx-t3-chat-banner" data-t3-chat-banner="">
          <span className="nx-t3-chat-banner-note">{t('nextChat.t3.fallbackBanner')}</span>
          <button
            type="button"
            className="nx-t3-chat-act"
            data-t3-chat-use-unified=""
            onClick={() => setUseClassic(false)}
          >
            {t('nextChat.t3.useUnifiedBtn')}
          </button>
        </div>
      )}
      <ChatWritingContext.Provider value={setSky}>
        <ChatSetHeaderContext.Provider value={setHeader}>
          <ChatHeaderContext.Provider value={header}>
            <SkyRoom.Provider value>{children}</SkyRoom.Provider>
          </ChatHeaderContext.Provider>
        </ChatSetHeaderContext.Provider>
      </ChatWritingContext.Provider>
    </div>
  );
}
