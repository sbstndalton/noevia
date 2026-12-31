// Honest "Talk" button for model chat in /next: rendered ONLY when novieHears is enabled and Novie's unlocked door can transcribe.
// Never uses browser speech recognition (sound stays on his own machine via tab.writeDown).
import { useEffect, useMemo, useState, useSyncExternalStore, type RefObject } from 'react';
import { X } from 'lucide-react';
import { Hearing, putIn, type HearWhy } from '../../data/hearing';
import { novieTabOf, type NovieTab } from '../../data/novie-tab';
import { useFeature } from '../../data/features';
import { useSession } from '../../data/session';
import { useNovieHome } from '../../shell/novie-home';
import { useT } from '../../i18n';
import '../../i18n/common';
import '../../i18n/novie';
import '../../i18n/nextChat';

const LONGEST_S = 120;
const clock = (s: number) => `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
const HEAR_WHY = {
  refused: 'novie.hear.refused', not_ready: 'novie.hear.notReady', reload: 'novie.hear.reload', none: 'novie.hear.none', in_use: 'novie.hear.inUse', cannot: 'novie.hear.cannot', nothing: 'novie.hear.nothing', too_long: 'novie.hear.tooLong',
  busy: 'novie.hear.busy', no_room: 'novie.hear.noRoom', away: 'novie.hear.away', broken: 'novie.hear.broken',
} as const satisfies Record<HearWhy, string>;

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
  const { at, seconds, why } = useSyncExternalStore(hearing.subscribe, hearing.snapshot, hearing.snapshot);

  useEffect(() => {
    const hidden = () => { if (document.visibilityState === 'hidden') hearing.hidden(); };
    const gone = () => hearing.cancel();
    const esc = (e: KeyboardEvent) => { if (e.key === 'Escape' && hearing.snapshot().at !== 'off') { e.preventDefault(); hearing.cancel(); } };
    document.addEventListener('visibilitychange', hidden);
    document.addEventListener('keydown', esc);
    window.addEventListener('pagehide', gone);
    return () => {
      document.removeEventListener('visibilitychange', hidden);
      document.removeEventListener('keydown', esc);
      window.removeEventListener('pagehide', gone);
      hearing.cancel();
    };
  }, [hearing]);

  const listening = at === 'listening';
  const busyStarting = at === 'asking' || at === 'writing';
  const doing = at === 'off' ? '' : t(listening ? 'novie.hear.listening' : at === 'asking' ? 'novie.hear.asking' : 'novie.hear.writing');
  return (
    <span className="nxr-talk-wrap" data-next-chat-hears={at}>
      {(why || doing) && (
        <span className="nxr-talk-status">
          {why && <span role="alert" className="nxr-talk-why" data-next-chat-hear-why={why}>{t(HEAR_WHY[why])}</span>}
          {why === 'reload' && (
            <button type="button" className="chip-btn nxr-talk-reload" onClick={() => window.location.reload()}>
              {t('novie.hear.reloadNow')}
            </button>
          )}
          {doing && (
            <span className="nxr-talk-doing" role="status">
              <span>{doing}</span>
              {listening && <span role="timer" aria-live="off">{t('novie.hear.time', { time: clock(seconds), max: clock(LONGEST_S) })}</span>}
              <button
                type="button"
                className="chip-btn nxr-talk-cancel"
                data-next-chat-hear-cancel=""
                onClick={() => hearing.cancel()}
              >
                <X aria-hidden className="size-3.5" /> {t('common.cancel')}
              </button>
            </span>
          )}
        </span>
      )}
      <button
        type="button"
        className="chip-btn nxr-talk"
        data-next-chat-talk={at}
        aria-pressed={listening}
        // disabled blocks only STARTING; he can always switch the microphone off while listening.
        disabled={listening ? false : (disabled || busyStarting)}
        onClick={() => (listening ? void hearing.finish() : void hearing.start())}
      >
        {t(listening ? 'nextChat.talkEnd' : 'nextChat.talk')}
      </button>
    </span>
  );
}
