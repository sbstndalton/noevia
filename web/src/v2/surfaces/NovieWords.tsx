// What he can do with the words of the talk (surfaces/NovieChat.tsx): see when a message was written and copy it, and take a piece of her answer into the box as a quotation.
// Nothing of it shows until he points at a message, reaches it with the keyboard, taps it or selects words.
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type MouseEvent, type PointerEvent, type ReactNode, type RefObject } from 'react';
import { Check, Copy, Pencil, Quote as QuoteIcon, RotateCw } from 'lucide-react';
import type { Line } from '../data/novie-tab';
import { FloatingButton } from '../components/ui/floating-button';
import { dropHidden } from '../../shared/visible-controls';
import { useT } from '../i18n';
import { formatLongDay, formatTime } from '../i18n/format';
import '../i18n/common';
import '../i18n/novie';
import './novie-words.css';

type SaidLine = Extract<Line, { kind: 'said' }>;

/** One message, and under or beside it when it was and "Copy". With a finger one tap shows them and another one hides them. */
/** What can be done with his last message. */
export interface Redo { again: (() => void) | null; change: (() => void) | null }
export function Message({ line, children, after, tapped, redo }: { line: SaidLine; children: ReactNode; redo?: Redo; /** What stands between her message and its row. */ after?: ReactNode; /** He has opened or folded it by a tap: nothing else may move for it. */ tapped: (row: HTMLElement | null) => void }) {
  const [open, setOpen] = useState(false);
  const row = useRef<HTMLDivElement>(null), told = useRef(false);
  /** A finger that came down on words, with nothing selected: a tap that lets go of a selection is not one for this. */
  const finger = useRef(false);
  useLayoutEffect(() => { if (told.current) { told.current = false; tapped(open ? row.current : null); } }, [open, tapped]);
  const down = (e: PointerEvent) => { finger.current = e.pointerType !== 'mouse' && (window.getSelection()?.isCollapsed ?? true); };
  const tap = (e: MouseEvent) => {
    if (!finger.current || !(window.getSelection()?.isCollapsed ?? true)) return;
    if (e.target instanceof Element && e.target.closest('button, a, summary, input, label, video, audio')) return;
    told.current = true;
    setOpen(!open);
  };
  return (
    <div className="nt-msg" data-novie-message={line.id} data-who={line.who} data-open={open ? '' : undefined} onPointerDown={down} onClick={tap}>
      {children}
      {after}
      <Row ref={row} line={line} redo={redo} />
    </div>
  );
}

function Row({ line, redo, ref }: { line: SaidLine; redo?: Redo; ref: RefObject<HTMLDivElement | null> }) {
  const t = useT();
  const [copied, setCopied] = useState<'yes' | 'no' | null>(null);
  useEffect(() => {
    if (!copied) return undefined;
    const timer = window.setTimeout(() => setCopied(null), copied === 'yes' ? 1500 : 5000);
    return () => window.clearTimeout(timer);
  }, [copied]);
  const at = new Date(line.at);
  // As it was written: his plain words, her Markdown. What nobody can see in it stays here.
  const copy = async () => { try { await navigator.clipboard.writeText(dropHidden(line.text)); setCopied('yes'); } catch { setCopied('no'); } };
  return (
    <div ref={ref} className="nt-row" data-novie-row="" data-told={copied ?? undefined}>
      <time dateTime={line.at} title={`${formatLongDay(at, true)}, ${formatTime(at)}`}>{formatTime(at)}</time>
      {redo?.again && <button type="button" data-novie-again="" aria-label={t('novie.redo.again')} title={`${t('novie.redo.again')}. ${t('novie.redo.againHint')}`} onClick={redo.again}><RotateCw aria-hidden className="size-4" /></button>}
      {redo?.change && <button type="button" data-novie-change-last="" aria-label={t('novie.redo.changeLabel')} title={t('novie.redo.changeLabel')} onClick={redo.change}><Pencil aria-hidden className="size-4" /></button>}
      {line.text && <button type="button" data-novie-copy="" aria-label={t('novie.copy')} title={t('novie.copy')} onClick={() => void copy()}>{copied === 'yes' ? <Check aria-hidden className="size-4" /> : <Copy aria-hidden className="size-4" />}</button>}
      <span role="status" className={copied === 'no' ? undefined : 'sr-only'}>{copied && t(copied === 'yes' ? 'common.copied' : 'novie.copy.failed')}</span>
    </div>
  );
}

const BLOCK = /^(ADDRESS|ARTICLE|BLOCKQUOTE|DIV|DL|DT|DD|FIGURE|H[1-6]|HR|LI|OL|P|PRE|SECTION|TABLE|TR|UL)$/;
/** The page's own things among her words, which she hasn't written. A formula is there twice; the drawn one is left out. */
const NOT_HERS = 'button, .md-code-bar, .sr-only, .katex-html, annotation, svg, [data-novie-row]';

/** The number that stands before this line of a list, if the line is selected from its beginning. */
function numberOf(item: Element, range: Range): string {
  const list = item.parentElement;
  if (list?.nodeName !== 'OL') return '';
  const walk = item.ownerDocument.createTreeWalker(item, 4);
  let first = walk.nextNode();
  while (first && !first.nodeValue?.trim()) first = walk.nextNode();
  if (!first || range.comparePoint(first, first.nodeValue!.search(/\S/)) !== 0) return '';
  return `${(list as HTMLOListElement).start + [...list.children].filter((c) => c.nodeName === 'LI').indexOf(item)}. `;
}
/** What is selected of these words, as text: one line for each block, the numbers of a list with it, code as it stands. */
export function wordsIn(range: Range, root: Node): string {
  let out = '', gap = false, number = '';
  const visit = (node: Node, code: boolean): void => {
    if (!range.intersectsNode(node)) return;
    if (node.nodeType === 3) {
      const all = node.nodeValue ?? '', from = node === range.startContainer ? range.startOffset : 0, to = node === range.endContainer ? range.endOffset : all.length;
      let text = all.slice(from, to);
      if (!code) text = text.replace(/\s+/g, ' ');
      if (gap || !out) { if (!code) text = text.trimStart(); }
      if (!text) return;
      out += (gap && out ? '\n' : '') + number + text;
      gap = false; number = '';
      return;
    }
    if (node.nodeType !== 1 || (node as Element).matches(NOT_HERS)) return;
    const block = BLOCK.test(node.nodeName);
    if (block || node.nodeName === 'BR') gap = true;
    if (node.nodeName === 'LI') number = numberOf(node as Element, range);
    else if (/^T[DH]$/.test(node.nodeName) && out && !gap) out += ' ';
    node.childNodes.forEach((c) => visit(c, code || node.nodeName === 'PRE'));
    if (block) gap = true;
  };
  visit(root, false);
  return dropHidden(out).split('\n').map((l) => l.trimEnd()).join('\n').replace(/^\n+|\n+$/g, '');
}

/** The words selected in one answer of hers; '' for anything else. A triple click ends at the beginning of what follows: nothing of that is selected. */
export function selectedOfHers(selection: Selection | null, talk: Element): string {
  if (!selection || selection.isCollapsed || !selection.rangeCount) return '';
  const range = selection.getRangeAt(0);
  const touched = [...talk.querySelectorAll('.nt-col [data-novie-words], .nt-col .msg-u')].map((el) => ({ el, text: range.intersectsNode(el) ? wordsIn(range, el) : '' })).filter((x) => x.text);
  return touched.length === 1 && touched[0]!.el.matches('[data-novie-words]') ? touched[0]!.text : '';
}

/** What he had typed, then the quotation, then an empty line for his own words. */
export function quoteAfter(draft: string, words: string): string {
  const before = !draft || draft.endsWith('\n\n') ? draft : draft.endsWith('\n') ? `${draft}\n` : `${draft}\n\n`;
  return `${before}${words.split('\n').map((l) => (l ? `> ${l}` : '>')).join('\n')}\n\n`;
}

const theBox = () => { const box = document.querySelector<HTMLTextAreaElement>('[data-novie-box]'); return box && box.getClientRects().length > 0 ? box : null; };

/**
 * "Quote", while words of one answer are selected. With a mouse or the keyboard it stands at them. With a finger the phone has its own menu and handles there, so it stands above the
 * box, and the selecting itself is left to the phone.
 */
export function QuoteButton({ talk, foot, quote }: { talk: RefObject<HTMLElement | null>; foot: RefObject<HTMLElement | null>; quote: (words: string) => void }) {
  const t = useT();
  const [words, setWords] = useState('');
  const button = useRef<HTMLButtonElement>(null);
  const touch = useRef(false), down = useRef(false), pressing = useRef(false);
  const place = useCallback(() => {
    const el = button.current, view = talk.current?.getBoundingClientRect(), low = foot.current?.getBoundingClientRect();
    if (!el || !view || !low) return;
    const { offsetWidth: w, offsetHeight: h } = el, most = window.innerWidth - w - 8;
    if (touch.current) {
      const way = foot.current?.querySelector('button')?.getBoundingClientRect();
      el.style.left = `${Math.round((view.left + view.right - w) / 2)}px`;
      el.style.top = `${Math.round((way ? way.top : low.top) - h - 8)}px`;
      return;
    }
    const selection = window.getSelection(), at = selection?.rangeCount ? selection.getRangeAt(0).getBoundingClientRect?.() : undefined;
    if (!at) return;
    // Scrolled out of view, it waits there with them.
    el.style.visibility = at.bottom < view.top || at.top > low.top ? 'hidden' : '';
    const above = Math.max(at.top, view.top) - h - 6, below = Math.min(at.bottom, low.top) + 6;
    el.style.left = `${Math.round(Math.max(8, Math.min(at.left, most)))}px`;
    el.style.top = `${Math.round(above >= Math.max(view.top, 8) ? above : below + h + 8 <= low.top ? below : Math.max(view.top, 0) + 8)}px`;
  }, [talk, foot]);
  useLayoutEffect(place);
  useEffect(() => {
    let timer = 0;
    const look = () => { if (!pressing.current && !down.current) setWords(talk.current && theBox() ? selectedOfHers(window.getSelection(), talk.current) : ''); };
    const soon = (ms: number) => { window.clearTimeout(timer); timer = window.setTimeout(look, ms); };
    const onDown = (e: globalThis.PointerEvent) => {
      if (button.current?.contains(e.target as Node)) return;
      touch.current = e.pointerType !== 'mouse';
      down.current = !touch.current && e.button === 0;
    };
    const onUp = () => { if (down.current) { down.current = false; soon(0); } };
    // While a finger draws the selection it changes many times.
    const onChange = () => soon(touch.current ? 250 : 60);
    const onKey = (e: globalThis.KeyboardEvent) => {
      const el = button.current;
      // Behind a window that he has opened, the keys are the window's.
      if (!el || e.isComposing || e.defaultPrevented || el.closest('[aria-hidden="true"], [inert]')) return;
      if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); window.getSelection()?.removeAllRanges(); if (document.activeElement === el) talk.current?.focus({ preventScroll: true }); setWords(''); return; }
      // It is drawn at the end of the page: from the words the next step is here.
      if (e.key === 'Tab' && !e.shiftKey && !e.altKey && !e.ctrlKey && !e.metaKey && document.activeElement !== el && !(document.activeElement instanceof HTMLTextAreaElement)) { e.preventDefault(); el.focus({ preventScroll: true }); }
    };
    document.addEventListener('pointerdown', onDown, true);
    document.addEventListener('pointerup', onUp, true);
    document.addEventListener('pointercancel', onUp, true);
    document.addEventListener('selectionchange', onChange);
    document.addEventListener('keydown', onKey, true);
    document.addEventListener('scroll', place, true);
    window.addEventListener('resize', place);
    window.visualViewport?.addEventListener('resize', place);
    return () => {
      window.clearTimeout(timer);
      document.removeEventListener('pointerdown', onDown, true);
      document.removeEventListener('pointerup', onUp, true);
      document.removeEventListener('pointercancel', onUp, true);
      document.removeEventListener('selectionchange', onChange);
      document.removeEventListener('keydown', onKey, true);
      document.removeEventListener('scroll', place, true);
      window.removeEventListener('resize', place);
      window.visualViewport?.removeEventListener('resize', place);
    };
  }, [talk, place]);
  if (!words) return null;
  const letGo = () => { pressing.current = false; };
  return (
    // A press must not take the selection away before it is read (Safari does, on a phone).
    <FloatingButton ref={button} className="nt-quote" data-novie-quote="" onPointerDown={(e) => { e.preventDefault(); pressing.current = true; }} onPointerCancel={letGo} onPointerLeave={letGo} onMouseDown={(e) => e.preventDefault()}
      onClick={() => { letGo(); setWords(''); window.getSelection()?.removeAllRanges(); quote(words); }}>
      <QuoteIcon aria-hidden className="size-4" /> {t('novie.quote')}
    </FloatingButton>
  );
}

/** Puts it into the box, the cursor behind it. The focus comes at once: a phone opens its keyboard only for a press. */
export function quoteIntoBox(tab: { snapshot: () => { draft: string }; type: (draft: string) => void }, words: string): void {
  const text = quoteAfter(tab.snapshot().draft, words), box = theBox();
  tab.type(text);
  box?.focus({ preventScroll: true });
  requestAnimationFrame(() => { if (!box || box.value !== text) return; box.setSelectionRange(text.length, text.length); box.scrollTop = box.scrollHeight; });
}
