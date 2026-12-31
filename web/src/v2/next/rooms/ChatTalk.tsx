// Honest "Talk" button for model chat in /next: rendered ONLY when novieHears is enabled and Novie's unlocked door can transcribe.
// Never uses browser speech recognition (sound stays on his own machine via tab.writeDown).
import { useEffect, useMemo, useState, useSyncExternalStore, type RefObject } from 'react';
import { Hearing, putIn } from '../../data/hearing';
import { novieTabOf, type NovieTab } from '../../data/novie-tab';
import { useFeature } from '../../data/features';
import { useSession } from '../../data/session';
import { useNovieHome } from '../../shell/novie-home';
import { useT } from '../../i18n';
import '../../i18n/nextChat';

export interface NextChatTalkProps {
  getText: () => string;
  setText: (text: string) => void;
  textareaRef: RefObject<HTMLTextAreaElement | null>;
  disabled?: boolean;
}

export function NextChatTalk(props: NextChatTalkProps) {
  const { user } = useSession();
  const novieOn = useNovieHome().on;
  const hears = useFeature('novieHears').on;
  if (!novieOn || !hears || !user?.id) return null;
  return <DoorTalk userId={user.id} {...props} />;
}

function DoorTalk({ userId, getText, setText, textareaRef, disabled }: NextChatTalkProps & { userId: string }) {
  const tab = useMemo(() => novieTabOf(userId), [userId]);
  const state = useSyncExternalStore(tab.subscribe, tab.snapshot, tab.snapshot);
  if (state.at !== 'open') return null;
  return <ActiveTalk tab={tab} getText={getText} setText={setText} textareaRef={textareaRef} disabled={disabled} />;
}

function ActiveTalk({ tab, getText, setText, textareaRef, disabled }: NextChatTalkProps & { tab: NovieTab }) {
  const t = useT();
  const [callbacks] = useState(() => ({ getText, setText, textareaRef }));
  callbacks.getText = getText;
  callbacks.setText = setText;
  callbacks.textareaRef = textareaRef;

  const [hearing] = useState(() => new Hearing(
    (sound, signal) => tab.writeDown(sound, signal),
    (heard) => {
      if (tab.snapshot().at !== 'open') return;
      const cur = callbacks.getText();
      const el = callbacks.textareaRef.current;
      const own = el && el.value === cur && (document.activeElement === el || el.selectionEnd > 0);
      const { text, end } = putIn(cur, own ? el.selectionStart : cur.length, own ? el.selectionEnd : cur.length, heard);
      callbacks.setText(text);
      if (el && window.matchMedia?.('(pointer: fine)').matches) {
        requestAnimationFrame(() => { el.focus(); el.setSelectionRange(end, end); });
      }
    },
  ));
  const { at } = useSyncExternalStore(hearing.subscribe, hearing.snapshot, hearing.snapshot);

  useEffect(() => {
    const hidden = () => { if (document.visibilityState === 'hidden') hearing.hidden(); };
    const gone = () => hearing.cancel();
    document.addEventListener('visibilitychange', hidden);
    window.addEventListener('pagehide', gone);
    return () => {
      document.removeEventListener('visibilitychange', hidden);
      window.removeEventListener('pagehide', gone);
      hearing.cancel();
    };
  }, [hearing]);

  const listening = at === 'listening';
  return (
    <button
      type="button"
      className="chip-btn nxr-talk"
      data-next-chat-talk={at}
      aria-pressed={listening}
      disabled={disabled || at === 'asking' || at === 'writing'}
      onClick={() => (listening ? void hearing.finish() : void hearing.start())}
    >
      {t(listening ? 'nextChat.talkEnd' : 'nextChat.talk')}
    </button>
  );
}
