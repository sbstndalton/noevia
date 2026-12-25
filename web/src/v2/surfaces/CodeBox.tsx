import { ArrowUp } from 'lucide-react';
import type { CodeState } from '../../shared/code/api';
import { composerKeyAction, useAccountPreferences } from '../../shared/user-preferences';
import { Button } from '../components/ui/button';
import { Textarea } from '../components/ui/textarea';
import type { CodeForm } from '../data/code-form';
import { codePaused } from '../lib/code-tab-model';
import { openSettingsPage } from '../shell/settings-nav';
import '../i18n/common';
import '../i18n/projects';
import { useT } from '../i18n';
import { AssistantChoice, MayChoice } from './CodeChoices';

/** Why no task starts, in one sentence, and the way to the switch. */
export function PausedNotice() {
  const t = useT();
  return <p role="status" data-code-paused="" className="code-box-note">{codePaused()} <button type="button" onClick={() => openSettingsPage('Service tokens')}>{t('projects.code.pausedOpen')}</button></p>;
}

/** The message box: what to do, what it may do, Send. While a task works it can be written in, not sent. Over it stands only what is wrong. `folder`: the word for the folder,
 *  where the page does not already say it in its middle. */
export function CodeBox({ state, form: f, busy, placeholder, note, folder, during, onNoFolder, onWriting }: {
  state: CodeState; form: CodeForm; busy: string; placeholder: string; folder?: React.ReactNode;
  /** A quiet line over the text: another task is at work. */
  note?: React.ReactNode;
  /** The task is at work and messages can wait: Send is "Queue" then, and "Send now" where it can take one in the middle. */
  during?: { now: boolean; busy: boolean; onSend: (how: 'add' | 'now') => void };
  /** Send was meant, and no folder is chosen yet. */
  onNoFolder: () => void; onWriting: (writing: boolean) => void;
}) {
  const t = useT();
  const { sendKey } = useAccountPreferences();
  const send = () => { if (during) { if (f.written && !during.busy) during.onSend('add'); return; } if (f.needsFolder) onNoFolder(); else void f.start(); };
  return (
    <>
      {f.paused && <PausedNotice />}
      {f.noRepositories && <p role="status" className="code-box-note">{t('projects.code.noRepos')}</p>}
      {f.noHarnesses && (
        <p id="code-no-harness-note" role="status" data-code-no-harness="" className="code-box-note">{t('projects.code.noHarness')}{' '}
          <a href="#/settings/agent-providers" onClick={(e) => { e.preventDefault(); openSettingsPage('agent-providers'); }}>{t('projects.code.pausedOpen')}</a></p>
      )}
      {!state.sandboxed && <p className="code-box-note" data-warn="">{t('projects.code.noSandbox')}</p>}
      <form className="composer forced-outline" data-code-box="" onSubmit={(e) => { e.preventDefault(); send(); }}>
        {note}
        <Textarea value={f.text} maxLength={8000} rows={1} disabled={f.noRepositories || busy === 'start'} onFocus={() => onWriting(true)} onBlur={() => onWriting(false)} onChange={(e) => f.setText(e.target.value)}
          onKeyDown={(e) => { if (during?.now && e.key === 'Enter' && e.altKey && !e.shiftKey && !e.nativeEvent.isComposing) { e.preventDefault(); if (!e.repeat && f.written && !during.busy) during.onSend('now'); return; } if (composerKeyAction({ key: e.key, shiftKey: e.shiftKey, metaKey: e.metaKey, ctrlKey: e.ctrlKey, isComposing: e.nativeEvent.isComposing }, sendKey) === 'send') { e.preventDefault(); send(); } }}
          aria-label={t('projects.code.whatAria')} placeholder={placeholder} />
        <div className="comp-row">
          {folder}
          <MayChoice state={state} form={f} />
          <AssistantChoice state={state} form={f} />
          <span className="sp" />
          {during ? (
            <div className="code-during">
              {during.now && <Button type="button" variant="ghost" size="sm" data-send-now="" className="pointer-coarse:min-h-touch" title={t('projects.code.queue.nowHint')} disabled={!f.written || during.busy} onClick={() => during.onSend('now')}>{t('projects.code.queue.now')}</Button>}
              <Button type="submit" variant="brand" size="sm" data-queue-it="" className="pointer-coarse:min-h-touch" title={t('projects.code.queue.addHint')} disabled={!f.written || during.busy}>{t('projects.code.queue.add')}</Button>
            </div>
          ) : <button type="submit" className="send" aria-label={busy === 'start' ? t('projects.code.starting') : t('projects.code.startTask')} title={t('projects.code.startTask')} aria-describedby={f.noHarnesses ? 'code-no-harness-note' : undefined} disabled={!f.ready && !f.needsFolder}><ArrowUp className="i" aria-hidden /></button>}
        </div>
      </form>
    </>
  );
}
