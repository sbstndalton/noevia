import { ChatContext } from './ChatContext';
import { useChatScroll } from '../useChatScroll';
import { ReasoningControl, thinkingLevelLabel, useReasoningSettings } from './ReasoningControl';
import { ProjectIcon } from './ProjectIdentity';
import { Fragment, useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { JSX, KeyboardEvent, ReactNode } from 'react';
import type { ChatMeta, Message, MessageStats, Project, InstalledModel, RoutingDecision, ToolCallView } from '../types';
import { wikiLinkQueryAt } from '../diary-markdown';
import { chatLinkCandidates, insertChatLink } from '../chat-organise';
import { failureCopy } from '../failure-copy';
import { addAttachedNames } from '../attached-files';
import { ShellIcon } from './ShellIcon';
import { ChevronLeft, SendIcon, SlidersIcon } from './Icons';
import { Icon } from './icons/Icon';
import { ComposerModel } from './ComposerModel';
import { MarkdownPreview } from './DiaryModal';
import { ModelPopup } from './ModelPopup';
import { ToolCalls } from './ToolCalls';
import { SourceChips } from './SourceChips';
import { ComposerTextarea } from './ComposerTextarea';
import { modelChoiceLabel } from '../model-guidance';
import { chatGenerationModels } from '../model-kind';
import { useDefaultProviderId } from '../use-default-provider-id';
import { ComposerActions, useAttachmentDrop } from './ComposerActions';
import { apiFetch } from '../api';
import { isDisplayableRoutingDecision } from '../current-routing';
import { routeDescription } from '../routing-copy';
import { nextStreamStart } from '../stream-start';
import { RouteBadge, RoutePendingCard } from './RouteControls';
import { effortLineText, messageBodyText, pausedNoteText, routeRoleName, senderLabelText, statusLineText, toolScopeText } from '../chat-labels';
import { useAccountPreferences, appLocale } from '../user-preferences';
import { sendHintText, useT } from '../i18n';
import type { MessageKey } from '../i18n';
import { isApple } from './shortcuts/shortcuts';
import { ComposerModeBar, ModeCaption, ModeConfirm, ModeToggle, useCoworkAccess, useModeSwitch } from './ComposerModeBar';
import { answerCount, branchCount } from '../transcript-variants';
import { ToolCatalogue } from './ToolCatalogue';
import { toolsModeOf } from '../tools-mode';
import { CoworkTaskCard } from './CoworkTaskCard';
import { decideDispatch, modeWithAccess, type ChatMode } from '../chat-mode';
import { insertMention, turnBoxesFor, type PermittedBox } from '../tool-catalogue';
import { readDraft, writeDraft, clearDraft } from '../chat-drafts';
import { addTurnImage, turnImageIdsToSend } from '../turn-images';
import { onCancelEdit, focusAfterRender, type EditFocusState } from '../edit-focus';
import { isCoarsePointerDevice } from '../composer-focus';
import { useSpaceTier } from '../space-tier';
import { SkillPinSelect, useSkillPinOptions } from './SkillPinPicker';
import type { SkillPin } from '../api-contract';
import { formatDuration, formatNumber } from '../number-format';

/** What one send carries besides its text: per-turn boxes, a fallback notice, or a Cowork task. */
/** `skill` (#272) pins one exact reviewed Skill version for this message only. */
export interface SendTurn { turnToolboxes?: string[]; /** #1512: the project image sources this message attaches (`[]` when none). */ turnImageIds?: string[]; notice?: string | null; cowork?: { repository: string }; skill?: SkillPin; files?: string[] }

interface ChatViewProps {
  project: Project | null;
  onProjectChanged: () => void | Promise<void>;
  title: string;
  projectName: string | null;
  modelLabel: string;
  installedModels?: InstalledModel[] | null;
  messages: Message[];
  streaming: boolean;
  /** #2580: this chat's reply waits for an approval in another tab or window (that tab has the card). */
  approvalElsewhere?: boolean;
  /** #2936, #2490: the cards the server kept for this chat's waiting turn, shown again here and answerable. */
  restoredApprovals?: ToolCallView[];
  inferenceUp?: boolean | null;
  onSend: (text: string, turn?: SendTurn) => void;
  /** The session's harness (#236) and how to change it; `newSession` forks instead of switching. */
  mode?: ChatMode;
  onModeChange?: (mode: ChatMode, newSession: boolean) => void;
  /** #1576: the signed-in account is an administrator; with codeHarness on, only then is Task offered. */
  isAdmin?: boolean;
  /** #1839: false while the profile is still loading, so `isAdmin` is not yet an answer. */
  adminKnown?: boolean;
  onRetry: (chatId: string, messageId: string) => void;
  onRegenerate: (chatId: string, messageId: string) => void;
  onEditMessage: (chatId: string, messageId: string, text: string) => void;
  chatId: string;
  onStop: () => void;
  onBack: (() => void) | null;
  onOpenModels: () => void;
  onOpenSettings: () => void;
  /** #510: the header's sliders open this chat's own settings — its project's, or, for a chat
   *  outside a project, its model and tools — instead of a second way into Settings. */
  onEditProject?: (projectId: string) => void;
  /** #552: a source chip under a reply opens that file in the project's Sources tab. */
  onOpenSource?: (projectId: string, file: string) => void;
  /** Home only (#239): the latest chats to pick up from, with their project names. */
  recent?: { id: string; title: string; projectId: string | null; projectName: string | null; updatedAt: number }[];
  onOpenRecent?: (chatId: string, projectId: string | null) => void;
  /** #527: in phone-sized space the live inference block (model, speed, routing) is not in the
   *  page; App hands it here and it shows in the model sheet. Null when the strip would be hidden. */
  sheetStatus?: ReactNode;
  /** #738: the suggested-frame confirm row, shown under the chat's first message. */
  frameRow?: ReactNode;
  /** #741 (features.chatFraming): the chats `[[` can link to (the person's own lists), and what
   *  happens when one is chosen. Null or absent: `[[` is plain text, as before. */
  linkTargets?: readonly ChatMeta[] | null;
  onLinkChat?: (target: ChatMeta) => void;
  /** #741: the header's Links control (backlinks and the chat graph). */
  headerLinks?: ReactNode;
  /** #778 (features.routingModes): the chat's Force local toggle, in the header. */
  routingControls?: ReactNode;
  /** #778: the answer to a "This looks sensitive" card. */
  onRouteDecision?: (messageId: string, pendingId: string, choice: 'cloud' | 'local', remember: boolean) => void;
  /** #1517: the 1/2 switcher on a reply (`onChooseAnswer`) and on an edited turn (`onChooseVersion`). */
  onChooseAnswer?: (chatId: string, userId: string, next: number) => void;
  onChooseVersion?: (chatId: string, userId: string, next: number) => void;
  /** #1564: opens the Projects page from a free chat's "Runs inside a project" hint. */
  onOpenProjects?: () => void;
}

/** "12s", "1m 05s": how long the thinking took, the way people say it. */
export function thinkingDuration(ms: number): string {
  const seconds = Math.max(1, Math.round(ms / 1000));
  if (seconds < 60) return `${seconds}s`;
  return `${Math.floor(seconds / 60)}m ${String(seconds % 60).padStart(2, '0')}s`;
}

export function ThinkingBlock({ text, live, ms }: { text: string; live: boolean; ms?: number }) {
  // Open while the model is still thinking so the reasoning is visible as it
  // streams, then collapsed once the answer lands — the answer is what you
  // want to read, with the reasoning one click away. `open` is uncontrolled
  // after the first render, so a reader who expands a finished block keeps it
  // expanded.
  const t = useT();
  const words = text.trim() ? text.trim().split(/\s+/).length : 0;
  // English keeps its compact "1m 05s"; every other locale names its own units (#608).
  const took = (span: number) => t.locale.startsWith('en') ? thinkingDuration(span) : formatDuration(Math.max(1, Math.round(span / 1000)), t.locale);
  return (
    <details className="thinking-block" open={live}>
      <summary className={live ? 'thinking-live' : undefined}>
        {/* A time when this client saw the thinking happen; otherwise (an older chat, another
            device) the length, which is what is known. One thinks for a time, not for words. */}
        {live ? t('chat.think.live') : ms ? t('chat.think.thoughtFor', { duration: took(ms) }) : words ? t.plural('chat.think.words', words, { count: formatNumber(words, t.locale, 0) }) : t('chat.think.process')}
      </summary>
      <div className="thinking-body">{text}</div>
    </details>
  );
}

// Where the Settings link sits inside the translated sentence: word order differs per language.
const SETTINGS_MARK = '\u0000';
const ROUTE_REASONS = ['disabled', 'no-backend', 'missing-roles', 'deadline', 'no-backend-answered', 'low-confidence', 'rejected'] as const;
// #1070: "service did not answer" hid that Laya answered 503 after missing its own time limit.
const ROUTE_CAUSES = ['http-503', 'deadline', 'network', 'benched', 'http-422'] as const;

/** `onOpenChange` lets the strip under the composer place the open panel clear of the composer (#1631). */
export function RoutingDetails({ decision, onOpenChange }: { decision: RoutingDecision; onOpenChange?: (open: boolean) => void }) {
  const t = useT();
  if (!isDisplayableRoutingDecision(decision)) return null;
  const source = decision.model === 'convaiinnovations/laya' ? t('chat.route.srcDecision')
    : decision.backend === 'llama-logit' ? t('chat.route.srcLocalLogit')
    : decision.backend === 'decision-service' ? t('chat.route.srcDecision') : t('chat.route.srcLegacy');
  const fallbackId = ROUTE_REASONS.find(id => id === decision.fallbackReason) || 'unavailable';
  const causeId = ROUTE_CAUSES.find(id => id === decision.fallbackCause && id !== fallbackId);
  const why = t(`chat.route.why.${fallbackId}` as MessageKey);
  const reason = causeId ? `${why} (${t(`chat.route.cause.${causeId}` as MessageKey)})` : why;
  const offered = decision.offered.slice(0, 3).filter(option => option && ['fast', 'smart', 'code'].includes(option.id) && typeof option.label === 'string')
    .map(option => ({ ...option, label: option.label.slice(0, 200) }));
  const scores = decision.scores && typeof decision.scores === 'object' ? decision.scores : {};
  const selectedRole = typeof decision.selectedRole === 'string' && ['fast', 'smart', 'code'].includes(decision.selectedRole) ? decision.selectedRole : null;
  return <details className="thinking-block routing-details" onToggle={onOpenChange ? event => onOpenChange(event.currentTarget.open) : undefined}>
    <summary>{t(decision.status === 'fallback' ? 'chat.route.summaryFallback' : 'chat.route.summary', { source, role: routeRoleName(t, decision.effectiveRole) })}</summary>
    <div className="routing-details-body">
      <p>{decision.status === 'accepted' ? t('chat.route.accepted') : t('chat.route.fallback', { reason })}{Number.isFinite(decision.latencyMs) ? ` · ${formatNumber(Math.round(decision.latencyMs!), t.locale, 0)} ms` : ''}</p>
      {selectedRole && selectedRole !== decision.effectiveRole && <p>{t('chat.route.selectedUsed', { selected: routeRoleName(t, selectedRole), used: routeRoleName(t, decision.effectiveRole) })}</p>}
      {offered.length > 0 && <ul>{offered.map(option => <li key={option.id}>
        {/* #1535: the label and its description are one grid, so a wrapped description hangs under the
            description (after the label) and the dot is followed by a space, like the other separators. */}
        <span className="route-option"><strong>{routeRoleName(t, option.id)}</strong><span className="route-option-desc">· {routeDescription(t, option.id, option.label)}</span></span>
        <span>{Object.hasOwn(scores, option.id) && Number.isFinite(scores[option.id]) ? formatNumber(scores[option.id], t.locale, { max: 4 }) : '—'}</span>
      </li>)}</ul>}
      <small>{t('chat.route.scoresNote')}</small>
    </div>
  </details>;
}

function fmtDuration(ms: number): string {
  const s = ms / 1000;
  if (s < 60) return `${formatNumber(s, appLocale(), 1)} s`;
  return formatDuration(Math.round(s), appLocale());
}

// Compact per-reply footer: what it cost and how long it took. Mirrors the
// agent-runner status lines the operator asked for — elapsed, tokens, rate —
// but only renders what the provider actually reported, so a provider that
// sends no usage chunk simply shows nothing rather than zeros.
function MessageMeta({ stats }: { stats?: MessageStats }): JSX.Element | null {
  const t = useT();
  const parts: string[] = [];
  if (stats?.elapsedMs) parts.push(fmtDuration(stats.elapsedMs));
  if (stats?.totalTokens) {
    const io =
      stats.promptTokens != null && stats.completionTokens != null
        ? ` ${t('chat.meta.split', { input: formatNumber(stats.promptTokens, appLocale(), 0), output: formatNumber(stats.completionTokens, appLocale(), 0) })}`
        : '';
    parts.push(`${t('chat.meta.tokens', { tokens: formatNumber(stats.totalTokens, appLocale(), 0) })}${io}`);
  }
  if (stats?.tokensPerSecond) parts.push(`${formatNumber(stats.tokensPerSecond, appLocale(), 1)} ${t('stats.tokPerSecUnit')}`);
  if (!parts.length) return null;
  return <div className="msg-meta">{parts.join(' · ')}</div>;
}

/** The names of files attached to a message or the composer (#1514): named chips, never a file preview. */
export function FileChips({ names, label, className }: { names: readonly string[]; label: string; className: string }): JSX.Element | null {
  if (!names.length) return null;
  return (
    <ul className={className} aria-label={label}>
      {names.map((name) => <li key={name} className="chip file-chip"><ShellIcon name="file" size={13} tone="decorative"/><span>{name}</span></li>)}
    </ul>
  );
}

/** A reply that failed (#1547, #1549). Text that had streamed in stays, marked incomplete, and the failure
 *  sits under it as an inline card: its own icon and border, in the interface font, not the reply's body
 *  type and not green. Retry is offered on the last reply only. */
export function FailedReply({ partial, failure, canRetry, disabled, onRetry }: {
  partial: string;
  failure: string;
  canRetry: boolean;
  disabled: boolean;
  onRetry: () => void;
}): JSX.Element {
  const t = useT();
  return (
    <>
      {partial && (
        <div className="bubble msg-partial" data-testid="reply-partial">
          <small className="msg-partial-label">{t('chat.failure.incomplete')}</small>
          <MarkdownPreview text={partial} autolink />
        </div>
      )}
      <div className="msg-failure" role="alert" data-testid="reply-failure">
        <span className="msg-failure-icon" aria-hidden="true">!</span>
        <p className="msg-failure-text">{failure}</p>
        {canRetry && (
          <button className="msg-retry" onClick={onRetry} disabled={disabled}>
            ↻ Retry
          </button>
        )}
      </div>
    </>
  );
}

// #356: Copy (every finished reply) and Regenerate (the last one only) — hover/focus actions
// matching the existing "Edit and re-run" and code-block Copy affordances rather than a new
// visual language. Copy takes the reply's own Markdown source (`content`), never the rendered
// HTML and never the thinking block, which lives in a separate field entirely.
export function MessageActions({ content, canRegenerate, onRegenerate, regenerateDisabled }: {
  content: string;
  canRegenerate: boolean;
  onRegenerate: () => void;
  regenerateDisabled: boolean;
}): JSX.Element {
  const t = useT();
  const [copied, setCopied] = useState(false);
  return (
    <div className="msg-actions">
      {content && (
        <button
          type="button"
          className="msg-action-btn"
          onClick={() => {
            void navigator.clipboard?.writeText(content).then(
              () => { setCopied(true); setTimeout(() => setCopied(false), 1200); },
              () => undefined,
            );
          }}
          aria-label={t('msg.copy')}
        >
          {copied ? t('msg.copied') : t('msg.copy')}
        </button>
      )}
      {canRegenerate && (
        <button
          type="button"
          className="msg-action-btn"
          onClick={onRegenerate}
          disabled={regenerateDisabled}
          aria-label={t('msg.regenerate')}
        >
          {t('msg.regenerate')}
        </button>
      )}
    </div>
  );
}

// Elapsed-time ticker shown while a reply is still streaming, so a long
// local-model generation does not look hung.
export function LiveTimer({ startedAt }: { startedAt: number }): JSX.Element {
  const [, force] = useState(0);
  useEffect(() => {
    const t = setInterval(() => force((n) => n + 1), 200);
    return () => clearInterval(t);
  }, []);
  return <span>{fmtDuration(Date.now() - startedAt)}</span>;
}


/** #1517: the 1/2 ‹ › switcher for a reply's answers or a turn's versions. */
function VariantSwitch({ index, count, disabled, label, previousLabel, nextLabel, onPrevious, onNext }: {
  index: number; count: number; disabled: boolean; label: string; previousLabel: string; nextLabel: string; onPrevious: () => void; onNext: () => void;
}) {
  return <span className="variant-switch" role="group" aria-label={label}>
    <button type="button" onClick={onPrevious} disabled={disabled || index <= 1} aria-label={previousLabel}>‹</button>
    <span aria-live="polite">{index}/{count}</span>
    <button type="button" onClick={onNext} disabled={disabled || index >= count} aria-label={nextLabel}>›</button>
  </span>;
}

export function ChatView({
  title,
  project,
  onProjectChanged,
  projectName,
  modelLabel,
  installedModels,
  messages,
  streaming,
  approvalElsewhere = false,
  restoredApprovals,
  inferenceUp = null,
  onSend,
  mode: askedMode = 'chat',
  onModeChange = () => {},
  isAdmin = false,
  adminKnown = true,
  onRetry,
  onRegenerate,
  onEditMessage,
  chatId,
  onStop,
  onBack,
  onOpenModels,
  onOpenSettings,
  onEditProject,
  onOpenSource,
  recent,
  onOpenRecent,
  sheetStatus = null,
  frameRow = null,
  linkTargets = null,
  onLinkChat,
  headerLinks = null,
  routingControls = null,
  onRouteDecision,
  onChooseAnswer,
  onChooseVersion,
  onOpenProjects,
}: ChatViewProps): JSX.Element {
  const [freeModels, setFreeModels] = useState(false);
  const { sendKey } = useAccountPreferences();
  const t = useT();
  const phone = useSpaceTier() === 2;
  // The project name (with its icon) sits wherever the language puts {project}.
  const projectLead = t('chat.empty.project').split('{project}');
  const keyHint = sendHintText(t, sendKey, typeof navigator !== 'undefined' && isApple(navigator.platform || navigator.userAgent));
  const [freeContext, setFreeContext] = useState<Project | null>(null);
  // #1484: opening a chat, or a Settings route over it, only READS its attachments project. The POST
  // that creates it runs when the person acts on the composer (ensureFreeContext, below), so a chat
  // that is never used leaves no orphan project behind.
  useEffect(() => {
    setFreeContext(null);
    if (project) return;
    let current = true;
    apiFetch(`/api/chats/${encodeURIComponent(chatId)}/context`).then(async response => {
      if (!response.ok) throw new Error('Could not load chat tools');
      const value = await response.json(); if (current) setFreeContext(value.project ?? null);
    }).catch(err => { console.error('Chat tools did not load', err); if (current) statusOf(chatId, failureCopy(err, t)); });
    return () => { current = false; };
  }, [chatId, project?.id]);
  // #789: ChatView stays mounted across chat switches, so an upload (or a compaction) started in
  // one chat can finish while another is shown. Its busy flag, status line and context refresh
  // belong to the chat it started in: busy is held per chat, and a status or context from a chat
  // no longer shown is dropped rather than painted over the current one.
  const chatIdRef = useRef(chatId);
  chatIdRef.current = chatId;
  const refreshContext = async () => {
    if (project) { await onProjectChanged(); return; }
    const forChat = chatId;
    const response = await apiFetch(`/api/chats/${encodeURIComponent(forChat)}/context`);
    if (!response.ok) throw new Error('Could not refresh chat attachments');
    const value = (await response.json()).project;
    if (chatIdRef.current === forChat) setFreeContext(value);
  };
  // #1484: the attachments project of a free chat is created on the first composer action (the + menu,
  // or a file dropped on the chat), not on open. One request is shared while it is in flight, and a
  // failure is reported on this chat's status line rather than thrown.
  const ensureInFlight = useRef<{ chatId: string; promise: Promise<Project | null> } | null>(null);
  const ensureFreeContext = (): Promise<Project | null> => {
    if (project) return Promise.resolve(project);
    if (freeContext) return Promise.resolve(freeContext);
    const forChat = chatId;
    if (ensureInFlight.current?.chatId === forChat) return ensureInFlight.current.promise;
    const promise: Promise<Project | null> = apiFetch(`/api/chats/${encodeURIComponent(forChat)}/context`, { method: 'POST' }).then(async response => {
      if (!response.ok) throw new Error(response.status === 410 ? 'This chat was deleted.' : 'Could not load chat tools');
      const created: Project | null = (await response.json()).project ?? null;
      if (created && chatIdRef.current === forChat) setFreeContext(created);
      return created;
    }).catch(err => { statusOf(forChat, String(err instanceof Error ? err.message : err)); return null; })
      .finally(() => { if (ensureInFlight.current?.promise === promise) ensureInFlight.current = null; });
    ensureInFlight.current = { chatId: forChat, promise };
    return promise;
  };
  // Every chat with work in flight, so overlapping uploads in two chats each keep their own lock.
  const [busyChats, setBusyChats] = useState<ReadonlySet<string>>(() => new Set());
  const actionBusy = busyChats.has(chatId);
  // #849: the status line is held per chat too. An upload that fails after the person has opened another
  // chat used to be dropped (the line only existed for the chat on screen), so the file vanished with no
  // word. Its outcome now waits under its own chat and shows on return; the line is cleared when that
  // chat is left again (unless it still has work running), so an old "Saved" does not linger.
  const [actionStatuses, setActionStatuses] = useState<Readonly<Record<string, string>>>({});
  const actionStatus = actionStatuses[chatId] ?? '';
  // #1514: the files saved by uploads in this chat since its last message, shown as chips in the composer and
  // sent with the next message. Held per chat, like the status line: ChatView stays mounted across chat switches.
  const [attachedByChat, setAttachedByChat] = useState<Readonly<Record<string, string[]>>>({});
  const attached = attachedByChat[chatId] ?? [];
  const noteSaved = (forChat: string) => (names: string[]) => setAttachedByChat(current => {
    const known = current[forChat] ?? [];
    const next = addAttachedNames(known, names);
    return next.length === known.length ? current : { ...current, [forChat]: next };
  });
  const statusOf = (forChat: string, status: string) => setActionStatuses(current => {
    if ((current[forChat] ?? '') === status) return current;
    const next = { ...current };
    if (status) next[forChat] = status; else delete next[forChat];
    return next;
  });
  const busyFor = (forChat: string) => (busy: boolean) => setBusyChats(current => {
    if (busy === current.has(forChat)) return current;
    const next = new Set(current);
    if (busy) next.add(forChat); else next.delete(forChat);
    return next;
  });
  const statusFor = (forChat: string) => (status: string) => statusOf(forChat, status);
  const setActionBusy = busyFor(chatId);
  const showActionStatus = statusFor(chatId);
  // #393: seeded from this chat's own saved draft (if any) rather than always
  // starting blank, so a page reload restores it the same way switching back
  // to the chat does — see the `[chatId]` effect below and chat-drafts.ts.
  const [draft, setDraft] = useState(() => readDraft(chatId));
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editDraft, setEditDraft] = useState('');
  // Cancelling an edit (or the Escape shortcut) returns focus to the message's own Edit
  // button rather than letting it fall to <body> (#355); keyed per message since more than
  // one bubble can exist.
  const editTriggers = useRef<Map<string, HTMLButtonElement>>(new Map());
  const editFocus = useRef<EditFocusState>({ pendingFocusId: null });
  const cancelEdit = (id: string) => { editFocus.current = onCancelEdit(id); setEditingId(null); };
  // The trigger button unmounts (and drops out of editTriggers) the instant editingId is set, and
  // only remounts on the render where it goes back to null — after this effect's own render, so
  // by the time it runs the map entry cancelEdit needs is back (#355).
  useLayoutEffect(() => {
    const { focusId, next } = focusAfterRender(editingId, editFocus.current);
    editFocus.current = next;
    if (focusId) editTriggers.current.get(focusId)?.focus();
  }, [editingId]);
  const { scrollRef, onScroll, onWheel, onKeyDown, follow, atBottom } = useChatScroll(chatId, messages, true, streaming);
  // #435: the composer textarea is `disabled` for the duration of a send, which most browsers
  // resolve by blurring it to <body> — nothing then puts focus back. Two different guarantees,
  // on the same falling edge of `streaming`:
  //  - Stop is a deliberate action on the composer, so focus always returns to it, even though
  //    the Stop/Send button is the same DOM node across the transition (same element type at the
  //    same position — React reuses it, so a mouse click leaves focus sitting on that button, not
  //    on <body>) — `stopRequestedRef` marks that this particular end-of-stream was asked for.
  //  - A send that runs to completion only reclaims focus if it is still sitting on <body> — i.e.
  //    the composer held it going in and nothing else has claimed it since. A user who clicked
  //    into something else during the reply keeps their own focus exactly where they put it.
  // Neither guarantee applies on a coarse pointer (touch): programmatically focusing a text field
  // there pops the on-screen keyboard over the reply the person is trying to read, which is a
  // worse outcome than leaving focus on <body>. `isCoarsePointerDevice` is the one thing worth
  // pulling out into its own module — it needs no ref, no DOM beyond `window`, so it has its own
  // test independent of this effect.
  // #1794: the #1789 fade (noevia.css) covers the content only; the transcript's own scrollbar
  // column, as wide as a classic scrollbar takes (0 for overlay scrollbars), stays unfaded.
  const jumpShown = !atBottom && messages.length > 0;
  useLayoutEffect(() => {
    const scroller = scrollRef.current;
    if (!scroller || !jumpShown) return;
    const sync = () => {
      const cs = getComputedStyle(scroller);
      const bar = scroller.offsetWidth - scroller.clientWidth - parseFloat(cs.borderLeftWidth) - parseFloat(cs.borderRightWidth);
      scroller.style.setProperty('--transcript-scrollbar-w', `${Math.max(0, bar)}px`);
    };
    sync();
    // The scrollbar appears or goes when the content grows or shrinks (the box keeps its size), and its
    // width changes with the scrollbar style: watch the content and the attributes that restyle it too.
    const observer = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(sync);
    observer?.observe(scroller);
    for (const child of Array.from(scroller.children)) observer?.observe(child);
    const mutations = typeof MutationObserver === 'undefined' ? null : new MutationObserver((records) => {
      for (const r of records) for (const node of Array.from(r.addedNodes)) if (node instanceof Element && node.parentElement === scroller) observer?.observe(node);
      sync();
    });
    mutations?.observe(scroller, { childList: true });
    mutations?.observe(document.documentElement, { attributes: true, attributeFilter: ['class', 'style', 'data-theme', 'data-family', 'data-density'] });
    return () => { observer?.disconnect(); mutations?.disconnect(); scroller.style.removeProperty('--transcript-scrollbar-w'); };
  }, [jumpShown, scrollRef]);
  const composerRef = useRef<HTMLTextAreaElement | null>(null);
  const composerBox = useRef<HTMLDivElement | null>(null);
  // #527: on a phone the composer floats over the transcript, which keeps room under its last
  // message for the composer's height (--composer-h), staying pinned to the bottom as it grows.
  const workspaceRef = useRef<HTMLElement | null>(null);
  useLayoutEffect(() => {
    const root = workspaceRef.current, box = composerBox.current;
    if (!root || !box) return;
    if (!phone || typeof ResizeObserver === 'undefined') { root.style.removeProperty('--composer-h'); return; }
    const sync = () => {
      const scroller = scrollRef.current;
      const pinned = !!scroller && scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 4;
      root.style.setProperty('--composer-h', `${Math.ceil(box.getBoundingClientRect().height)}px`);
      if (pinned && scroller) scroller.scrollTop = scroller.scrollHeight;
    };
    sync();
    const observer = new ResizeObserver(sync);
    observer.observe(box);
    return () => { observer.disconnect(); root.style.removeProperty('--composer-h'); };
  }, [phone]);
  const wasStreamingRef = useRef(streaming);
  const stopRequestedRef = useRef(false);
  useEffect(() => {
    const wasStreaming = wasStreamingRef.current;
    wasStreamingRef.current = streaming;
    if (!wasStreaming || streaming || typeof document === 'undefined' || isCoarsePointerDevice()) return;
    const stopped = stopRequestedRef.current;
    stopRequestedRef.current = false;
    // #1478: focus() scrolls every ancestor that can scroll, and the app's overflow-hidden main pane can; a
    // composer focused after a long or failed reply pushed the header off screen. Scrolling is never wanted here.
    if (stopped || document.activeElement === document.body) composerRef.current?.focus({ preventScroll: true });
  }, [streaming]);
  // When the current stream began, for the live elapsed counter. Reset on each
  // new stream rather than on every message change, or the timer would restart
  // mid-reply as tokens arrive.
  // The start is taken while rendering, on the render where `streaming` turns true, not in an effect:
  // an effect runs after that first render has painted, which drew the time since the view mounted
  // ("1 min") for one frame before it reset to 0 s (#644).
  const streamStart = useRef<number>(Date.now());
  const streamingSeen = useRef(streaming);
  streamStart.current = nextStreamStart(streamingSeen.current, streaming, streamStart.current, Date.now());
  streamingSeen.current = streaming;
  // An in-progress edit must not survive switching chats. Nor must an unsent
  // composer draft (#393): ChatView is not remounted on chat switch (no
  // `key={chatId}`, deliberately — that would also drop scroll position and
  // in-flight streaming state), so `draft` has to be swapped for the newly
  // opened chat's own saved draft here rather than relying on fresh state.
  const shownChat = useRef(chatId);
  useEffect(() => {
    const left = shownChat.current;
    shownChat.current = chatId;
    if (left !== chatId && !busyChats.has(left)) statusOf(left, '');
    setEditingId(null);
    setEditDraft('');
    setDraft(readDraft(chatId));
  }, [chatId]);


  // #527: phone-sized space gets the compact floating composer, and the model button opens one
  // bottom sheet with the model, Thinking and the live status (see the render below).
  const [phoneSheet, setPhoneSheet] = useState(false);
  const [contextSlot, setContextSlot] = useState<HTMLElement | null>(null);
  useEffect(() => { if (!phone) setPhoneSheet(false); }, [phone]);
  const openModels = () => {
    if (phone && (project || freeContext)) { setPhoneSheet(true); return; }
    if (!project && freeContext) setFreeModels(true); else onOpenModels();
  };
  // #510: the header's sliders open this chat's own settings (Settings is in the account menu).
  const headerSettings = project && onEditProject ? { label: t('sidebar.projectSettings'), open: () => onEditProject(project.id) }
    : { label: t('modelPopup.title'), open: openModels };
  // Always defer to the chat's own context object once it exists, exactly like a project (App.tsx)
  // does — gating this on routing==='auto' || model let a manual choice with no model yet picked
  // silently keep showing the inherited Auto default, disagreeing with the picker reading the same
  // object directly (#352).
  const defaultProviderId = useDefaultProviderId(); // the id the server treats as local (#876)
  if (!project && freeContext) modelLabel = modelChoiceLabel(freeContext, chatGenerationModels(installedModels), true, defaultProviderId);
  const coworkAccess = useCoworkAccess(project?.id ?? null, isAdmin, adminKnown);
  // #1839: a Task choice this viewer cannot run (non-admin, or codeHarness off) is Chat here, so the caption matches the send.
  const mode = modeWithAccess(askedMode, coworkAccess);
  const [repository, setRepository] = useState<string | null>(null);
  useEffect(() => {
    setRepository(current => current && coworkAccess.repositories.includes(current) ? current : coworkAccess.repositories[0] ?? null);
  }, [coworkAccess.repositories]);
  const modeSwitch = useModeSwitch({ mode, messageCount: messages.length, projectId: project?.id ?? null, access: coworkAccess, repository, onModeChange, onOpenProjects });
  const chatConfig = project || freeContext;
  // The phone model button names a thinking level only when the sheet can offer one; with the
  // effort settings unavailable the sheet has no Thinking section, so the button drops the suffix.
  const thinkingAvailable = !!useReasoningSettings(chatConfig, phone);
  const [catalogueOpen, setCatalogueOpen] = useState(false);
  const [turnBoxes, setTurnBoxes] = useState<string[]>([]);
  // #1006 (owner, 2026-10-07): no tool button unless this chat picks its tools by hand. In
  // Automatic the composer's + menu holds only the Tools: Automatic / Manual switch.
  const toolsByHand = toolsModeOf(project ?? freeContext) === 'manual';
  useEffect(() => { if (!toolsByHand) { setTurnBoxes([]); setCatalogueOpen(false); } }, [toolsByHand]);
  const [permitted, setPermitted] = useState<PermittedBox[]>([]);
  // Per-turn choices belong to the next message in this chat only.
  // #272: one exact reviewed Skill version for the next message, from the portable manifest API.
  // Re-read when the project changes and after each reply, so a disabled or edited skill drops out.
  const [skillPin, setSkillPin] = useState('');
  useEffect(() => { setTurnBoxes([]); setCatalogueOpen(false); setSkillPin(''); }, [chatId, mode, project?.id]);
  // #1512: project image sources attached (from the picker or a drop) for the next message, per chat.
  // They are sent as turnImageIds, so only these images are described; the rest of the project's
  // images are named to the model, not loaded. Cleared when the message is sent.
  const [pendingImages, setPendingImages] = useState<Record<string, string[]>>({});
  const onImageAttached = (assetId: string) => setPendingImages(prev => ({ ...prev, [chatId]: addTurnImage(prev[chatId] ?? [], assetId) }));
  // #790: what the catalogue permits follows its own scope (project and mode, see ToolCatalogue),
  // not the chat. Clearing it per chat while the catalogue kept its loaded boxes (and so never
  // re-reported them) silently dropped a box ticked "for this message" after a chat switch.
  useEffect(() => { setPermitted([]); }, [mode, project?.id]);
  const skillOptions = useSkillPinOptions(project?.id ?? null, `${project?.updatedAt ?? ''}:${streaming}`, mode !== 'cowork');
  useEffect(() => { if (skillPin && !skillOptions.some(option => option.value === skillPin)) setSkillPin(''); }, [skillOptions, skillPin]);
  // A lone "/" opens the catalogue; typing continues to filter there instead of the message.
  // #741: `[[` opens the chat suggestions; the caret decides which link is being typed.
  const [linkAt, setLinkAt] = useState<{ start: number; query: string; caret: number } | null>(null);
  const [linkIndex, setLinkIndex] = useState(0);
  const readLinkAt = (value: string) => {
    const el = composerRef.current;
    if (!linkTargets || !el) { setLinkAt(null); return; }
    const caret = el.selectionStart ?? value.length;
    const found = el.selectionEnd === caret ? wikiLinkQueryAt(value, caret) : null;
    setLinkAt((prev) => { if (!found) return null; if (!prev || prev.start !== found.start) setLinkIndex(0); return { ...found, caret }; });
  };
  const linkOptions = linkAt && linkTargets ? chatLinkCandidates(linkAt.query, linkTargets, chatId) : [];
  const linkMenuOpen = !!linkAt && !streaming && !actionBusy;
  useEffect(() => { setLinkAt(null); }, [chatId]);
  const chooseLink = (target: ChatMeta) => {
    if (!linkAt) return;
    const next = insertChatLink(draft, linkAt.start, linkAt.caret, target.title || '');
    setDraft(next.text);
    writeDraft(chatId, next.text);
    setLinkAt(null);
    onLinkChat?.(target);
    // preventScroll (#1478): the composer is already on screen; focusing it must not scroll the pane.
    requestAnimationFrame(() => { const el = composerRef.current; if (el) { el.focus({ preventScroll: true }); el.setSelectionRange(next.caret, next.caret); } });
  };
  const onLinkKey = (e: KeyboardEvent<HTMLTextAreaElement>): boolean => {
    if (!linkMenuOpen || e.nativeEvent.isComposing) return false;
    if (e.key === 'Escape') { e.preventDefault(); setLinkAt(null); return true; }
    if (!linkOptions.length) return false;
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      setLinkIndex((i) => (i + (e.key === 'ArrowDown' ? 1 : linkOptions.length - 1)) % linkOptions.length);
      return true;
    }
    if ((e.key === 'Enter' && !e.shiftKey) || e.key === 'Tab') {
      e.preventDefault();
      chooseLink(linkOptions[Math.min(linkIndex, linkOptions.length - 1)]);
      return true;
    }
    return false;
  };
  const onDraft = (value: string) => {
    if (value === '/' && draft === '') { setCatalogueOpen(true); return; }
    setDraft(value);
    readLinkAt(value);
    // Written under the chatId captured by *this* call, not read from a later
    // effect — keeps a fast chat switch from ever saving one chat's keystroke
    // under another chat's key (#393).
    writeDraft(chatId, value);
  };
  const submit = () => {
    const text = draft.trim();
    if (!text || streaming || actionBusy) return;
    follow();
    const decision = decideDispatch({ mode, harnessEnabled: coworkAccess.harnessEnabled, canUseCode: coworkAccess.canUseCode, projectId: project?.id ?? null, repository });
    if (decision.harness === 'cowork' && repository) onSend(text, { cowork: { repository } });
    else {
      onSend(text, { turnToolboxes: turnBoxesFor(text, permitted, turnBoxes), turnImageIds: turnImageIdsToSend(pendingImages[chatId]), notice: decision.notice, ...(skillPin ? { skill: skillPin as SkillPin } : {}), ...(attached.length ? { files: attached } : {}) });
      // The files now travel with this message (and show on it), so the composer stops listing them.
      if (attached.length) setAttachedByChat(current => { const next = { ...current }; delete next[chatId]; return next; });
    }
    setDraft('');
    clearDraft(chatId);
    setTurnBoxes([]);
    setSkillPin('');
    setPendingImages(prev => { const { [chatId]: _sent, ...rest } = prev; return rest; });
  };
  // #437: the whole chat pane is the drop target, not just the composer bar, so a file dropped
  // anywhere over the transcript still attaches — through the exact same pipeline (validation,
  // size limits, error copy) `ComposerActions`'s own picker uses below.
  const { isDragOver, dropProps } = useAttachmentDrop({
    project: project || freeContext, disabled: streaming || actionBusy, chatOnly: !project,
    onChanged: refreshContext, onBusy: setActionBusy, onStatus: showActionStatus, onImageAttached, onSaved: noteSaved(chatId),
    ensureProject: project ? undefined : ensureFreeContext,
  });

  const catalogue = !toolsByHand ? null : <ToolCatalogue open={catalogueOpen} onOpenChange={setCatalogueOpen} projectId={project?.id ?? null} mode={mode}
    toggled={turnBoxes} onToggle={id => setTurnBoxes(prev => prev.includes(id) ? prev.filter(v => v !== id) : [...prev, id])}
    onMention={name => { const next = insertMention(draft, name); setDraft(next); writeDraft(chatId, next); }} onBoxes={setPermitted} disabled={streaming || actionBusy}
    focusFallback={() => composerBox.current?.querySelector<HTMLElement>('.composer-add')?.focus()} />;
  const skillPicker = <SkillPinSelect options={skillOptions} value={skillPin} onChange={setSkillPin} disabled={streaming || actionBusy} />;

  return (
    <main ref={workspaceRef} className={`main chat-workspace${messages.length === 0 ? ' is-empty' : ''}${isDragOver ? ' is-drag-over' : ''}`} {...dropProps}>
      {isDragOver && (
        <div className="chat-drop-overlay" aria-hidden="true"><span>{t('composer.dropHint')}</span></div>
      )}
      <span className="sr-only" role="status" aria-live="polite">{isDragOver ? t('composer.dropHint') : ''}</span>
      {phone && phoneSheet && chatConfig && <ModelPopup projects={[chatConfig]} activeProject={project ?? { ...chatConfig, name: title }}
        onClose={() => setPhoneSheet(false)} onProjectsChanged={() => refreshContext()}
        status={<section className="mp-col mp-status" aria-labelledby="mp-status-title">
          <h3 className="mp-col-title" id="mp-status-title">{t('stats.ariaLabel')}</h3>
          {sheetStatus}
          <div ref={setContextSlot} className="mp-context-slot"/>
        </section>}
        thinking={<ReasoningControl variant="list" project={chatConfig} disabled={streaming || actionBusy} onChanged={refreshContext} />} />}
      {freeModels && freeContext && <ModelPopup projects={[freeContext]} activeProject={{...freeContext, name: title}} onClose={()=>setFreeModels(false)} onProjectsChanged={()=>refreshContext()} />}
      <div className="chat-header">
        <div className="header-titles">
          <span className="header-crumbs">
            {projectName && onBack ? (
              <>
                <button className="crumb-back" onClick={onBack} title={`Back to ${projectName}`}>
                  <ChevronLeft />
                  {project && <ProjectIcon project={project} size={15}/>}
                  <span>{projectName}</span>
                </button>
                <span className="crumb-sep">/</span>
              </>
            ) : null}
            <span className="header-title">{title}</span>
          </span>
        </div>
        <div className="header-controls">
          {headerLinks}
          {routingControls}
          <button className="icon-btn" onClick={headerSettings.open} title={headerSettings.label} aria-label={headerSettings.label}>
            <SlidersIcon size={15} />
          </button>
        </div>
      </div>

      {inferenceUp === false && (
        <div className="conn-banner" role="status">
          {t('chat.offline.text')}{' '}
          {t('chat.offline.check', { settings: SETTINGS_MARK }).split(SETTINGS_MARK).flatMap((part, i) => {
            if (i === 0) return [part];
            // #2326: the punctuation that closes the sentence wraps with the link, never alone on the next line.
            const closing = part.match(/^\S*/)?.[0] ?? '';
            return [<span key="settings" className="conn-banner-tail"><button className="conn-banner-link" onClick={onOpenSettings}>{t('chat.offline.settings')}</button>{closing}</span>, part.slice(closing.length)];
          })}
        </div>
      )}

      <div className="transcript" ref={scrollRef} onScroll={onScroll} onWheel={onWheel} onKeyDown={onKeyDown}>
        {messages.length === 0 && (
          <div className="empty-state">
            {/* #429: this is the page's only heading — Home (no project) and a project's own
                fresh chat (view.kind==='chat', mutually exclusive with ProjectView's own
                <h1 className="project-title">) both rendered no <h1> at all, only this <h2>,
                which itself only exists while the transcript is empty. Visual size/weight is
                unchanged; only the semantic level moves up to close the gap ahead of
                "Recent chats" (<h2 id="home-recents-title">) below it. */}
            <h1>{projectName ? <>{projectLead[0]}{project && <ProjectIcon project={project} size={26}/>}{projectName}{projectLead[1]}</> : t('chat.empty.title')}</h1>
            <p>
              {projectName ? t('chat.empty.projectIntro') : t('chat.empty.intro')}
            </p>
            {/* Why a first reply cannot start yet, said once and plainly (#239). */}
            {installedModels && installedModels.length === 0 && <p className="home-diagnostic" role="status">{t('chat.noModel')} <button className="link-button" onClick={() => window.dispatchEvent(new CustomEvent('noevia:open-model-settings', { detail: {} }))}>{t('chat.openModels')}</button></p>}
          </div>
        )}
        {messages.map((m, i) => {
          const isLast = i === messages.length - 1;
          // #1517: a reply's answer switcher is on the user turn before it; a turn's version switcher is on the turn.
          const answerUser = m.role === 'assistant' && messages[i - 1]?.role === 'user' ? messages[i - 1] : undefined;
          const answers = answerCount(answerUser);
          const versions = branchCount(m);
          const thinkingLive = streaming && isLast && m.role === 'assistant' && !m.content;
          // The Stopped placeholder is drawn in the language active NOW, never the one it was saved in (#634).
          const body = messageBodyText(t, m);
          return (
            <Fragment key={m.id}>
            <div className="msg" data-role={m.role}>
              {/* The bubble side already says who spoke; only the answering model is worth showing. */}
              {m.role === 'user'
                ? <span className="msg-sender sr-only">{t('chat.sender.you')}</span>
                : <span className="msg-sender is-assistant"><span className="sr-only">{t('chat.sender.assistant')} · </span>{senderLabelText(t, m.senderLabel ?? modelLabel)}</span>}
              {m.role === 'assistant' ? (
                <div className="assistant-card">
                  {m.reasoningMode && <small className="reasoning-result">{effortLineText(t, m.reasoningEffort, m.reasoningMode)}</small>}
                  {m.warning && <p className="msg-warning" role="status">{m.warning}</p>}
                  {(m.toolScope || m.skillScope) && <small className="tool-scope" title={t('chat.scope.title')}>{m.toolScope && t('chat.scope.using', { tools: m.toolScope === 'all tools' ? t('chat.scope.allTools') : m.toolScopeBoxes?.length ? toolScopeText(t, m.toolScopeBoxes) : m.toolScope })}{m.toolScope && m.skillScope && ' · '}{m.skillScope && t('chat.scope.skill', { name: m.skillScope })}</small>}
                  {m.routingDecision && <RoutingDetails decision={m.routingDecision} />}
                  {m.routeTarget && <RouteBadge target={m.routeTarget} />}
                  {m.routePending && onRouteDecision && <RoutePendingCard flag={m.routePending.flag} busy={m.routePending.busy}
                    onDecide={(choice, remember) => onRouteDecision(m.id, m.routePending!.id, choice, remember)} />}
                  {m.reasoning ? <ThinkingBlock text={m.reasoning} ms={m.reasoningMs} live={!!thinkingLive && !m.content} /> : null}
                  {m.toolCalls && m.toolCalls.length > 0 ? <ToolCalls calls={m.toolCalls} /> : null}
                  {/* #658: the reply ended after tool steps (supervision paused it, or it failed after
                      saving). Says what was saved, as a note, not as an error. */}
                  {m.paused && <p className="msg-warning msg-paused" role="status" data-testid="reply-paused">{pausedNoteText(t, m.paused, (n) => formatNumber(n, t.locale, 0))}</p>}
                  {m.coworkTask ? <CoworkTaskCard task={m.coworkTask} disabled={streaming || actionBusy}
                    onRetry={() => { const prompt = messages[i - 1]?.role === 'user' ? messages[i - 1].content : ''; if (prompt) onSend(prompt, { cowork: { repository: m.coworkTask!.repository } }); }} /> : null}
                  {m.error ? (
                    // Errors are our own strings, not model output, so they never render as Markdown.
                    // Text that streamed in before the failure is shown above the failure, marked incomplete (#1547).
                    // A legacy error reply with no `failure` has the sentence as its content: never partial (#1593).
                    <FailedReply partial={m.failure ? body : ''} failure={m.failure ?? body} canRetry={isLast} disabled={streaming || actionBusy}
                      onRetry={() => onRetry(chatId, m.id)} />
                  ) : body ? (
                    <div className="bubble">
                      {/* Model replies are Markdown. A bare <p> showed the raw
                          source (**bold**, list dashes) and collapsed every
                          newline, so multi-section answers arrived as one wall
                          of text. */}
                      <MarkdownPreview text={body} autolink />
                      {/* #1784: a reply stopped partway keeps its text, and says it was stopped, so it never
                          reads as a finished answer. Quiet, like the Stopped placeholder's sentence. Plain text,
                          no live region (#1794): it is saved with the chat and must not be re-announced on load. */}
                      {m.stopped && !(streaming && isLast) && (
                        <p className="msg-stopped" data-testid="reply-stopped">{t('chat.stopped.partial')}</p>
                      )}
                      {/* #1507: a reply the server saved partway (a reload or a cut connection) is marked, and
                          can be retried from its question or continued from where it stopped. */}
                      {/* #1784: a reply the person stopped shows only the Stopped note, never the interrupted one too. */}
                      {m.interrupted && !m.stopped && isLast && !streaming && (
                        <div className="msg-interrupted" role="status">
                          <p>{t('chat.interrupted.note')}</p>
                          <button className="msg-retry" onClick={() => onRetry(chatId, m.id)} disabled={streaming || actionBusy}>↻ {t('chat.interrupted.retry')}</button>
                          <button className="msg-continue" onClick={() => onSend(t('chat.interrupted.continuePrompt'))} disabled={streaming || actionBusy}>{t('chat.interrupted.continue')}</button>
                        </div>
                      )}
                    </div>
                  ) : (
                    streaming && isLast && !m.reasoning && (
                      <div className="bubble">
                        <span className="typing"><i /><i /><i /></span>
                      </div>
                    )
                  )}
                  {project && body && !m.error && m.sources && m.sources.length > 0 && (
                    <SourceChips sources={m.sources} files={project.files} onOpen={onOpenSource ? (file) => onOpenSource(project.id, file) : undefined} />
                  )}
                  {streaming && isLast && !m.error ? (
                    <>
                    {/* noevia#2115: the meta line below ticks, so it stays silent. This region says once that the turn waits:
                        its text is the same on every update, so a screen reader announces it when the wait starts, not on
                        each tick, and nothing takes focus. */}
                    <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">{m.processingStatusId === 'waitingForModel' ? t('chat.statusId.waitingForModel') : ''}</span>
                    <div className="msg-meta" aria-live="off">
                      <LiveTimer startedAt={streamStart.current} />
                      {m.reasoning && !m.content ? ` · ${t('chat.status.thinking')}` : ` · ${statusLineText(t, m.processingStatusId, m.processingStatus, m.processingStatusDetail) || t('chat.status.generating')}`}
                    </div>
                    </>
                  ) : (
                    !m.error && <MessageMeta stats={m.stats} />
                  )}
                  {/* Copy on every finished reply; Regenerate only on the last one, and never
                      while it (or anything else in this chat) is still streaming (#356). A last
                      reply that ended on a note with no text (paused, declined, or saved changes;
                      #667) keeps Regenerate: it re-runs with the record of saved changes and never
                      replays them (rerunBase). Copy needs text. */}
                  {(body || (m.paused && isLast && !m.coworkTask)) && !m.error && !(streaming && isLast) && (
                    <MessageActions
                      content={body}
                      canRegenerate={isLast && !m.coworkTask}
                      onRegenerate={() => onRegenerate(chatId, m.id)}
                      regenerateDisabled={streaming || actionBusy}
                    />
                  )}
                  {answerUser && answers > 1 && <VariantSwitch index={(answerUser.answer ?? 0) + 1} count={answers} disabled={streaming || actionBusy} label={t('chat.variant.answers')}
                    previousLabel={t('chat.variant.previousAnswer')} nextLabel={t('chat.variant.nextAnswer')}
                    onPrevious={() => onChooseAnswer?.(chatId, answerUser.id, (answerUser.answer ?? 0) - 1)} onNext={() => onChooseAnswer?.(chatId, answerUser.id, (answerUser.answer ?? 0) + 1)} />}
                </div>
              ) : (
                editingId === m.id ? (
                  <div className="msg-edit">
                    <textarea
                      value={editDraft}
                      autoFocus
                      rows={Math.min(12, editDraft.split('\n').length + 1)}
                      onChange={(e) => setEditDraft(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === 'Escape') { cancelEdit(m.id); return; }
                        if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) {
                          e.preventDefault();
                          const text = editDraft.trim();
                          if (!text) return;
                          setEditingId(null);
                          onEditMessage(chatId, m.id, text);
                        }
                      }}
                      aria-label={t('chat.edit.inputAria')}
                    />
                    <div className="msg-edit-actions">
                      <button
                        className="btn btn-primary"
                        onClick={() => {
                          const text = editDraft.trim();
                          if (!text) return;
                          setEditingId(null);
                          onEditMessage(chatId, m.id, text);
                        }}
                        disabled={streaming || !editDraft.trim()}
                      >
                        {t('chat.edit.save')}
                      </button>
                      <button className="btn btn-secondary" onClick={() => cancelEdit(m.id)}>{t('common.cancel')}</button>
                      <small>{t('chat.edit.note')}</small>
                    </div>
                  </div>
                ) : (
                  <>
                  <div className="msg-user-row">
                    <p style={{ whiteSpace: 'pre-wrap' }}>{m.content}</p>
                    <button
                      ref={(el) => { if (el) editTriggers.current.set(m.id, el); else editTriggers.current.delete(m.id); }}
                      className="msg-edit-btn"
                      onClick={() => { setEditingId(m.id); setEditDraft(m.content); }}
                      disabled={streaming || actionBusy || mode === 'cowork'}
                      title={mode === 'cowork' ? t('chat.edit.coworkTitle') : t('chat.edit.title')}
                      aria-label={t('chat.edit.aria')}
                    >
                      ✎ {t('chat.edit.button')}
                    </button>
                    {versions > 1 && <VariantSwitch index={(m.branch ?? 0) + 1} count={versions} disabled={streaming || actionBusy} label={t('chat.variant.versions')}
                      previousLabel={t('chat.variant.previousVersion')} nextLabel={t('chat.variant.nextVersion')}
                      onPrevious={() => onChooseVersion?.(chatId, m.id, (m.branch ?? 0) - 1)} onNext={() => onChooseVersion?.(chatId, m.id, (m.branch ?? 0) + 1)} />}
                  </div>
                  <FileChips names={m.files ?? []} label={t('chat.files.label')} className="msg-file-chips" />
                  </>
                )
              )}
            </div>
            {i === 0 && m.role === 'user' && frameRow}
            </Fragment>
          );
        })}
        {approvalElsewhere && (restoredApprovals?.length
          ? <div className="msg-restored-approval" data-testid="approval-restored"><ToolCalls calls={restoredApprovals} /></div>
          : <p className="msg-warning msg-elsewhere" role="status" data-testid="approval-elsewhere">{t('chat.approval.elsewhere')}</p>)}
      </div>

      {/* #1534: the pill is not part of the scrolling transcript, which would draw it over answer and
          bubble text as the content passes under it. It sits in a band of its own between the transcript
          and the composer, present only while the pill is shown. */}
      {jumpShown && (
        <div className="jump-band">
          <button type="button" className="jump-to-latest" onClick={follow} aria-label={t('chat.jumpToLatest')}>
            <Icon name="arrow-down" size={13} strokeWidth={2.25} />
            {t('chat.jumpToLatest')}
          </button>
        </div>
      )}

      <div className="composer" ref={composerBox}>
        <ChatContext key={chatId} chatId={chatId} projectId={project?.id || null} messages={messages} streaming={streaming} onBusy={setActionBusy}
          portalTo={phone ? (phoneSheet ? contextSlot : null) : undefined} />
        {phone ? (
          // #527: no separate mode row on a phone. The toggle sits in the composer; this slim line
          // only appears when the caption says something (the Cowork repository, or that a Cowork
          // turn will go as chat), and anchors the tool catalogue that the + menu opens.
          <div className="composer-mode-bar is-slim" data-caption={modeSwitch.caption}>
            <div className="composer-mode-row">
              {/* The plain chat line is hidden by the tier-1 rule; the live region itself stays put. */}
              <ModeCaption state={modeSwitch} disabled={streaming || actionBusy} onRepository={setRepository} />
              {catalogue}{skillPicker}
            </div>
            <ModeConfirm state={modeSwitch} />
          </div>
        ) : (
          <ComposerModeBar mode={mode} messageCount={messages.length} projectId={project?.id ?? null} disabled={streaming || actionBusy}
            access={coworkAccess} repository={repository} onRepository={setRepository} onModeChange={onModeChange} onOpenProjects={onOpenProjects}>
            {catalogue}{skillPicker}
          </ComposerModeBar>
        )}
        {linkMenuOpen && <div className="chat-link-anchor">
          {linkOptions.length
            ? <ul className="chat-link-menu overlay" role="listbox" id={`chat-link-${chatId}`} aria-label={t('composer.chatLinks')}>
              {linkOptions.map((c, i) => <li key={c.id} id={`chat-link-${chatId}-${i}`} role="option" aria-selected={i === Math.min(linkIndex, linkOptions.length - 1)}
                onMouseDown={(e) => { e.preventDefault(); chooseLink(c); }} onMouseEnter={() => setLinkIndex(i)}>
                <ShellIcon name="chat" size={15}/><span>{c.title}</span>
              </li>)}
            </ul>
            : <p className="chat-link-menu overlay is-empty" role="status">{t('composer.chatLinks.none')}</p>}
        </div>}
        <div className={`composer-inner chat-composer-inner pane${phone ? ' is-compact' : ''}`}>
          <ComposerTextarea
            ref={composerRef}
            aria-label={t('composer.message')}
            rows={phone ? 1 : 2}
            placeholder={t('composer.placeholder')}
            value={draft}
            disabled={streaming || actionBusy}
            onValue={onDraft}
            onSubmit={submit}
            onKeyIntercept={linkTargets ? onLinkKey : undefined}
            onSelect={linkTargets ? (e) => readLinkAt(e.currentTarget.value) : undefined}
            onBlur={linkTargets ? () => setLinkAt(null) : undefined}
            aria-activedescendant={linkMenuOpen && linkOptions.length ? `chat-link-${chatId}-${Math.min(linkIndex, linkOptions.length - 1)}` : undefined}
          />
          <ComposerActions chatOnly={!project} key={chatId} project={project || freeContext} disabled={streaming || actionBusy} onChanged={refreshContext} onModels={openModels} onBusy={setActionBusy} onStatus={showActionStatus} onImageAttached={onImageAttached} onSaved={noteSaved(chatId)} onEnsureProject={project ? undefined : ensureFreeContext}
            browseTools={toolsByHand ? { onOpen: () => setCatalogueOpen(true), count: turnBoxes.length } : undefined} />
          {phone && <ModeToggle state={modeSwitch} disabled={streaming || actionBusy} compact />}
          <ComposerModel label={modelLabel} onClick={openModels}
            compact={phone ? { thinking: chatConfig && thinkingAvailable ? thinkingLevelLabel(t, chatConfig.reasoningEffort) : null, live: streaming } : undefined} />
          {!phone && <ReasoningControl project={project || freeContext} disabled={streaming || actionBusy} onChanged={refreshContext} />}
          {streaming ? (
            <button className="send-btn glass is-primary is-press" onClick={() => { stopRequestedRef.current = true; onStop(); }} title={t('composer.stop')} aria-label={t('composer.stop')}>
              <span aria-hidden="true">&#9632;</span>
            </button>
          ) : (
            <button className="send-btn glass is-primary is-press" onClick={submit} disabled={!draft.trim() || actionBusy} title={t('composer.send')} aria-label={t('composer.send')}>
              <SendIcon />
            </button>
          )}
        </div>
        <FileChips names={attached} label={t('composer.attached.label')} className="composer-file-chips" />
        {actionStatus && <div className="composer-action-status" role="status">{actionStatus}</div>}
        <div className={`composer-hint${projectName ? '' : ' is-keyboard'}`}>
          {projectName ? t('composer.projectContext', { name: projectName }) : keyHint}
        </div>
        {messages.length === 0 && !project && recent && <section className="home-recents" aria-labelledby="home-recents-title">
          <h2 id="home-recents-title">{t('sidebar.recentChats')}</h2>
          {recent.length ? <ul>{recent.map((c) => <li key={c.id}><button onClick={() => onOpenRecent?.(c.id, c.projectId)}>
            <span className="home-recent-title">{c.title || t('common.newChat')}</span>
            <span className="home-recent-meta">{c.projectName ? `${c.projectName} · ` : ''}{c.updatedAt ? new Date(c.updatedAt).toLocaleDateString(appLocale(), { month: 'short', day: 'numeric' }) : ''}</span>
          </button></li>)}</ul> : <p className="home-recent-empty">{t('composer.noRecent')}</p>}
        </section>}
      </div>
    </main>
  );
}
