import { useRef, type RefObject } from 'react';
import { Button } from '../../components/ui/button';
import { Textarea } from '../../components/ui/textarea';
import { composerKeyAction, useAccountPreferences } from '../../../shared/user-preferences';
import { sendHint } from '../../i18n/hints';
import { useTallBox } from '../../lib/tall-box';
import { useT } from '../../i18n';
import '../../i18n/chat';
import '../../i18n/common';
import '../../i18n/nextDiary';
import './diary-next.css';

const isApple = (): boolean => typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);

/** Where he writes in the new front: the same panel as Chat's, one row until his words need more, with Send in words. What happens to the words is the talk's (data/diary-talk.ts):
 *  `onSend` says whether it took them, and only then the box is empty. They go as he typed them, sign by sign. */
export function DiaryBox({ placeholder, draft, textareaRef, onSend, streaming, onStop }: {
  placeholder: string; draft: { text: string; setText: (text: string) => void; clear: () => void }; textareaRef: RefObject<HTMLTextAreaElement | null>;
  onSend: (words: string) => boolean; streaming: boolean; onStop: () => void;
}) {
  const t = useT(), { sendKey } = useAccountPreferences(), form = useRef<HTMLFormElement>(null), { text } = draft;
  // Taken a moment ago, and the box is not drawn empty yet: a second press must not send it again.
  const taken = useRef<string | null>(null);
  if (taken.current !== text) taken.current = null;
  const send = () => {
    if (!text.trim() || taken.current === text || !onSend(text)) return;
    taken.current = text;
    draft.clear();
  };
  useTallBox(form, textareaRef, text, streaming);
  return (
    <div className="nx-box nd-box" data-sky-floor="" data-sky-glass="thick">
      <form ref={form} className="composer forced-outline" onSubmit={(e) => { e.preventDefault(); send(); }}>
        <Textarea ref={textareaRef} rows={1} autoComplete="off" value={text} placeholder={placeholder} aria-label={t('chat.composer.message')} title={sendHint(t, sendKey, isApple())} onChange={(e) => draft.setText(e.target.value)}
          onKeyDown={(e) => {
            if (composerKeyAction({ key: e.key, shiftKey: e.shiftKey, metaKey: e.metaKey, ctrlKey: e.ctrlKey, isComposing: e.nativeEvent.isComposing }, sendKey) !== 'send') return;
            e.preventDefault();
            send();
          }} />
        <div className="comp-row">
          {streaming && <Button type="button" className="nx-chip" data-control="stop" aria-label={t('chat.composer.stop')} onClick={onStop}>{t('nextDiary.stop')}</Button>}
          {(!streaming || !!text.trim()) && <Button type="submit" className="nx-chip nx-chip-main" data-control="send" disabled={!text.trim()}>{t('common.send')}</Button>}
        </div>
      </form>
    </div>
  );
}
