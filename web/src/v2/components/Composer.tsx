import { useCallback, useRef, useState, type ReactNode, type RefObject } from 'react';
import { ArrowUp, CornerDownRight, Square, ListPlus, Paperclip, Plus, Wrench } from 'lucide-react';
import { NextChatTalk } from '../next/rooms/ChatTalk';
import { useChatTools } from '../data/chat-tools';
import { useIsMobile } from '../lib/use-mobile';
import { useLoopAdapter, useLoopDepth } from '../data/loop-depth';
import { activeModelName } from '../lib/active-model';
import { LoopDepthSwitch } from './LoopDepthSwitch';
import { cn } from '../lib/utils';
import { Button } from './ui/button';
import { Drawer, DrawerContent, DrawerDescription, DrawerTitle, DrawerTrigger } from './ui/drawer';
import { Popover, PopoverContent, PopoverTrigger } from './ui/popover';
import { Textarea } from './ui/textarea';
import { ToolsSheet } from './ToolsSheet';
import { ModelPicker, type ChatModelProp } from './ModelPicker';
import type { Project } from '../../shared/types';
import { composerKeyAction, useAccountPreferences } from '../../shared/user-preferences';
import '../i18n/common';
import '../i18n/chat';
import '../i18n/nextChat';
import { useT } from '../i18n';
import { sendHint, steerHint } from '../i18n/hints';
import { UploadList } from './UploadList';
import { Later, lazyNamed } from '../shell/lazy';
const ProjectUploadStrip = lazyNamed(() => import('../surfaces/ProjectFiles'), 'ProjectUploadStrip');
import { ComposerChips } from './AttachmentChips';
import type { ChatAttachments } from '../data/chat-attachments';
import { attachWhere, clipboardFiles, pastedName, pictureCapNote } from '../lib/chat-attach';
import { useDraft } from '../data/chat-draft';
import { SkillPinSelect } from './SkillPin';
import type { SkillPinOption } from '../../shared/skill-pin-options';

interface Props {
  placeholder?: string;
  /** False: the message was not taken, and it stays in the box. */
  onSend?: (text: string, turn?: { files: string[]; turnImageIds: string[] }) => void | boolean;
  /** A chat's files and pictures: the attach button, paste, chips and progress. Without it (project page, Agents) nothing is attached here. */
  attachments?: ChatAttachments;
  /** G5: a strip fused to the composer's top edge (Agents: choose project). */
  topBar?: ReactNode;
  /** Extra chips on the left of the footer (Agents: approval chip). */
  chips?: ReactNode;
  /** Inline content above the text box (Agents: first-message harness chooser). */
  inline?: ReactNode;
  showModel?: boolean;
  /** L38 PR 7b: the Tools button for the chat this composer sends to (its id and project, or null for home). Without it no button shows (Personas have no chat id of their own here). */
  toolsChat?: { chatId: string; home: string | null };
  /** While a reply streams, Send becomes Stop (legacy ChatView parity). */
  streaming?: boolean;
  onStop?: () => void;
  /** Sending goes on while a reply streams (the Diary: what he sends then is read next). Stop stays beside it. */
  sendWhileStreaming?: boolean;
  /** Something else (a compaction) is working on the chat: sending waits. */
  busy?: boolean;
  /** The open chat's project: the model picker saves to it (free chats follow the routing default). */
  project?: Project | null;
  /** #223: a free chat's own model choice (the `perChatModel` feature is on). Without it a free chat follows the routing default and its list is read-only. */
  chatModel?: ChatModelProp;
  /** C28: pin one skill to the next message (a project chat with reviewed skills). Without options nothing shows. */
  skillPin?: { options: SkillPinOption[]; value: string; onChange: (value: string) => void };
  /** C23: where the half-typed message is kept (a chat's id). Without it nothing is kept. */
  draftKey?: string;
  /** The words in the box when somebody else keeps them (the Diary: in this tab only, never in Chat's drafts). */
  draft?: { text: string; setText: (text: string) => void; clear: () => void };
  /** The message goes on exactly as typed, spaces and blank lines around it too. */
  exact?: boolean;
  /** Optional ref to focus the message textarea programmatically (e.g., after clearing the queue strip). */
  textareaRef?: RefObject<HTMLTextAreaElement | null>;
  /** Optional content rendered directly above the composer card (such as the queued-messages strip). */
  aboveBox?: ReactNode;
  /** Queue the drafted message for after the active reply (feature-flagged). Return false to keep draft text. */
  onQueue?: (text: string) => Promise<boolean> | boolean;
  /** Stop the active reply and send this instead (feature-flagged). Return false to keep draft text. */
  onSteer?: (text: string) => Promise<boolean> | boolean;
  /** Disables queue/steer submits while a queue mutation is already in flight. */
  steerQueueBusy?: boolean;
  /** Optional hook run right before onStop (e.g., pausing queued auto-drain). */
  onBeforeStop?: () => void;
  /** /next concept look in Chat with a model: single row (+ with menu for attach/tools, words, Talk when hearing works, Send). */
  nextChat?: boolean;
  /** Hide the model picker inside Composer (when shown in the /next Chat header second line instead). */
  hideModel?: boolean;
  className?: string;
}

/** C2 composer: 14px box, chip row underneath, quiet model text, G4 round send. No stub voice button (NEON §2 cut list). */
export function Composer({ placeholder, onSend, topBar, aboveBox, chips, inline, showModel = true, hideModel = false, toolsChat, streaming = false, onStop, sendWhileStreaming = false, busy = false, project = null, chatModel, attachments, draftKey, draft, exact = false, textareaRef, skillPin, onQueue, onSteer, steerQueueBusy = false, onBeforeStop, nextChat = false, className }: Props) {
  const t = useT();
  const ownRef = useRef<HTMLTextAreaElement>(null);
  const boxRef = textareaRef ?? ownRef;
  const own = useDraft(draft ? undefined : draftKey);
  const { text, setText, clear: clearText } = draft ?? own;
  const { sendKey } = useAccountPreferences();
  const fileInput = useRef<HTMLInputElement>(null);
  // The project's own upload comes in a part that is fetched later (ProjectUploadStrip). The file field stands here, so that a press opens the picker within the press itself
  // (Safari opens none afterwards), and what he chooses before that part is there waits for it, for the project it was meant for.
  const picked = useRef(new Map<string, File[]>());
  const [picks, setPicks] = useState(0);
  const pick = (files: File[]) => { if (!project || !files.length) return; picked.current.set(project.id, [...(picked.current.get(project.id) ?? []), ...files]); setPicks((n) => n + 1); };
  const takePicked = useCallback((id: string): File[] => { const files = picked.current.get(id) ?? []; picked.current.delete(id); return files; }, []);
  // Chats with a queue or steer submit on its way, by draft key: this composer stays mounted when another chat opens.
  const submittingRef = useRef(new Set<string>());
  const textRef = useRef(text);
  textRef.current = text;
  const draftKeyRef = useRef(draftKey);
  draftKeyRef.current = draftKey;

  const isApple = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(
    (navigator as Navigator & { userAgentData?: { platform?: string } }).userAgentData?.platform
    || navigator.platform
    || navigator.userAgent,
  );
  const hasStagedAttachments = (attachments?.items.length ?? 0) > 0;
  const showSteerQueueActions = streaming && Boolean(onQueue || onSteer);

  // Taken a moment ago, and the box is not drawn empty yet: a second press must not send it again.
  const takenRef = useRef<string | null>(null);
  if (takenRef.current !== text) takenRef.current = null;

  const send = () => {
    const message = text.trim();
    if (takenRef.current === text) return;
    // web#369: a steer stops the reply before it sends, so the box looks idle meanwhile. A second Enter or click must not send it again.
    if (!message || (streaming && !sendWhileStreaming) || busy || attachments?.busy || steerQueueBusy || submittingRef.current.has(draftKey ?? '')) return;
    const turn = attachments?.take();
    if (onSend?.(exact ? text : message, turn) === false) return; // not taken: the words stay in the box
    takenRef.current = text;
    clearText();
  };

  const submitDuringStream = async (action: ((msg: string) => Promise<boolean> | boolean) | undefined) => {
    const submittedText = text;
    const submittedKey = draftKey;
    const message = submittedText.trim();
    const flight = submittedKey ?? '';
    if (!action || !message || busy || hasStagedAttachments || attachments?.busy || steerQueueBusy || submittingRef.current.has(flight)) return;
    submittingRef.current.add(flight);
    try {
      const ok = await action(message);
      if (ok !== false && draftKeyRef.current === submittedKey && textRef.current === submittedText) {
        clearText();
      }
    } finally {
      submittingRef.current.delete(flight);
    }
  };

  const steerTitle = hasStagedAttachments ? t('chat.queue.attachmentsDisabled') : steerHint(t, isApple);
  const queueTitle = hasStagedAttachments ? t('chat.queue.attachmentsDisabled') : t('chat.queue.hint');
  // On a phone the words come with the first letter: an icon alone does not say that this stops the reply.
  const typed = !!text.trim();
  const streamWord = typed ? 'inline' : 'hidden @sm:inline';
  // With words the buttons need a line of their own there; the model goes up beside the tools, so nothing is pushed out.
  const streamIcon = typed ? 'hidden @sm:block' : undefined;
  const streamActionsDisabled = !text.trim() || busy || hasStagedAttachments || !!attachments?.busy || steerQueueBusy;

  const attachBtn = attachments ? (
    <button type="button" data-control="attach" className="icon-btn" aria-label={t('chat.composer.attach')} title={t('chat.composer.attachHint')} disabled={streaming || attachments.busy} onClick={() => fileInput.current?.click()}>
      {nextChat ? <Plus className="i" strokeWidth={1.8} /> : <Paperclip className="i" strokeWidth={1.6} />}
    </button>
  ) : project ? (
    <button type="button" data-control="attach" className="icon-btn" aria-label={t('chat.composer.addToProject')} title={t('chat.composer.addToProject')} onClick={() => fileInput.current?.click()}>
      {nextChat ? <Plus className="i" strokeWidth={1.8} /> : <Paperclip className="i" strokeWidth={1.6} />}
    </button>
  ) : null;

  const textareaEl = (
    <Textarea
      ref={boxRef}
      value={text}
      onChange={(e) => setText(e.target.value)}
      onPaste={attachments ? (e) => {
        // A screenshot or copied file is attached; pasted text goes into the box as usual.
        const files = clipboardFiles(e.clipboardData);
        if (!files.length || streaming) return;
        e.preventDefault();
        void attachments.addFiles(files.map((f) => { const name = pastedName(f); return name === f.name ? f : new File([f], name, { type: f.type }); }));
      } : undefined}
      onKeyDown={(e) => {
        if (showSteerQueueActions) {
          if (e.key === 'Enter' && e.altKey && !e.shiftKey && !e.ctrlKey && !e.metaKey && !e.nativeEvent.isComposing && onSteer) {
            e.preventDefault();
            if (!e.repeat) void submitDuringStream(onSteer);
            return;
          }
          if (!e.altKey && onQueue && composerKeyAction({ key: e.key, shiftKey: e.shiftKey, metaKey: e.metaKey, ctrlKey: e.ctrlKey, isComposing: e.nativeEvent.isComposing }, sendKey) === 'send') {
            e.preventDefault();
            void submitDuringStream(onQueue);
            return;
          }
          return;
        }
        // The account's send key (Settings → Account): Enter, or ⌘/Ctrl+Enter with Enter adding a line.
        if (composerKeyAction({ key: e.key, shiftKey: e.shiftKey, metaKey: e.metaKey, ctrlKey: e.ctrlKey, isComposing: e.nativeEvent.isComposing }, sendKey) === 'send') {
          e.preventDefault();
          send();
        }
      }}
      placeholder={placeholder ?? t('chat.composer.placeholder')}
      aria-label={t('chat.composer.message')}
      title={sendHint(t, sendKey, isApple)}
      rows={1}
      className="max-h-96 max-md:max-h-composer-mobile max-md:overflow-y-auto px-0.5"
    />
  );

  const actionEnd = (
    <>
      {streaming ? (
        showSteerQueueActions ? (
          <div className={cn('flex min-w-0 max-w-full flex-wrap items-center justify-end gap-1', typed && 'basis-full @lg:basis-auto')}>
            {onSteer && (
              <Button
                type="button"
                variant="ghost"
                size="sm"
                className="min-w-0 max-w-full"
                aria-label={t('chat.steer.action')}
                title={steerTitle}
                disabled={streamActionsDisabled}
                onClick={() => void submitDuringStream(onSteer)}
              >
                <CornerDownRight strokeWidth={2} className={streamIcon} />
                <span className={cn(streamWord, 'min-w-0 truncate')}>{t('chat.steer.action')}</span>
              </Button>
            )}
            {onQueue && (
              <Button
                type="button"
                variant="brand"
                size="sm"
                className="min-w-0 max-w-full"
                aria-label={t('chat.queue.add')}
                title={queueTitle}
                disabled={streamActionsDisabled}
                onClick={() => void submitDuringStream(onQueue)}
              >
                <ListPlus strokeWidth={2} className={streamIcon} />
                <span className={cn(streamWord, 'min-w-0 truncate')}>{t('chat.queue.action')}</span>
              </Button>
            )}
            <button type="button" className="send stop shrink-0" aria-label={t('chat.composer.stop')} onClick={onStop} onClickCapture={onBeforeStop}>
              <Square className="i s fill-current" strokeWidth={2} />
            </button>
          </div>
        ) : (
          <button type="button" className="send stop shrink-0" aria-label={t('chat.composer.stop')} onClick={onStop}>
            <Square className="i s fill-current" strokeWidth={2} />
          </button>
        )
      ) : null}
      {(!streaming || (sendWhileStreaming && typed)) && (
        <>
          {nextChat && !streaming && (
            <NextChatTalk getText={() => textRef.current} setText={setText} textareaRef={boxRef} disabled={busy || !!attachments?.busy || steerQueueBusy} />
          )}
          <button type="button" data-control="send" className="send" aria-label={t('common.send')} onClick={send} disabled={!text.trim() || busy || !!attachments?.busy || steerQueueBusy}>
            {nextChat ? <span>{t('common.send')}</span> : <ArrowUp className="i s" />}
          </button>
        </>
      )}
    </>
  );

  return (
    <div className={cn('flex w-full flex-col', className)}>
      {aboveBox}
      {topBar && (
        <div className="mx-3 flex items-center gap-2 rounded-t-lg bg-surface px-3 py-1.5 text-xs text-fg-muted">
          {topBar}
        </div>
      )}
      <div className="composer forced-outline @container">
        {inline}
        {project && !attachments && (
          <>
            <input ref={fileInput} type="file" multiple hidden aria-label={t('chat.composer.addToProject')} onChange={(e) => { const chosen = Array.from(e.target.files || []); e.target.value = ''; pick(chosen); }} />
            <Later fallback={picked.current.has(project.id) ? undefined : null}><ProjectUploadStrip project={project} picks={picks} take={takePicked} /></Later>
          </>
        )}
        {attachments && (
          <>
            <input ref={fileInput} type="file" multiple hidden aria-label={t('chat.composer.chooseFiles')} onChange={(e) => { const chosen = Array.from(e.target.files || []); e.target.value = ''; void attachments.addFiles(chosen); }} />
            <ComposerChips items={attachments.items} inProject={!!attachments.inProject} disabled={attachments.busy} onRemove={(n) => void attachments.remove(n)} />
            <UploadList rows={attachments.rows} onClear={attachments.clearRows} />
            {attachments.error && <p role="alert" className="text-sm text-danger">{attachments.error}</p>}
            {attachments.items.length > 0 && <p className="text-xs text-fg-subtle">{pictureCapNote(attachments.items) ?? attachWhere(attachments.inProject)}</p>}
          </>
        )}
        {nextChat ? (
          <>
            <div className="nxr-main-row">
              {(attachments || project || toolsChat || skillPin || chips) && (
                <NextPlusMenu
                  canAttach={!!(attachments || project)}
                  attachLabel={attachments ? t('chat.composer.attach') : t('chat.composer.addToProject')}
                  attachDisabled={!!(attachments && (streaming || attachments.busy))}
                  onAttach={() => fileInput.current?.click()}
                  toolsChat={toolsChat}
                  skillPin={skillPin}
                  skillPinDisabled={streaming || busy}
                  chips={chips}
                  showModel={showModel && !hideModel}
                  project={project}
                  chatModel={chatModel}
                />
              )}
              {textareaEl}
              <div className="nxr-end">{actionEnd}</div>
            </div>
            {toolsChat && <LoopDepthRow chatId={toolsChat.chatId} model={activeModelName(chatModel?.choice ?? null, project)} />}
          </>
        ) : (
          <>
            {textareaEl}
            {toolsChat && <LoopDepthRow chatId={toolsChat.chatId} model={activeModelName(chatModel?.choice ?? null, project)} />}
            <div className={showSteerQueueActions ? 'comp-row flex-wrap justify-between gap-y-1 @lg:flex-nowrap' : 'comp-row'}>
              <div className={showSteerQueueActions ? 'flex min-w-0 flex-1 flex-nowrap items-center gap-0 @lg:gap-1.5 max-md:shrink-0 max-md:basis-auto' : 'flex min-w-0 flex-1 flex-nowrap items-center gap-0 @lg:gap-1.5'}>
              {/* Attach: a chat's own files, or, on a project's page, the project's files. Other surfaces have nowhere to put a file, so nothing is drawn. */}
              {attachBtn}
              {toolsChat && <ToolsSheet chat={toolsChat} />}
              {skillPin && <SkillPinSelect options={skillPin.options} value={skillPin.value} onChange={skillPin.onChange} disabled={streaming || busy} />}
              {chips}
              </div>
              <div className={showSteerQueueActions ? cn('min-w-0 shrink-0 items-center gap-0.5 @lg:gap-1.5', typed ? 'contents @lg:ml-auto @lg:flex' : 'ml-auto flex') : 'flex min-w-0 shrink items-center gap-0.5 @lg:gap-1.5'}>
              {showModel && <span data-control="model" className="contents"><ModelPicker project={project} chatModel={chatModel} /></span>}
              {actionEnd}
              </div>
            </div>
          </>
        )}
      </div>
    </div>
  );
}

/** The Deep Loop row: only when the model that will answer advertises a loop adapter; otherwise nothing is drawn (the switch is absent, not disabled). */
function LoopDepthRow({ chatId, model }: { chatId: string; model: string | null }) {
  const adapter = useLoopAdapter(model);
  const { depth, choose } = useLoopDepth(chatId, adapter);
  return adapter ? <LoopDepthSwitch adapter={adapter} depth={depth} onChange={choose} className="px-0.5" /> : null;
}

/** /next Chat "+" menu: holds Attach files, Tools (and a small dot mark on "+" whenever tools are customised), SkillPin, and extra chips so the box stays ONE row. */
function NextPlusMenu({
  canAttach, attachLabel, attachDisabled, onAttach, toolsChat, skillPin, skillPinDisabled, chips, showModel, project, chatModel,
}: {
  canAttach: boolean;
  attachLabel: string;
  attachDisabled: boolean;
  onAttach: () => void;
  toolsChat?: { chatId: string; home: string | null };
  skillPin?: { options: SkillPinOption[]; value: string; onChange: (value: string) => void };
  skillPinDisabled: boolean;
  chips?: ReactNode;
  showModel: boolean;
  project: Project | null;
  chatModel?: ChatModelProp;
}) {
  const t = useT();
  const isMobile = useIsMobile();
  const [menuOpen, setMenuOpen] = useState(false);
  const [toolsOpen, setToolsOpen] = useState(false);
  const hasTools = !!toolsChat;
  return (
    <>
      {hasTools ? (
        <NextPlusMenuWithTools
          toolsChat={toolsChat}
          menuOpen={menuOpen}
          setMenuOpen={setMenuOpen}
          toolsOpen={toolsOpen}
          setToolsOpen={setToolsOpen}
          isMobile={isMobile}
          canAttach={canAttach}
          attachLabel={attachLabel}
          attachDisabled={attachDisabled}
          onAttach={onAttach}
          skillPin={skillPin}
          skillPinDisabled={skillPinDisabled}
          chips={chips}
          showModel={showModel}
          project={project}
          chatModel={chatModel}
          t={t}
        />
      ) : (
        <button type="button" data-control="attach" className="icon-btn" aria-label={attachLabel} disabled={attachDisabled} onClick={onAttach}>
          <Plus className="i" strokeWidth={1.8} />
        </button>
      )}
    </>
  );
}

function NextPlusMenuWithTools({
  toolsChat, menuOpen, setMenuOpen, toolsOpen, setToolsOpen, isMobile, canAttach, attachLabel, attachDisabled, onAttach, skillPin, skillPinDisabled, chips, showModel, project, chatModel, t,
}: {
  toolsChat: { chatId: string; home: string | null };
  menuOpen: boolean;
  setMenuOpen: (v: boolean) => void;
  toolsOpen: boolean;
  setToolsOpen: (v: boolean) => void;
  isMobile: boolean;
  canAttach: boolean;
  attachLabel: string;
  attachDisabled: boolean;
  onAttach: () => void;
  skillPin?: { options: SkillPinOption[]; value: string; onChange: (value: string) => void };
  skillPinDisabled: boolean;
  chips?: ReactNode;
  showModel: boolean;
  project: Project | null;
  chatModel?: ChatModelProp;
  t: ReturnType<typeof useT>;
}) {
  const { chatId: toolsChatId, home: toolsHome } = toolsChat;
  const tools = useChatTools(toolsChatId, toolsHome);
  const active = tools.customised;
  const trigger = (
    <button
      type="button"
      data-control="attach"
      data-next-plus=""
      data-tools-active={active ? '' : undefined}
      aria-label={active ? `${t('nextChat.moreOptions')} (${t('nextChat.toolsActive')})` : t('nextChat.moreOptions')}
      aria-expanded={menuOpen}
      className="icon-btn nxr-plus"
    >
      <span aria-hidden="true" className="nxr-plus-glyph">+</span>
      {active && <span aria-hidden="true" className="nxr-plus-dot" />}
    </button>
  );
  const content = (
    <div className="nxr-plus-menu flex flex-col gap-1 p-1.5" data-next-plus-menu="">
      {canAttach && (
        <button
          type="button"
          className="nxr-menu-item flex w-full items-center gap-2.5 rounded-lg px-3 py-2 text-left text-sm text-fg disabled:opacity-50"
          disabled={attachDisabled}
          onClick={() => { setMenuOpen(false); onAttach(); }}
        >
          <Paperclip className="size-4 shrink-0 text-fg-muted" strokeWidth={1.75} aria-hidden />
          <span className="min-w-0 truncate">{attachLabel || t('nextChat.attachFiles')}</span>
        </button>
      )}
      <button
        type="button"
        data-control="tools"
        className="nxr-menu-item flex w-full items-center gap-2.5 rounded-lg px-3 py-2 text-left text-sm text-fg"
        onClick={() => { setMenuOpen(false); setToolsOpen(true); }}
      >
        <Wrench className="size-4 shrink-0 text-fg-muted" strokeWidth={1.75} aria-hidden />
        <span className="min-w-0 flex-1 truncate">{t('chat.tools.button')}</span>
        {active && <span aria-hidden="true" className="nxr-menu-dot" />}
      </button>
      {skillPin && skillPin.options.length > 0 && (
        <div className="px-2 py-1">
          <SkillPinSelect options={skillPin.options} value={skillPin.value} onChange={skillPin.onChange} disabled={skillPinDisabled} />
        </div>
      )}
      {chips && <div className="flex flex-wrap items-center gap-1 px-2 py-1">{chips}</div>}
      {showModel && (
        <div className="px-2 py-1" data-control="model">
          <ModelPicker project={project} chatModel={chatModel} />
        </div>
      )}
    </div>
  );
  return (
    <>
      {isMobile ? (
        <Drawer open={menuOpen} onOpenChange={setMenuOpen}>
          <DrawerTrigger asChild>{trigger}</DrawerTrigger>
          <DrawerContent data-next-plus-sheet="">
            <DrawerTitle className="sr-only">{t('nextChat.moreOptions')}</DrawerTitle>
            <DrawerDescription className="sr-only">{t('chat.tools.desc')}</DrawerDescription>
            <div className="px-3 pb-4 pt-1">{content}</div>
          </DrawerContent>
        </Drawer>
      ) : (
        <Popover open={menuOpen} onOpenChange={setMenuOpen}>
          <PopoverTrigger asChild>{trigger}</PopoverTrigger>
          <PopoverContent side="top" align="start" sideOffset={8} className="w-60 p-0" data-next-plus-pop="">
            {content}
          </PopoverContent>
        </Popover>
      )}
      <ToolsSheet chat={toolsChat} externalOpen={toolsOpen} onExternalOpenChange={setToolsOpen} hideTrigger />
    </>
  );
}
