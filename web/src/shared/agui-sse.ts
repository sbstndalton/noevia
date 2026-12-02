/**
 * Pure SSE frame parser and AG-UI event types for `/api/specialists/{id}/runs/{runId}/events`.
 * Uses fetch + ReadableStream (not EventSource) so credentials and CSRF behave like `src/shared/api.ts`.
 */

export interface SseFrame {
  id?: string;
  event?: string;
  data: string;
}

export interface AguiBaseEvent {
  type: string;
  timestamp?: number;
  [key: string]: unknown;
}

export interface AguiRunStarted extends AguiBaseEvent {
  type: 'RUN_STARTED';
  threadId: string;
  runId: string;
}

export interface AguiPausedResult {
  reason: 'supervision' | 'stopped' | 'declined' | 'sensitive' | string;
  applied: number;
  declined?: string[];
}

export interface AguiRunFinished extends AguiBaseEvent {
  type: 'RUN_FINISHED';
  threadId: string;
  runId: string;
  result?: { stopped?: boolean; paused?: AguiPausedResult; awaitingReply?: boolean };
}

export interface AguiRunError extends AguiBaseEvent {
  type: 'RUN_ERROR';
  message: string;
  code?: string;
}

export interface AguiTextMessageStart extends AguiBaseEvent {
  type: 'TEXT_MESSAGE_START';
  messageId: string;
  role: 'user' | 'assistant';
}

export interface AguiTextMessageContent extends AguiBaseEvent {
  type: 'TEXT_MESSAGE_CONTENT';
  messageId: string;
  delta: string;
}

export interface AguiTextMessageEnd extends AguiBaseEvent {
  type: 'TEXT_MESSAGE_END';
  messageId: string;
}

export interface AguiThinkingStart extends AguiBaseEvent {
  type: 'THINKING_START';
  title?: string;
}

export interface AguiThinkingEnd extends AguiBaseEvent {
  type: 'THINKING_END';
}

export interface AguiThinkingTextMessageContent extends AguiBaseEvent {
  type: 'THINKING_TEXT_MESSAGE_CONTENT';
  delta: string;
}

export interface AguiToolCallStart extends AguiBaseEvent {
  type: 'TOOL_CALL_START';
  toolCallId: string;
  toolCallName: string;
  parentMessageId?: string;
}

export interface AguiToolCallArgs extends AguiBaseEvent {
  type: 'TOOL_CALL_ARGS';
  toolCallId: string;
  delta: string;
}

export interface AguiToolCallEnd extends AguiBaseEvent {
  type: 'TOOL_CALL_END';
  toolCallId: string;
}

export interface AguiToolCallResult extends AguiBaseEvent {
  type: 'TOOL_CALL_RESULT';
  messageId: string;
  toolCallId: string;
  content: string;
  role: string;
}

export interface AguiInterrupt extends AguiBaseEvent {
  type: 'INTERRUPT';
  interruptId: string;
  toolCallId: string;
  toolCallName: string;
  reason: string;
  message?: string;
}

export interface AguiSpacePageSavedValue {
  pageId: string;
  spaceId: string;
  title: string;
  link: string;
}

export interface AguiCustom extends AguiBaseEvent {
  type: 'CUSTOM';
  name: string;
  value?: unknown;
}

export type AguiEvent =
  | AguiRunStarted
  | AguiRunFinished
  | AguiRunError
  | AguiTextMessageStart
  | AguiTextMessageContent
  | AguiTextMessageEnd
  | AguiThinkingStart
  | AguiThinkingEnd
  | AguiThinkingTextMessageContent
  | AguiToolCallStart
  | AguiToolCallArgs
  | AguiToolCallEnd
  | AguiToolCallResult
  | AguiInterrupt
  | AguiCustom
  | AguiBaseEvent;

function parseFieldValue(line: string, colonIdx: number): string {
  const raw = line.slice(colonIdx + 1);
  return raw.startsWith(' ') ? raw.slice(1) : raw;
}

function parseBlock(block: string): SseFrame | null {
  let id: string | undefined;
  let event: string | undefined;
  const dataLines: string[] = [];

  for (const line of block.split('\n')) {
    if (!line || line.startsWith(':')) continue;
    const colonIdx = line.indexOf(':');
    const field = colonIdx === -1 ? line : line.slice(0, colonIdx);
    const value = colonIdx === -1 ? '' : parseFieldValue(line, colonIdx);
    if (field === 'id') id = value;
    else if (field === 'event') event = value;
    else if (field === 'data') dataLines.push(value);
  }

  if (dataLines.length === 0) return null;
  const frame: SseFrame = { data: dataLines.join('\n') };
  if (id !== undefined) frame.id = id;
  if (event !== undefined) frame.event = event;
  return frame;
}

/**
 * Stateful SSE frame parser that handles arbitrary chunk boundaries (including split lines,
 * split multi-byte UTF-8 sequences, and `\r\n` / `\n` line endings).
 */
export function createSseParser() {
  const decoder = new TextDecoder();
  let buffer = '';

  function drain(flush: boolean): SseFrame[] {
    const normalized = buffer.replace(/\r\n/g, '\n').replace(/\r/g, '\n');
    const frames: SseFrame[] = [];
    let start = 0;
    for (;;) {
      const sep = normalized.indexOf('\n\n', start);
      if (sep === -1) break;
      const block = normalized.slice(start, sep);
      start = sep + 2;
      const frame = parseBlock(block);
      if (frame) frames.push(frame);
    }
    buffer = normalized.slice(start);
    if (flush && buffer.trim()) {
      const frame = parseBlock(buffer);
      if (frame) frames.push(frame);
      buffer = '';
    }
    return frames;
  }

  return {
    push(chunk: Uint8Array): SseFrame[] {
      buffer += decoder.decode(chunk, { stream: true });
      return drain(false);
    },
    finish(): SseFrame[] {
      buffer += decoder.decode();
      return drain(true);
    },
  };
}

export function parseAguiEvent(frame: SseFrame): AguiEvent | null {
  if (!frame.data) return null;
  try {
    const parsed: unknown = JSON.parse(frame.data);
    if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) return null;
    const obj = parsed as Record<string, unknown>;
    if (typeof obj.type !== 'string' || !obj.type) return null;
    return obj as AguiEvent;
  } catch {
    return null;
  }
}

export async function streamSseFrames(
  body: ReadableStream<Uint8Array>,
  onFrame: (frame: SseFrame) => void,
  signal?: AbortSignal,
): Promise<void> {
  const reader = body.getReader();
  const parser = createSseParser();
  const onAbort = () => { void reader.cancel().catch(() => {}); };
  signal?.addEventListener('abort', onAbort, { once: true });
  try {
    for (;;) {
      if (signal?.aborted) break;
      const { done, value } = await reader.read();
      if (signal?.aborted) break;
      if (done) {
        for (const frame of parser.finish()) {
          if (signal?.aborted) break;
          onFrame(frame);
        }
        break;
      }
      if (value) {
        for (const frame of parser.push(value)) {
          if (signal?.aborted) break;
          onFrame(frame);
        }
      }
    }
  } finally {
    signal?.removeEventListener('abort', onAbort);
    await reader.cancel().catch(() => {});
    reader.releaseLock();
  }
}
