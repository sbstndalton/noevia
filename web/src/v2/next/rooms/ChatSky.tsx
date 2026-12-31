// Sky-and-dots wrapper for Chat with a model in /next.
// Quiet state shows the living Saturn (never the flat grey half sun). While a model streams,
// real running tool calls drive the scene (look/read/code/weigh), falling back to write.
import { createContext, useState, type ReactNode } from 'react';
import { useHer } from '../../data/novie-mood';
import { useBehindHer } from '../../lib/dots/shown';
import type { SceneName } from '../../lib/dots/pictures';
import type { ToolCallView } from '../../../shared/types';
import { Sky } from '../Sky';
import { SkyRoom } from '../sky-room';
import '../menu/menu.css';

export interface ChatSkyState {
  writing: boolean;
  picture: SceneName | null;
}

export const ChatWritingContext = createContext<(next: ChatSkyState) => void>(() => {});

/** Maps the real active tool call to a dot picture without leaking Diary activity. */
export function chatToolScene(
  calls: readonly ToolCallView[] | undefined,
  streaming: boolean,
  hasReasoning: boolean,
): SceneName | null {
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
  const herState = useHer();
  const her = useBehindHer();
  const [sky, setSky] = useState<ChatSkyState>({ writing: false, picture: null });
  const quietPic: SceneName = her.picture === 'rest' ? 'planet' : her.picture;
  const activePic: SceneName = sky.writing ? (sky.picture ?? 'write') : quietPic;
  // Novie's lock is hers, not Chat's: in a new or quiet model chat Saturn turns like the quiet talk (still only while an approval waits or under reduced motion).
  const activeWorks = sky.writing ? true : (herState.asks ? false : activePic === 'planet' ? true : (!her.between && her.works));
  const activeCalm = sky.writing ? false : !!her.between;
  return (
    <div className="nxm-ground" data-next-chat-ground="" data-chat-sky={activePic}>
      <Sky picture={activePic} works={activeWorks} calm={activeCalm} />
      <ChatWritingContext.Provider value={setSky}>
        <SkyRoom.Provider value>{children}</SkyRoom.Provider>
      </ChatWritingContext.Provider>
    </div>
  );
}
