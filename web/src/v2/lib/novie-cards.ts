// Pure parser & validator for `noevia-card` fenced blocks in Novie's own messages (never his messages, quotes, Diary, or nested blocks).
// Reuses genui/schema.ts `validateSpecText` unchanged (strict validator, 16 KB cap, depth <= 32, duplicate keys, hidden chars, HTML,
// mixed script, role words, secret labels). Allows only the six display/local card types — never choices, confirm, or form.
// Zero DOM or React imports so standalone client tests can import this directly.
import { validateSpecText, type UiNode, type UiSpec } from '../genui/schema';
import { dropHidden } from '../../shared/visible-controls';

export const CARD_LANG = 'noevia-card';
export const MAX_CARDS_PER_MESSAGE = 4;
export const ALLOWED_CARD_TYPES = new Set<UiNode['type']>(['checklist', 'chart', 'table', 'progress', 'keyvalue', 'diagram']);
export type AllowedCardType = 'checklist' | 'chart' | 'table' | 'progress' | 'keyvalue' | 'diagram';

export type NoviePart =
  | { kind: 'md'; text: string }
  | { kind: 'card'; index: number; spec: UiSpec; hasChecklist: boolean; hash: string }
  | { kind: 'drawing'; hint: AllowedCardType | null }
  | { kind: 'plain'; text: string; partial?: boolean };

const OPEN_FENCE = /^([ ]{0,3})(`{3,}|~{3,})([^\r\n]*)$/;
const TYPE_HINT = /"type"\s*:\s*"(checklist|chart|table|progress|keyvalue|diagram)"/;
const FALLBACK_HINT = /"fallback"\s*:\s*"((?:\\.|[^"\\])*)"/;
const TITLE_HINT = /"title"\s*:\s*"((?:\\.|[^"\\])*)"/;
const STRIP_MEDIA_OR_DATA = /MEDIA:[^\s"']+|data:image\/[^\s"']+|data:[^,\s"']*;base64,[A-Za-z0-9+/=]+/gi;

const isAllowedSpec = (spec: UiSpec): boolean => spec.nodes.every((n) => ALLOWED_CARD_TYPES.has(n.type));

/** True if any string value inside a parsed JSON value holds a stripped/prohibited `MEDIA:` token or `data:` image/base64 URL. */
function holdsMediaOrData(value: unknown): boolean {
  const stack: unknown[] = [value];
  while (stack.length > 0) {
    const cur = stack.pop();
    if (typeof cur === 'string') {
      if (/MEDIA:|data:image\/|data:[^,\s]*;base64,/i.test(cur)) return true;
      continue;
    }
    if (cur && typeof cur === 'object') {
      for (const v of Object.values(cur as Record<string, unknown>)) stack.push(v);
    }
  }
  return false;
}

const cleanPlain = (s: string): string =>
  dropHidden(s)
    .replace(STRIP_MEDIA_OR_DATA, '')
    .replace(/[ \t]+\n/g, '\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim();

const unescapeJsonString = (raw: string): string => {
  try { return String(JSON.parse(`"${raw}"`)); } catch { return raw.replace(/\\n/g, '\n').replace(/\\"/g, '"').replace(/\\\\/g, '\\'); }
};

function hintOf(raw: string): AllowedCardType | null {
  const m = TYPE_HINT.exec(raw);
  return m ? (m[1] as AllowedCardType) : null;
}

function summarizeNode(n: Record<string, unknown>): { lines: string[]; hasBody: boolean } {
  const lines: string[] = [];
  if (typeof n.title === 'string' && n.title.trim()) lines.push(n.title.trim());
  if (typeof n.heading === 'string' && n.heading.trim()) lines.push(n.heading.trim());
  if (typeof n.prompt === 'string' && n.prompt.trim()) lines.push(n.prompt.trim());
  if (typeof n.question === 'string' && n.question.trim()) lines.push(n.question.trim());
  const headCount = lines.length;
  const t = n.type;
  if (t === 'checklist' && Array.isArray(n.items)) {
    for (const it of n.items as Record<string, unknown>[]) {
      if (it && typeof it.label === 'string') lines.push(`${it.checked === true ? '[x]' : '[ ]'} ${it.label}`);
    }
  } else if (t === 'table' && Array.isArray(n.columns) && Array.isArray(n.rows)) {
    const cols = (n.columns as Record<string, unknown>[]).map((c) => (typeof c?.label === 'string' ? c.label : '')).filter(Boolean);
    if (cols.length) lines.push(cols.join(' · '));
    for (const row of n.rows) {
      if (Array.isArray(row)) lines.push(row.map((c) => (typeof c === 'string' ? c : '')).join(' · '));
    }
  } else if (t === 'chart') {
    if (typeof n.summary === 'string' && n.summary.trim()) lines.push(n.summary.trim());
    else if (Array.isArray(n.points)) {
      const unit = typeof n.unit === 'string' && n.unit.trim() ? ` ${n.unit.trim()}` : '';
      for (const p of n.points as Record<string, unknown>[]) {
        if (p && typeof p.label === 'string' && typeof p.value === 'number' && Number.isFinite(p.value)) {
          lines.push(`${p.label}: ${p.value}${unit}`);
        }
      }
    }
  } else if (t === 'progress' && Array.isArray(n.steps)) {
    for (const s of n.steps as Record<string, unknown>[]) {
      if (s && typeof s.label === 'string') lines.push(typeof s.state === 'string' ? `${s.label} (${s.state})` : s.label);
    }
  } else if (t === 'keyvalue' && Array.isArray(n.rows)) {
    for (const r of n.rows as Record<string, unknown>[]) {
      if (r && typeof r.key === 'string') lines.push(`${r.key}: ${typeof r.value === 'string' ? r.value : ''}`);
    }
  } else if (t === 'diagram') {
    if (typeof n.summary === 'string' && n.summary.trim()) lines.push(n.summary.trim());
    if (Array.isArray(n.nodes)) {
      const labels = new Map<string, string>();
      for (const nd of n.nodes as Record<string, unknown>[]) {
        if (nd && typeof nd.id === 'string' && typeof nd.label === 'string') labels.set(nd.id, nd.label);
      }
      if (!n.summary && labels.size) lines.push([...labels.values()].join(', '));
      if (Array.isArray(n.edges)) {
        for (const e of n.edges as Record<string, unknown>[]) {
          if (e && typeof e.from === 'string' && typeof e.to === 'string') {
            const from = labels.get(e.from) ?? e.from;
            const to = labels.get(e.to) ?? e.to;
            lines.push(`${from} → ${to}${typeof e.label === 'string' && e.label.trim() ? `: ${e.label.trim()}` : ''}`);
          }
        }
      }
    }
  } else if (t === 'choices' && Array.isArray(n.options)) {
    for (const o of n.options as Record<string, unknown>[]) {
      if (o && typeof o.label === 'string') lines.push(`- ${o.label}`);
    }
  } else if (t === 'confirm' && Array.isArray(n.rows)) {
    for (const r of n.rows as Record<string, unknown>[]) {
      if (r && typeof r.key === 'string') lines.push(`${r.key}: ${typeof r.value === 'string' ? r.value : ''}`);
    }
  } else if (t === 'form' && Array.isArray(n.fields)) {
    for (const f of n.fields as Record<string, unknown>[]) {
      if (f && typeof f.label === 'string') lines.push(`- ${f.label}`);
    }
  }
  return { lines, hasBody: lines.length > headCount };
}

/** Short deterministic FNV-1a (two 32-bit lanes = 16 hex chars) hash over the day, card position, and canonical validated spec JSON.
 *  Keeps checklist ticks stable when a fresh `reply-<run>` becomes `m_…` from history, separates identical lists across days, and keeps
 *  different lists in asides separate — without storing any words of the card. */
export function cardTickKey(spec: UiSpec, index: number, at?: string): string {
  const day = typeof at === 'string' && !Number.isNaN(Date.parse(at)) ? new Date(at).toISOString().slice(0, 10) : 'undated';
  const input = `${day}\n${index}\n${JSON.stringify(spec)}`;
  let h1 = 0x811c9dc5;
  let h2 = 0x9e3779b9;
  for (let i = 0; i < input.length; i += 1) {
    const c = input.charCodeAt(i);
    h1 = Math.imul(h1 ^ c, 0x01000193);
    h2 = Math.imul(h2 ^ (c + i), 0x85ebca6b);
  }
  const hex = `${(h1 >>> 0).toString(16).padStart(8, '0')}${(h2 >>> 0).toString(16).padStart(8, '0')}`;
  return `novie:${day}:c${index}:${hex}`;
}

/** Readable plain text for any `noevia-card` block (valid, disallowed, invalid, over-cap, or cut). Never returns raw JSON.
 *  `complete`: true when the whole fallback was read or every node yielded body lines beyond titles; false when JSON could not be read or only titles remained. */
export function cardPlainInfo(raw: string, spec?: UiSpec): { text: string; complete: boolean } {
  if (spec) {
    if (spec.fallback) {
      const cleaned = cleanPlain(spec.fallback);
      if (cleaned) return { text: cleaned, complete: true };
    }
    const parts = spec.nodes.map((n) => summarizeNode(n as unknown as Record<string, unknown>));
    const out = cleanPlain(parts.flatMap((p) => p.lines).join('\n'));
    if (out) return { text: out, complete: parts.length > 0 && parts.every((p) => p.hasBody) };
  }
  try {
    const parsed = JSON.parse(raw) as unknown;
    if (parsed && typeof parsed === 'object' && !Array.isArray(parsed)) {
      const obj = parsed as Record<string, unknown>;
      if (typeof obj.fallback === 'string') {
        const fb = cleanPlain(obj.fallback);
        if (fb) return { text: fb, complete: true };
      }
      const list = Array.isArray(obj.nodes) ? obj.nodes : obj.root && typeof obj.root === 'object' ? [obj.root] : [];
      const parts = list
        .filter((x): x is Record<string, unknown> => Boolean(x && typeof x === 'object' && !Array.isArray(x)))
        .map((n) => summarizeNode(n));
      const out = cleanPlain(parts.flatMap((p) => p.lines).join('\n'));
      if (out) return { text: out, complete: parts.length > 0 && parts.every((p) => p.hasBody) };
    }
  } catch {
    // Broken or truncated JSON: try safely extracting `fallback` or `title` strings only — never raw JSON.
  }
  const fbMatch = FALLBACK_HINT.exec(raw);
  if (fbMatch) {
    const fb = cleanPlain(unescapeJsonString(fbMatch[1]!));
    if (fb) return { text: fb, complete: false };
  }
  const titleMatch = TITLE_HINT.exec(raw);
  if (titleMatch) {
    const title = cleanPlain(unescapeJsonString(titleMatch[1]!));
    if (title) return { text: title, complete: false };
  }
  return { text: '', complete: false };
}

export function cardPlainText(raw: string, spec?: UiSpec): string {
  return cardPlainInfo(raw, spec).text;
}

const isClosingFence = (line: string, char: string, minLen: number): boolean => {
  const m = /^[ ]{0,3}(`{3,}|~{3,})[ \t]*$/.exec(line);
  return Boolean(m && m[1]![0] === char && m[1]!.length >= minLen);
};

/** Splits a message of Novie's into Markdown prose and top-level `noevia-card` blocks.
 *  Ignores cards nested inside other fenced code blocks or inside `>` blockquotes. */
export function parseNovieCards(text: string, opts: { streaming?: boolean; cut?: boolean; at?: string } = {}): NoviePart[] {
  if (!text || !text.includes(CARD_LANG)) return text ? [{ kind: 'md', text }] : [];
  const lines = text.split('\n');
  const parts: NoviePart[] = [];
  let mdLines: string[] = [];
  let outerFence: { char: string; len: number } | null = null;
  let cardFence: { char: string; len: number; lines: string[] } | null = null;
  let cardCount = 0;

  const flushMd = () => {
    if (!mdLines.length) return;
    const chunk = mdLines.join('\n');
    if (chunk.trim()) parts.push({ kind: 'md', text: chunk });
    mdLines = [];
  };

  const emitPlain = (raw: string, spec?: UiSpec) => {
    const info = cardPlainInfo(raw, spec);
    parts.push({ kind: 'plain', text: info.text, ...(!info.complete ? { partial: true } : {}) });
  };

  const emitCard = (raw: string, closed: boolean) => {
    if (opts.streaming) {
      parts.push({ kind: 'drawing', hint: hintOf(raw) });
      return;
    }
    if (!closed || opts.cut) {
      emitPlain(raw);
      return;
    }
    if (cardCount >= MAX_CARDS_PER_MESSAGE) {
      emitPlain(raw);
      return;
    }
    cardCount += 1;
    let parsed: unknown;
    try { parsed = JSON.parse(raw); } catch { parsed = undefined; }
    if (parsed !== undefined && holdsMediaOrData(parsed)) {
      emitPlain(raw);
      return;
    }
    const res = validateSpecText(raw, { experimental: false });
    if (!res.ok || !isAllowedSpec(res.spec)) {
      emitPlain(raw, res.ok ? res.spec : undefined);
      return;
    }
    const hasChecklist = res.spec.nodes.some((n) => n.type === 'checklist');
    const index = cardCount - 1;
    parts.push({ kind: 'card', index, spec: res.spec, hasChecklist, hash: cardTickKey(res.spec, index, opts.at) });
  };

  for (const line of lines) {
    if (cardFence) {
      if (isClosingFence(line, cardFence.char, cardFence.len)) {
        emitCard(cardFence.lines.join('\n'), true);
        cardFence = null;
      } else {
        cardFence.lines.push(line);
      }
      continue;
    }
    if (outerFence) {
      mdLines.push(line);
      if (isClosingFence(line, outerFence.char, outerFence.len)) outerFence = null;
      continue;
    }
    const open = OPEN_FENCE.exec(line);
    if (open) {
      const marker = open[2]!;
      const info = (open[3] ?? '').trim();
      // Per CommonMark, an opening backtick fence cannot have backticks in the rest of the line (so ```one line``` stays inline code).
      if (marker[0] === '`' && info.includes('`')) {
        mdLines.push(line);
        continue;
      }
      const firstToken = info.split(/\s+/)[0] ?? '';
      if (firstToken === CARD_LANG) {
        flushMd();
        cardFence = { char: marker[0]!, len: marker.length, lines: [] };
        continue;
      }
      outerFence = { char: marker[0]!, len: marker.length };
      mdLines.push(line);
      continue;
    }
    mdLines.push(line);
  }

  if (cardFence) emitCard(cardFence.lines.join('\n'), false);
  flushMd();
  return parts;
}

/** Plain text representation of a message of Novie's for Copy, Quote, and screen-reader export. Never contains raw `noevia-card` JSON. */
export function novieMessagePlainText(text: string, badCardText = 'This card couldn’t be shown.'): string {
  if (!text || !text.includes(CARD_LANG)) return dropHidden(text);
  const parts = parseNovieCards(text, { streaming: false });
  return dropHidden(
    parts
      .map((p) => {
        if (p.kind === 'md') return p.text.trim();
        if (p.kind === 'card') return cardPlainText('', p.spec) || badCardText;
        if (p.kind === 'plain') return p.text || badCardText;
        return '';
      })
      .filter(Boolean)
      .join('\n\n'),
  );
}
