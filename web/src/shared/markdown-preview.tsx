import { Fragment, memo, useEffect, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import { readFrontmatter } from './diary-markdown';
import { useT } from './i18n';
import { MathSpan } from './MathSpan';
import { Icon } from './icons/Icon';
import { classifyImageSrc, imageHost } from './markdown-image';

// The Markdown renderer shared by every surface (chat replies, the Diary, Space pages, research reports).
// It was part of components/DiaryModal.tsx; the modal itself is classic-only.
// Only these schemes may become a clickable href. Model output is untrusted
// text: a `javascript:` (or `data:`) URL in a generated link would execute in
// the app's own origin if handed straight to an anchor, so anything else
// renders as plain text and keeps its URL visible.
const SAFE_LINK = /^(https?:|mailto:)/i;

/** A fenced block, rendered whole rather than one <pre> per line, with its
 *  language and a copy button. */
function CodeBlock({ code, lang, tools }: { code: string; lang: string; tools?: ReactNode }) {
  const t = useT();
  const [copied, setCopied] = useState(false);
  return (
    <div className="md-code">
      <div className="md-code-bar">
        <span>{lang || t('diary.markdown.plainText')}</span>
        {tools}
        <button
          type="button"
          onClick={() => {
            void navigator.clipboard?.writeText(code).then(
              () => { setCopied(true); setTimeout(() => setCopied(false), 1200); },
              () => undefined,
            );
          }}
        >
          {copied ? t('diary.markdown.copied') : t('diary.markdown.copy')}
        </button>
      </div>
      <pre><code>{code}</code></pre>
    </div>
  );
}

/** `![alt](src)`, rendered as a real `<img>` only for a source that cannot leave the server
 *  unasked (see `markdown-image.ts`). A remote source cannot be a click-to-load `<img>` either:
 *  the server's own CSP is `img-src 'self' data:` (server/index.cjs), so a remote `<img>` src is
 *  blocked by the browser even after the reader asks for it — loosening that policy would defeat
 *  the reason it exists. So a remote source instead opens as a real link, in a new tab, only on
 *  request; anything this renderer has no sanitiser for falls back to plain text, exactly like the
 *  link branch above it. */
function MarkdownImage({ alt, src, inlineImages = true }: { alt: string; src: string; inlineImages?: boolean }) {
  const t = useT();
  const kind = classifyImageSrc(src);
  if (kind === 'unsafe' || (kind === 'inline' && !inlineImages)) return <span>{alt || src} ({src})</span>;
  if (kind === 'inline') return <img className="md-image" src={src} alt={alt} loading="lazy" />;
  const host = imageHost(src);
  const label = alt || t('diary.markdown.image.alt');
  return (
    <a
      href={src}
      target="_blank"
      rel="noopener noreferrer nofollow"
      className="md-image-chip"
      aria-label={t('diary.markdown.image.ariaLabel', { alt: label, host })}
    >
      <Icon name="external-link" size={14} strokeWidth={1.75} />
      <span className="md-image-chip-text">
        <span className="md-image-chip-alt">{label}</span>
        <span className="md-image-chip-host">{host} · {t('diary.markdown.image.load')}</span>
      </span>
    </a>
  );
}

function splitRow(line: string): string[] {
  // Drop the leading and trailing pipe, then split. A trailing empty cell from
  // "| a | b |" is an artefact of the delimiter, not a column.
  return line.replace(/^\s*\|/, '').replace(/\|\s*$/, '').split('|').map((c) => c.trim());
}

/** #1598: inside a table cell, a `<br>` in a plain-text piece is a line break. Called on text that `inline` has
 *  already tokenised, so a code span is never split and bold, italic or a link label keeps its markers. */
function inCellBreaks(text: string, key: number, inCell: boolean): ReactNode {
  if (!inCell || !/<br\s*\/?>/i.test(text)) return text;
  return text.split(/<br\s*\/?>/i).map((piece, k) => <Fragment key={`${key}.${k}`}>{k > 0 && <br />}{piece}</Fragment>);
}

const TABLE_DIVIDER = /^\s*\|?\s*:?-{2,}:?\s*(\|\s*:?-{2,}:?\s*)*\|?\s*$/;

/** #431: one parsed list-item line — bulleted, ordered, or a GFM task ("- [ ]"/"- [x]"), keeping
 *  its own indent depth (raw leading-whitespace length) so a contiguous run of these can be
 *  rebuilt into a properly nested tree instead of one flat, indent-styled paragraph per line. */
type ListLine = { ordered: boolean; num?: string; task?: 'x' | ' '; indent: number; content: string };

function parseListLine(line: string): ListLine | null {
  // Ordered lists keep the model's own starting number (as an <ol start>) rather than restarting
  // at 1, which is what a real <ol> would otherwise do to a streamed, line-at-a-time render.
  const ordered = /^(\s*)(\d+)\. (.*)$/.exec(line);
  if (ordered) return { ordered: true, num: ordered[2], indent: ordered[1].length, content: ordered[3] };
  const bullet = /^(\s*)[-*+] (.*)$/.exec(line);
  if (bullet) {
    const task = /^\[( |x|X)\] (.*)$/.exec(bullet[2]);
    if (task) return { ordered: false, task: task[1].toLowerCase() === 'x' ? 'x' : ' ', indent: bullet[1].length, content: task[2] };
    return { ordered: false, indent: bullet[1].length, content: bullet[2] };
  }
  return null;
}

/** #431: rebuild a contiguous run of `ListLine`s (from `parseListLine`) into real, nested
 *  `<ul>`/`<ol>`/`<li>` — so a screen reader gets "list, N items" and per-item context instead of
 *  N unrelated paragraphs, while the visible result stays the same family of look (see the
 *  `.md-list`/`::marker`/`.md-task-box` rules in diary-tab.css). Deeper indentation nests a new
 *  list inside the previous item, exactly one level per call; a change of marker type (bullet vs.
 *  ordered) at the *same* indent ends the current list rather than mixing markers inside one — the
 *  same "start a new list" rule CommonMark uses. Streaming-safe: this is a pure function of the
 *  full current text on every render, same as the rest of this renderer, so a list that is still
 *  growing mid-stream just grows its last `<li>` — nothing here holds state across renders. */
function buildList(items: ListLine[], pos: number, indent: number, inline: (line: string) => ReactNode): [ReactNode, number] {
  const ordered = items[pos].ordered;
  const start = ordered ? Number(items[pos].num) : undefined;
  const lis: ReactNode[] = [];
  let i = pos;
  while (i < items.length && items[i].indent === indent && items[i].ordered === ordered) {
    const item = items[i];
    const key = i;
    i += 1;
    let nested: ReactNode = null;
    if (i < items.length && items[i].indent > indent) {
      const [node, next] = buildList(items, i, items[i].indent, inline);
      nested = node;
      i = next;
    }
    if (item.task !== undefined) {
      lis.push(
        <li key={key} className={`md-task${item.task === 'x' ? ' md-task-done' : ''}`}>
          <label className="md-task-label">
            {/* A real, disabled checkbox: assistive tech announces "checkbox, checked/not checked"
                for each item, not just a coloured span with a checkmark character (#431). */}
            <input type="checkbox" className="md-task-box" checked={item.task === 'x'} disabled readOnly />
            {inline(item.content)}
          </label>
          {nested}
        </li>,
      );
    } else {
      lis.push(<li key={key}>{inline(item.content)}{nested}</li>);
    }
  }
  const node = ordered
    ? <ol className="md-list" start={start}>{lis}</ol>
    : <ul className="md-list">{lis}</ul>;
  return [node, i];
}

const ESCAPED_HEADING_LINE = /^\\#{1,6}(?:[ \t]|\r?$)/;
// `<\!--` is how the sidecar escapes an xid opener; inside a bold/italic span it must still read as `<!--`.
const unescapeOpener = (text: string) => text.replace(/<\\!--/g, '<!--');

/** A bare http(s) URL in running text, as GitHub-flavoured Markdown autolinks it (#1474). The scheme is the
 *  only one allowed, so the href it becomes is never a javascript: or data: URL. */
const BARE_URL = 'https?:\\/\\/[^\\s<>\\[\\]"\'`]+';

/** The URL in a bare match, without the sentence punctuation or an unmatched closing bracket that followed
 *  it ("see https://example.net." links the address, and the full stop stays text). */
export function splitUrlTail(raw: string): { url: string; tail: string } {
  let end = raw.length;
  for (;;) {
    const ch = raw[end - 1];
    if (ch && /[.,;:!?]/.test(ch)) { end -= 1; continue; }
    if (ch === ')') {
      const head = raw.slice(0, end);
      const opens = head.split('(').length - 1, closes = head.split(')').length - 1;
      if (closes > opens) { end -= 1; continue; }
    }
    break;
  }
  return { url: raw.slice(0, end), tail: raw.slice(end) };
}

/** #1599: which edges of a wide table still have columns to scroll to, as a `data-more` value (space-separated,
 *  empty when the table fits). Half a pixel of slack keeps a sub-pixel rounding gap from counting as overflow. */
export function tableEdges(scrollLeft: number, clientWidth: number, scrollWidth: number): string {
  const more: string[] = [];
  if (scrollLeft > 0.5) more.push('start');
  if (scrollLeft + clientWidth < scrollWidth - 0.5) more.push('end');
  return more.join(' ');
}

/** #1599: a table in a box that scrolls sideways. The box takes keyboard focus, and its edge fades while
 *  there are columns beyond it, so a cut column reads as "more this way", not as a rendering error. */
function ScrollTable({ children }: { children: ReactNode }) {
  const t = useT();
  const box = useRef<HTMLDivElement>(null);
  const [more, setMore] = useState('');
  useEffect(() => {
    const el = box.current;
    if (!el) return undefined;
    const measure = () => setMore(tableEdges(el.scrollLeft, el.clientWidth, el.scrollWidth));
    measure();
    // The table grows while a reply streams in, and the box resizes with the column: watch both.
    const observer = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(measure);
    observer?.observe(el);
    if (el.firstElementChild) observer?.observe(el.firstElementChild);
    el.addEventListener('scroll', measure, { passive: true });
    return () => { observer?.disconnect(); el.removeEventListener('scroll', measure); };
  }, []);
  // The frame carries the focus ring (the box itself is masked at its edges, which would clip a ring drawn on it).
  // The box is a keyboard stop and a named region only while there is something to scroll to.
  return <div className="md-table-frame"><div ref={box} className="md-table-wrap" tabIndex={more ? 0 : undefined} role={more ? 'region' : undefined}
    aria-label={more ? t('diary.markdown.tableScroll') : undefined} data-more={more || undefined}>{children}</div></div>;
}

// Hoisted inline tokenizers for all 8 (hasWiki, strikethrough, autolink) combinations:
// zero `new RegExp()` allocations per render.
const BASE_TOKENS_PLAIN = /(\$\$[^$\n]+\$\$|\\\([^\n]{1,500}?\\\)|\$(?!\s)(?:\\.|[^$\\\n])+?(?<!\s)\$(?!\d)|\\\*\\\*(?:(?:Me|Assistant|Claude|Novie):\*\*)?|<\\!--|\*\*[^*]+\*\*|\*[^*\n]+\*|`[^`]+`|!\[[^\]]*\]\((?:[^()\s]|\([^()\s]*\))+\)|\[[^\]]+\]\((?:[^()\s]|\([^()\s]*\))+\))/g;
const BASE_TOKENS_WIKI = /(\$\$[^$\n]+\$\$|\\\([^\n]{1,500}?\\\)|\$(?!\s)(?:\\.|[^$\\\n])+?(?<!\s)\$(?!\d)|\\\*\\\*(?:(?:Me|Assistant|Claude|Novie):\*\*)?|<\\!--|\*\*[^*]+\*\*|\*[^*\n]+\*|`[^`]+`|\[\[[^\[\]\n]*\]\]|!\[[^\]]*\]\((?:[^()\s]|\([^()\s]*\))+\)|\[[^\]]+\]\((?:[^()\s]|\([^()\s]*\))+\))/g;

function buildInlineSplitter(hasWiki: boolean, strikethrough: boolean, autolink: boolean): RegExp {
  let source = (hasWiki ? BASE_TOKENS_WIKI : BASE_TOKENS_PLAIN).source;
  if (strikethrough) source = source.replace(/\)$/, () => '|~~[^~\\n]+~~)');
  if (autolink) source = source.replace(/\)$/, () => `|${BARE_URL})`);
  return new RegExp(source, 'g');
}

const INLINE_SPLITTERS: readonly RegExp[] = [
  buildInlineSplitter(false, false, false),
  buildInlineSplitter(false, false, true),
  buildInlineSplitter(false, true, false),
  buildInlineSplitter(false, true, true),
  buildInlineSplitter(true, false, false),
  buildInlineSplitter(true, false, true),
  buildInlineSplitter(true, true, false),
  buildInlineSplitter(true, true, true),
];

function getInlineSplitter(hasWiki: boolean, strikethrough: boolean, autolink: boolean): RegExp {
  return INLINE_SPLITTERS[(hasWiki ? 4 : 0) | (strikethrough ? 2 : 0) | (autolink ? 1 : 0)];
}

export type MarkdownBlockDescriptor =
  | { kind: 'code'; start: number; lang: string; code: string; raw: string }
  | { kind: 'math'; start: number; tex: string; raw: string }
  | { kind: 'table'; start: number; headLine: string; rowLines: string[]; raw: string }
  | { kind: 'heading'; start: number; level: 1 | 2 | 3 | 4 | 5 | 6; text: string; raw: string }
  | { kind: 'list'; start: number; lines: string[]; raw: string }
  | { kind: 'blockquote'; start: number; lines: string[]; raw: string }
  | { kind: 'hr'; start: number; raw: string }
  | { kind: 'escaped-heading'; start: number; text: string; raw: string }
  | { kind: 'paragraph'; start: number; text: string; raw: string }
  | { kind: 'space'; start: number; raw: string };

/** Split comment-stripped Markdown source into stable top-level blocks keyed by their `start` line index. */
export function splitMarkdownBlocks(source: string): MarkdownBlockDescriptor[] {
  const cleaned = source.includes('<!--') ? source.replace(/<!--[^]*?-->/g, '') : source;
  const lines = cleaned.split('\n');
  const blocks: MarkdownBlockDescriptor[] = [];

  for (let i = 0; i < lines.length; i += 1) {
    const start = i;
    const line = lines[i];

    // Fenced code, collected to the closing fence (or the end, so a block
    // still streaming renders as it arrives rather than vanishing).
    if (line.startsWith('```')) {
      const lang = line.slice(3).trim();
      const body: string[] = [];
      i += 1;
      while (i < lines.length && !lines[i].startsWith('```')) { body.push(lines[i]); i += 1; }
      const code = body.join('\n');
      blocks.push({ kind: 'code', start, lang, code, raw: `${lang}\n${code}` });
      continue;
    }

    // #1184: display math on its own lines, `$$ ... $$` or `\\[ ... \\]`, collected to the closer.
    const mathOpen = /^\s*(\$\$|\\\[)\s*$/.exec(line);
    if (mathOpen) {
      const closer = mathOpen[1] === '$$' ? '$$' : '\\]';
      let j = i + 1;
      const body: string[] = [];
      while (j < lines.length && lines[j].trim() !== closer && lines[j].trim() !== '' && !lines[j].startsWith('```')) { body.push(lines[j]); j += 1; }
      if (j < lines.length && lines[j].trim() === closer) {
        const tex = body.join('\n');
        blocks.push({ kind: 'math', start, tex, raw: tex });
        i = j;
        continue;
      }
    }

    // A GFM table: a pipe row followed by a divider row.
    if (line.includes('|') && i + 1 < lines.length && TABLE_DIVIDER.test(lines[i + 1]) && lines[i + 1].includes('-')) {
      const headLine = line;
      i += 2;
      const rowLines: string[] = [];
      while (i < lines.length && lines[i].includes('|') && lines[i].trim()) { rowLines.push(lines[i]); i += 1; }
      i -= 1;
      blocks.push({ kind: 'table', start, headLine, rowLines, raw: rowLines.length ? `${headLine}\n${rowLines.join('\n')}` : headLine });
      continue;
    }

    if (/^###### /.test(line)) { const text = line.slice(7); blocks.push({ kind: 'heading', start, level: 6, text, raw: `6\n${text}` }); continue; }
    if (/^##### /.test(line)) { const text = line.slice(6); blocks.push({ kind: 'heading', start, level: 5, text, raw: `5\n${text}` }); continue; }
    if (/^#### /.test(line)) { const text = line.slice(5); blocks.push({ kind: 'heading', start, level: 4, text, raw: `4\n${text}` }); continue; }
    if (/^### /.test(line)) { const text = line.slice(4); blocks.push({ kind: 'heading', start, level: 3, text, raw: `3\n${text}` }); continue; }
    if (/^## /.test(line)) { const text = line.slice(3); blocks.push({ kind: 'heading', start, level: 2, text, raw: `2\n${text}` }); continue; }
    if (/^# /.test(line)) { const text = line.slice(2); blocks.push({ kind: 'heading', start, level: 1, text, raw: `1\n${text}` }); continue; }

    // #431: contiguous run of bulleted, ordered, or task list-item lines.
    if (parseListLine(line)) {
      const listLines: string[] = [line];
      let j = i + 1;
      for (; j < lines.length; j += 1) {
        if (!parseListLine(lines[j])) break;
        listLines.push(lines[j]);
      }
      blocks.push({ kind: 'list', start, lines: listLines, raw: listLines.join('\n') });
      i = j - 1;
      continue;
    }

    // Consecutive `>`-prefixed lines are one quoted passage (#389).
    if (/^> /.test(line) || line === '>') {
      const quoted: string[] = [line === '>' ? '' : line.slice(2)];
      while (i + 1 < lines.length && (/^> /.test(lines[i + 1]) || lines[i + 1] === '>')) {
        i += 1;
        quoted.push(lines[i] === '>' ? '' : lines[i].slice(2));
      }
      blocks.push({ kind: 'blockquote', start, lines: quoted, raw: quoted.join('\n') });
      continue;
    }

    if (/^(\s*[-*_]){3,}\s*$/.test(line)) { blocks.push({ kind: 'hr', start, raw: line }); continue; }
    if (ESCAPED_HEADING_LINE.test(line)) { const text = line.slice(1); blocks.push({ kind: 'escaped-heading', start, text, raw: text }); continue; }
    if (line.trim()) { blocks.push({ kind: 'paragraph', start, text: line, raw: line }); }
    else { blocks.push({ kind: 'space', start, raw: '' }); }
  }

  return blocks;
}

type TranslateFn = ReturnType<typeof useT>;

type MarkdownBlockProps = {
  block: MarkdownBlockDescriptor;
  autolink: boolean;
  strikethrough: boolean;
  inlineImages: boolean;
  wikiLinkPlain: boolean;
  internalLink?: (href: string) => (() => void) | undefined;
  wikiLink?: (link: { target: string; heading: string | null; alias: string | null }) => (() => void) | { href: string; onClick: () => void } | undefined;
  codeTools?: (code: string, lang: string) => ReactNode;
  t: TranslateFn;
};

let markdownBlockRenderCount = 0;
/** Test instrumentation: reset the count of `MarkdownBlock` renders. */
export function resetMarkdownBlockRenderCount(): void { markdownBlockRenderCount = 0; }
/** Test instrumentation: read how many times `MarkdownBlock` has rendered. */
export function getMarkdownBlockRenderCount(): number { return markdownBlockRenderCount; }

function renderInline(
  line: string,
  inCell: boolean,
  props: Omit<MarkdownBlockProps, 'block' | 'codeTools'>,
): ReactNode {
  const { autolink, strikethrough, inlineImages, wikiLinkPlain, internalLink, wikiLink, t } = props;
  const splitter = getInlineSplitter(Boolean(wikiLink), strikethrough, autolink);
  const bold = (body: string, cellMode: boolean) => body.split(/(`[^`]+`)/).map((part, i) =>
    (i % 2 ? <code key={i}>{part.slice(1, -1)}</code> : <Fragment key={i}>{inCellBreaks(part, i, cellMode)}</Fragment>));
  return line.split(splitter).map((part, i) => {
    if (i % 2 === 0) return inCellBreaks(part, i, inCell);
    if (part.length > 2 && part.startsWith('$$') && part.endsWith('$$')) return <MathSpan key={i} tex={part.slice(2, -2)} display />;
    if (part.length > 4 && part.startsWith('\\(') && part.endsWith('\\)')) return <MathSpan key={i} tex={part.slice(2, -2)} />;
    if (part.length > 2 && part.startsWith('$') && part.endsWith('$')) return <MathSpan key={i} tex={part.slice(1, -1)} />;
    if (part.startsWith('\\*\\*')) return '**' + part.slice(4);
    if (part === '<\\!--') return '<!--';
    if (part.startsWith('**')) return <strong key={i}>{bold(unescapeOpener(part.slice(2, -2)), inCell)}</strong>;
    if (strikethrough && part.length > 4 && part.startsWith('~~') && part.endsWith('~~')) return <del key={i}>{renderInline(part.slice(2, -2), inCell, props)}</del>;
    if (part.startsWith('![')) {
      const split = part.indexOf('](');
      if (split !== -1 && part.endsWith(')')) {
        return <MarkdownImage key={i} alt={part.slice(2, split)} src={part.slice(split + 2, -1)} inlineImages={inlineImages} />;
      }
    }
    if (wikiLink && part.startsWith('[[') && part.endsWith(']]')) {
      const body = part.slice(2, -2);
      const bar = body.indexOf('|');
      const raw = bar === -1 ? body : body.slice(0, bar);
      const alias = bar === -1 ? null : body.slice(bar + 1).trim();
      const hash = raw.indexOf('#');
      const target = (hash === -1 ? raw : raw.slice(0, hash)).trim();
      const heading = hash === -1 ? null : raw.slice(hash + 1).trim() || null;
      const label = alias || (heading && !target ? heading : target) || part;
      const open = wikiLink({ target, heading, alias });
      if (open && typeof open === 'object' && typeof open.href === 'string' && open.href.startsWith('#/') && !/[\s\u0000-\u001f]/.test(open.href)) {
        return (
          <a
            key={i}
            href={open.href}
            className="diary-markdown-link"
            onClick={(e) => {
              if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) return;
              e.preventDefault();
              open.onClick();
            }}
          >
            {label}
          </a>
        );
      }
      return open
        ? <button key={i} type="button" className="diary-markdown-link" onClick={typeof open === 'function' ? open : open.onClick}>{label}</button>
        : wikiLinkPlain
          ? <span key={i} className="md-wikilink-plain">{label}</span>
          : <span key={i} className="diary-markdown-link-missing" title={t('diary.markdown.noFileOfThatName')}>{label}</span>;
    }
    if (part.startsWith('`')) return <code key={i}>{part.slice(1, -1)}</code>;
    if (part.startsWith('[')) {
      const split = part.indexOf('](');
      if (split !== -1 && part.endsWith(')')) {
        const label = part.slice(1, split);
        const href = part.slice(split + 2, -1);
        if (!SAFE_LINK.test(href)) {
          const open = internalLink?.(href);
          return open ? <button key={i} className="diary-markdown-link" onClick={open}>{label}</button> : <span key={i}>{label} ({href})</span>;
        }
        return <a key={i} href={href} target="_blank" rel="noopener noreferrer nofollow">{inCellBreaks(label, i, inCell)}</a>;
      }
    }
    if (autolink && /^https?:\/\//i.test(part)) {
      const { url, tail } = splitUrlTail(part);
      return <Fragment key={i}><a href={url} target="_blank" rel="noopener noreferrer nofollow">{url}</a>{tail}</Fragment>;
    }
    if (part.startsWith('*') && part.length > 2) return <em key={i}>{inCellBreaks(unescapeOpener(part.slice(1, -1)), i, inCell)}</em>;
    return inCellBreaks(part, i, inCell);
  });
}

function sameMarkdownBlock(prev: MarkdownBlockProps, next: MarkdownBlockProps): boolean {
  return prev.block.kind === next.block.kind
    && prev.block.start === next.block.start
    && prev.block.raw === next.block.raw
    && prev.autolink === next.autolink
    && prev.strikethrough === next.strikethrough
    && prev.inlineImages === next.inlineImages
    && prev.wikiLinkPlain === next.wikiLinkPlain
    && prev.internalLink === next.internalLink
    && prev.wikiLink === next.wikiLink
    && prev.codeTools === next.codeTools
    && prev.t === next.t;
}

const MarkdownBlock = memo(function MarkdownBlock(props: MarkdownBlockProps) {
  markdownBlockRenderCount += 1;
  const { block, codeTools } = props;
  const inline = (line: string, inCell = false) => renderInline(line, inCell, props);
  const cell = (text: string) => renderInline(text, true, props);

  switch (block.kind) {
    case 'code':
      return <CodeBlock code={block.code} lang={block.lang} tools={codeTools?.(block.code, block.lang)} />;
    case 'math':
      return <MathSpan tex={block.tex} display />;
    case 'table': {
      const head = splitRow(block.headLine);
      const rows = block.rowLines.map(splitRow);
      return (
        <ScrollTable>
          <table className="md-table">
            <thead><tr>{head.map((c, n) => <th key={n}>{cell(c)}</th>)}</tr></thead>
            <tbody>{rows.map((r, n) => (
              <tr key={n}>{head.map((_, c) => <td key={c}>{cell(r[c] ?? '')}</td>)}</tr>
            ))}</tbody>
          </table>
        </ScrollTable>
      );
    }
    case 'heading':
      if (block.level === 6) return <h6 className="md-h6-2">{inline(block.text)}</h6>;
      if (block.level === 5) return <h6>{inline(block.text)}</h6>;
      if (block.level === 4) return <h5>{inline(block.text)}</h5>;
      if (block.level === 3) return <h4>{inline(block.text)}</h4>;
      if (block.level === 2) return <h3>{inline(block.text)}</h3>;
      return <h2>{inline(block.text)}</h2>;
    case 'list': {
      const items: ListLine[] = [];
      for (const line of block.lines) {
        const parsed = parseListLine(line);
        if (parsed) items.push(parsed);
      }
      const nodes: ReactNode[] = [];
      let pos = 0;
      while (pos < items.length) {
        const [node, next] = buildList(items, pos, items[pos].indent, inline);
        nodes.push(<Fragment key={block.start + pos}>{node}</Fragment>);
        pos = next;
      }
      return <Fragment>{nodes}</Fragment>;
    }
    case 'blockquote':
      return (
        <blockquote>
          {block.lines.map((q, n) => <Fragment key={n}>{n > 0 && <br />}{inline(q)}</Fragment>)}
        </blockquote>
      );
    case 'hr':
      return <hr />;
    case 'escaped-heading':
      return <p>{inline(block.text)}</p>;
    case 'paragraph':
      return <p>{inline(block.text)}</p>;
    case 'space':
      return <div className="md-space" />;
  }
}, sameMarkdownBlock);

export const MarkdownPreview = memo(function MarkdownPreview({ text, internalLink, wikiLink, wikiLinkPlain = false, inlineImages = true, strikethrough = false, properties = false, autolink = false, codeTools }: {
  text: string;
  /** What a surface offers for a whole block of code, beside Copy (Novie's page: a walled preview). The code itself stays plain text here. */
  codeTools?: (code: string, lang: string) => ReactNode;
  /** #1474: chat replies link a bare http(s) URL; the Diary renders its text exactly as before. */
  autolink?: boolean;
  /** False for foreign note text: never auto-render even inline `data:` images. */
  inlineImages?: boolean;
  /** Opt-in `~~crossed out~~` rendering for surfaces that need it (e.g. Her notes); off by default so Chat and Diary stay unchanged. */
  strikethrough?: boolean;
  internalLink?: (href: string) => (() => void) | undefined;
  /** Obsidian-style `[[links]]`. Parsed only where a surface knows how to open one, so text
   *  that merely contains double brackets keeps rendering exactly as it did.
   *  Return `{ href, onClick }` (with a hash `#/...` href) to emit a real inline `<a>` link that
   *  wraps cleanly mid-line and works with screen readers, keyboard and long-press. */
  wikiLink?: (link: { target: string; heading: string | null; alias: string | null }) => (() => void) | { href: string; onClick: () => void } | undefined;
  /** When true, unresolved `[[links]]` render as plain text without a "no file of that name" tooltip (e.g. ambiguous titles). */
  wikiLinkPlain?: boolean;
  /** Show a leading YAML block as properties instead of as body text. Off by default: a chat
   *  message that opens with three dashes is not a note with properties. */
  properties?: boolean;
}) {
  const t = useT();
  const front = properties ? readFrontmatter(text) : null;
  const source = front ? text.slice(front.bodyStart) : text;
  const blocks = splitMarkdownBlocks(source);
  const out: ReactNode[] = [];
  if (front && (front.fields.length || front.unparsed.length)) {
    out.push(<dl className="markdown-properties" key="properties" aria-label={t('diary.markdown.properties')}>
      {front.fields.map((field, i) => <Fragment key={`${field.key}-${i}`}>
        <dt>{field.key}</dt>
        <dd>{field.values.length ? field.values.join(', ') : <span className="markdown-property-empty">{t('diary.markdown.empty')}</span>}</dd>
      </Fragment>)}
      {front.unparsed.map((line, i) => <Fragment key={`raw-${i}`}><dt/><dd><code>{line}</code></dd></Fragment>)}
    </dl>);
  }
  for (let b = 0; b < blocks.length; b += 1) {
    const block = blocks[b];
    const key = block.kind === 'table' ? `t${block.start}` : block.start;
    out.push(
      <MarkdownBlock
        key={key}
        block={block}
        autolink={autolink}
        strikethrough={strikethrough}
        inlineImages={inlineImages}
        wikiLinkPlain={wikiLinkPlain}
        internalLink={internalLink}
        wikiLink={wikiLink}
        codeTools={codeTools}
        t={t}
      />,
    );
  }
  return <div className="markdown-preview">{out}</div>;
});
