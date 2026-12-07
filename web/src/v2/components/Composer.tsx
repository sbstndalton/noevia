import { useRef, type ReactNode } from 'react';
import { ArrowUp, FileText, Square, FolderOpen, Globe, Paperclip, Plug, Plus, Wrench } from 'lucide-react';
import { useWebChip } from '../data/web-chip';
import { useLoopAdapter, useLoopDepth } from '../data/loop-depth';
import { activeModelName } from '../lib/active-model';
import { LoopDepthSwitch } from './LoopDepthSwitch';
import { go } from '../shell/routes';
import { cn } from '../lib/utils';
import { Button } from './ui/button';
import { Textarea } from './ui/textarea';
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger } from './ui/dropdown-menu';
import { ModelPicker, type ChatModelProp } from './ModelPicker';
import type { Project } from '../../shared/types';
import { composerKeyAction, useAccountPreferences } from '../../shared/user-preferences';
import '../i18n/common';
import '../i18n/chat';
import { useT } from '../i18n';
import { sendHint } from '../i18n/hints';
import { useShowUnfinished } from '../lib/unfinished';
import { useShell } from '../shell/shell-context';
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
  onSend?: (text: string, turn?: { files: string[]; turnImageIds: string[] }) => void;
  /** A chat's files and pictures: the attach button, paste, chips and progress. Without it (project page, Agents) nothing is attached here. */
  attachments?: ChatAttachments;
  /** G5: a strip fused to the composer's top edge (Agents: choose project). */
  topBar?: ReactNode;
  /** Extra chips on the left of the footer (Agents: approval chip). */
  chips?: ReactNode;
  /** Inline content above the text box (Agents: first-message harness chooser). */
  inline?: ReactNode;
  showModel?: boolean;
  /** noevia-rs#924: the Web chip for the chat this composer sends to (its id and project, or null for home). Without it no chip shows. */
  webChat?: { chatId: string; home: string | null };
  /** While a reply streams, Send becomes Stop (legacy ChatView parity). */
  streaming?: boolean;
  onStop?: () => void;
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
  className?: string;
}

/** C2 composer: 14px box, chip row underneath, quiet model text, G4 round send. No stub voice button (NEON §2 cut list). */
export function Composer({ placeholder, onSend, topBar, chips, inline, showModel = true, webChat, streaming = false, onStop, busy = false, project = null, chatModel, attachments, draftKey, skillPin, className }: Props) {
  const t = useT();
  const { text, setText, clear: clearText } = useDraft(draftKey);
  const { sendKey } = useAccountPreferences();
  const unfinished = useShowUnfinished();
  const { openSettings } = useShell();
  const fileInput = useRef<HTMLInputElement>(null);
  const send = () => {
    const message = text.trim();
    if (!message || streaming || busy || attachments?.busy) return;
    const turn = attachments?.take();
    onSend?.(message, turn);
    clearText();
  };
  return (
    <div className={cn('flex w-full flex-col', className)}>
      {topBar && (
        <div className="mx-3 flex items-center gap-2 rounded-t-lg bg-surface px-3 py-1.5 text-xs text-fg-muted">
          {topBar}
        </div>
      )}
      <div className="forced-outline @container flex flex-col gap-2.5 rounded-xl bg-elevated px-2.5 py-3 @lg:px-4 shadow-raised transition-shadow duration-fast focus-within:ring-2 focus-within:ring-ring">
        {inline}
        {project && !attachments && <Later fallback={null}><ProjectUploadStrip project={project} inputRef={fileInput} /></Later>}
        {attachments && (
          <>
            <input ref={fileInput} type="file" multiple hidden aria-label={t('chat.composer.chooseFiles')} onChange={(e) => { const chosen = Array.from(e.target.files || []); e.target.value = ''; void attachments.addFiles(chosen); }} />
            <ComposerChips items={attachments.items} inProject={!!attachments.inProject} disabled={attachments.busy} onRemove={(n) => void attachments.remove(n)} />
            <UploadList rows={attachments.rows} onClear={attachments.clearRows} />
            {attachments.error && <p role="alert" className="text-sm text-danger">{attachments.error}</p>}
            {attachments.items.length > 0 && <p className="text-xs text-fg-subtle">{pictureCapNote(attachments.items) ?? attachWhere(attachments.inProject)}</p>}
          </>
        )}
        <Textarea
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
            // The account's send key (Settings → Account): Enter, or ⌘/Ctrl+Enter with Enter adding a line.
            if (composerKeyAction({ key: e.key, shiftKey: e.shiftKey, metaKey: e.metaKey, ctrlKey: e.ctrlKey, isComposing: e.nativeEvent.isComposing }, sendKey) === 'send') {
              e.preventDefault();
              send();
            }
          }}
          placeholder={placeholder ?? t('chat.composer.placeholder')}
          aria-label={t('chat.composer.message')}
          title={sendHint(t, sendKey, typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent))}
          rows={1}
          className="max-h-96 max-md:max-h-composer-mobile max-md:overflow-y-auto px-0.5"
        />
        {webChat && <LoopDepthRow chatId={webChat.chatId} model={activeModelName(chatModel?.choice ?? null, project)} />}
        <div className="flex items-center gap-0.5 @lg:gap-1.5">
          <div className="flex min-w-0 flex-1 flex-nowrap items-center gap-0 @lg:gap-1.5">
          {attachments && (
            <Button variant="ghost" size="icon-sm" aria-label={t('chat.composer.attach')} title={t('chat.composer.attachHint')} disabled={streaming || attachments.busy} onClick={() => fileInput.current?.click()}>
              <Paperclip strokeWidth={1.75} />
            </Button>
          )}
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <Button variant="ghost" size="icon-sm" aria-label={t('chat.composer.add')}><Plus strokeWidth={1.75} /></Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="start">
              {project && attachments && (
                <>
                  <DropdownMenuItem onSelect={() => go('projects', project.id)}><FolderOpen /> {t('chat.composer.projectFiles')}</DropdownMenuItem>
                  <DropdownMenuSeparator />
                </>
              )}
              {project && !attachments && (
                <>
                  {/* In a project the files go into the project, where every chat in it can read them. */}
                  <DropdownMenuItem onSelect={() => fileInput.current?.click()}><Paperclip /> {t('chat.composer.addToProject')}</DropdownMenuItem>
                  <DropdownMenuItem onSelect={() => go('projects', project.id)}><FolderOpen /> {t('chat.composer.projectFiles')}</DropdownMenuItem>
                  <DropdownMenuSeparator />
                </>
              )}
              {unfinished ? (
                <>
                  {/* Outside a project nothing can be attached yet: shown disabled (switch ON only) so nothing here is a dead click. */}
                  {!project && !attachments && <DropdownMenuItem disabled title="Open a project to add files"><Paperclip /> Add files</DropdownMenuItem>}
                  {!project && <DropdownMenuItem disabled title="Not available in v2 yet"><FolderOpen /> Project context</DropdownMenuItem>}
                  <DropdownMenuItem disabled title="Not available in v2 yet"><FileText /> From the vault</DropdownMenuItem>
                  <DropdownMenuItem onSelect={() => go('agents', 'access')}><Wrench /> Tools</DropdownMenuItem>
                  <DropdownMenuSeparator />
                  <DropdownMenuItem onSelect={() => go('agents', 'access')}><Plug /> Connectors (MCP)…</DropdownMenuItem>
                </>
              ) : (
                // Normal view: only what works. Storage, ChatGPT and providers are managed in Settings.
                <DropdownMenuItem onSelect={() => openSettings('Integrations')}><Plug /> {t('chat.composer.toolsConnections')}</DropdownMenuItem>
              )}
            </DropdownMenuContent>
          </DropdownMenu>
          {webChat && <WebChip chatId={webChat.chatId} home={webChat.home} />}
          {skillPin && <SkillPinSelect options={skillPin.options} value={skillPin.value} onChange={skillPin.onChange} disabled={streaming || busy} />}
          {chips}
          </div>
          <div className="flex min-w-0 shrink items-center gap-0.5 @lg:gap-1.5">
          {showModel && <ModelPicker project={project} chatModel={chatModel} />}
          {streaming ? (
            <Button variant="secondary" size="round" aria-label={t('chat.composer.stop')} onClick={onStop}>
              <Square className="fill-current" strokeWidth={2} />
            </Button>
          ) : (
            <Button variant="brand" size="round" aria-label={t('common.send')} onClick={send} disabled={!text.trim() || busy || !!attachments?.busy}>
              <ArrowUp strokeWidth={2} />
            </Button>
          )}
          </div>
        </div>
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

/** The Web chip: starts as the chat's saved setting and changes for this chat only (web-chip.ts). */
function WebChip({ chatId, home }: { chatId: string; home: string | null }) {
  const t = useT();
  const { on, toggle } = useWebChip(chatId, home);
  return (
    <button
      type="button"
      aria-pressed={on}
      aria-label={on ? t('chat.composer.webOn') : t('chat.composer.webOff')}
      title={on ? t('chat.composer.webOn') : t('chat.composer.webOff')}
      onClick={toggle}
      className={cn('inline-flex h-8 phone:min-h-touch phone:min-w-touch items-center justify-center gap-1 rounded-md px-2 text-sm text-fg-muted transition-colors duration-instant hover:bg-hover hover:text-fg', on && 'bg-selected text-fg')}
    >
      <Globe className="size-4" strokeWidth={1.75} />
      <span className="hidden @xs:inline">{t('chat.composer.web')}</span>
    </button>
  );
}
