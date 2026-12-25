import { useEffect, useRef, useState } from 'react';
import { ArrowUp } from 'lucide-react';
import type { CodeState } from '../../shared/code/api';
import { composerKeyAction, useAccountPreferences } from '../../shared/user-preferences';
import { Question } from '../components/Question';
import { Textarea } from '../components/ui/textarea';
import type { CodeForm } from '../data/code-form';
import type { FolderYes } from '../data/code-yes';
import { codePaused } from '../lib/code-tab-model';
import { openSettingsPage } from '../shell/settings-nav';
import '../i18n/common';
import '../i18n/folders';
import '../i18n/projects';
import { showDirectionControls } from '../../shared/visible-controls';
import { useT } from '../i18n';
import { AssistantChoice, MayChoice, type Listed } from './CodeChoices';

/** Why no task starts, in one sentence, and the way to the switch. */
export function PausedNotice() {
  const t = useT();
  return <p role="status" data-code-paused="" className="code-box-note">{codePaused()} <button type="button" onClick={() => openSettingsPage('Service tokens')}>{t('projects.code.pausedOpen')}</button></p>;
}

/** Whether an assistant outside his machines may read one of his own folders, with its name. */
export function AssistantAsks({ yes, asked, busy, onDecline, onAllow }: { yes: Pick<FolderYes, 'busy' | 'problem'>; asked: { assistant: string; name: string }; busy: boolean; onDecline: () => void; onAllow: () => void }) {
  const t = useT();
  const named = asked.name ? showDirectionControls(asked.name) : '';
  return (
    <>
      {yes.problem && <p role="alert" className="code-problem">{yes.problem}</p>}
      <Question id={asked.assistant} title={named ? t('folders.mayRead', { service: named }) : t('folders.mayReadUnnamed')} detail={named ? t('folders.goesOut', { service: named }) : t('folders.goesOutUnnamed')} busy={yes.busy || busy}
        decline={{ label: t('projects.approval.decline'), onAnswer: onDecline }} approve={{ label: t('folders.allow'), onAnswer: onAllow }} />
    </>
  );
}

/** The message box: what to do, what it may do, Send. While a task works it can be written in, not sent. Over it stands only what is wrong. `folder`: the word for the folder,
 *  where the page does not already say it in its middle. */
export function CodeBox({ state, form: f, busy, placeholder, note, folder, listed, onNoFolder, onWriting }: {
  state: CodeState; form: CodeForm; busy: string; placeholder: string; folder?: React.ReactNode; listed?: Listed;
  /** A quiet line over the text: another task is at work. */
  note?: React.ReactNode;
  /** Send was meant, and no folder is chosen yet. */
  onNoFolder: () => void; onWriting: (writing: boolean) => void;
}) {
  const t = useT();
  const { sendKey } = useAccountPreferences();
  const [inBox, setInBox] = useState(false);
  const { asked } = f.yes;
  // Before he writes, or once he presses Start; never in the middle of writing.
  const asks = !!asked && (f.yes.wanted || (!f.yes.declined && !f.text.trim() && !inBox));
  const place = useRef<HTMLDivElement>(null);
  const had = useRef(false);
  // The box and the question take each other's place: the focus that was in one goes to the other. Words that are there stay there.
  // A box that is gone tells nobody that he left it.
  useEffect(() => { if (asks) { setInBox(false); onWriting(false); } if (had.current) place.current?.querySelector<HTMLElement>(asks ? '[data-question]' : 'textarea')?.focus({ preventScroll: true }); had.current = false; }, [asks]); // eslint-disable-line react-hooks/exhaustive-deps -- only when the two change places
  const hold = () => { had.current = !!place.current?.contains(document.activeElement); };
  const send = () => { hold(); if (f.needsFolder) onNoFolder(); else void f.start(); };
  return (
    <>
      {f.paused && <PausedNotice />}
      {f.noRepositories && <p role="status" className="code-box-note">{t('projects.code.noRepos')}</p>}
      {f.noHarnesses && (
        <p id="code-no-harness-note" role="status" data-code-no-harness="" className="code-box-note">{t('projects.code.noHarness')}{' '}
          <a href="#/settings/agent-providers" onClick={(e) => { e.preventDefault(); openSettingsPage('agent-providers'); }}>{t('projects.code.pausedOpen')}</a></p>
      )}
      {!state.sandboxed && <p className="code-box-note" data-warn="">{t('projects.code.noSandbox')}</p>}
      <p role="status" className="sr-only">{asks ? t('common.approvalNeeded') : ''}</p>
      <div ref={place} className="contents">
      {asks && asked ? (
        <AssistantAsks yes={f.yes} asked={asked} busy={!!busy} onDecline={() => { hold(); f.yes.decline(); }} onAllow={() => { hold(); void f.allow(); }} />
      ) : <form className="composer forced-outline" data-code-box="" onSubmit={(e) => { e.preventDefault(); send(); }}>
        {note}
        <Textarea value={f.text} maxLength={8000} rows={1} disabled={f.noRepositories || busy === 'start'} onFocus={() => { setInBox(true); onWriting(true); }} onBlur={() => { setInBox(false); onWriting(false); }} onChange={(e) => f.setText(e.target.value)}
          onKeyDown={(e) => { if (composerKeyAction({ key: e.key, shiftKey: e.shiftKey, metaKey: e.metaKey, ctrlKey: e.ctrlKey, isComposing: e.nativeEvent.isComposing }, sendKey) === 'send') { e.preventDefault(); send(); } }}
          aria-label={t('projects.code.whatAria')} placeholder={placeholder} />
        <div className="comp-row">
          {folder}
          <MayChoice state={state} form={f} listed={listed} />
          <AssistantChoice state={state} form={f} />
          <span className="sp" />
          <button type="submit" className="send" aria-label={busy === 'start' ? t('projects.code.starting') : t('projects.code.startTask')} title={t('projects.code.startTask')} aria-describedby={f.noHarnesses ? 'code-no-harness-note' : undefined} disabled={!f.ready && !f.needsFolder}><ArrowUp className="i" aria-hidden /></button>
        </div>
      </form>}
      </div>
    </>
  );
}
