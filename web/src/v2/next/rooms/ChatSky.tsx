// Sky-and-dots wrapper for Chat with a model in /next (matches Novie's talk ground and turns into the writing dots while an answer streams).
import { createContext, useState, type ReactNode } from 'react';
import { useBehindHer } from '../../lib/dots/shown';
import { Sky } from '../Sky';
import { SkyRoom } from '../sky-room';
import '../menu/menu.css';

export const ChatWritingContext = createContext<(writing: boolean) => void>(() => {});

export function NextChatGround({ children }: { children: ReactNode }) {
  const her = useBehindHer();
  const [writing, setWriting] = useState(false);
  return (
    <div className="nxm-ground" data-next-chat-ground="">
      <Sky
        picture={writing ? 'write' : her.picture}
        works={writing || (!her.between && her.works)}
        calm={!writing && !!her.between}
      />
      <ChatWritingContext.Provider value={setWriting}>
        <SkyRoom.Provider value>{children}</SkyRoom.Provider>
      </ChatWritingContext.Provider>
    </div>
  );
}
