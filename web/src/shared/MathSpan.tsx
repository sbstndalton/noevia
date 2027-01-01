import { useEffect, useState } from 'react';

// #1184: LaTeX in chat replies. KaTeX is loaded on first use so it stays out of the main
// bundle; its CSS and fonts are bundled by Vite and served from this origin (CSP: 'self').
// `trust` stays off and `throwOnError` is off, so model output can't produce links/HTML and a
// bad expression degrades to its own source text.
type Katex = typeof import('katex').default;
let katexPromise: Promise<Katex> | null = null;
let katexLoaded: Katex | null = null;
const loadKatex = (): Promise<Katex> => (katexPromise ??= Promise.all([
  import('katex'),
  import('katex/dist/katex.min.css'),
]).then(([m]) => {
  katexLoaded = m.default;
  return m.default;
}));

// Bounds on what a model reply can ask the typesetter for (a huge \rule or macro expansion).
const MAX_TEX_CHARS = 5000;
const MAX_CACHE = 256;
const renderCache = new Map<string, string>();

function cacheKey(tex: string, display: boolean): string {
  return `${display ? '1' : '0'}:${tex}`;
}

function renderWithKatex(k: Katex, tex: string, display: boolean): string | null {
  const key = cacheKey(tex, display);
  const cached = renderCache.get(key);
  if (cached !== undefined) {
    renderCache.delete(key);
    renderCache.set(key, cached);
    return cached;
  }
  try {
    const rendered = k.renderToString(tex, {
      displayMode: display,
      throwOnError: true,
      trust: false,
      maxSize: 20,
      maxExpand: 200,
      output: 'htmlAndMathml',
    });
    if (renderCache.size >= MAX_CACHE) {
      const oldest = renderCache.keys().next().value;
      if (oldest !== undefined) renderCache.delete(oldest);
    }
    renderCache.set(key, rendered);
    return rendered;
  } catch {
    return null;
  }
}

function renderSync(tex: string, display: boolean): string | null {
  if (tex.length > MAX_TEX_CHARS) return null;
  const key = cacheKey(tex, display);
  const cached = renderCache.get(key);
  if (cached !== undefined) {
    renderCache.delete(key);
    renderCache.set(key, cached);
    return cached;
  }
  if (!katexLoaded) return null;
  return renderWithKatex(katexLoaded, tex, display);
}

export function MathSpan({ tex, display = false }: { tex: string; display?: boolean }) {
  const tooLong = tex.length > MAX_TEX_CHARS;
  const [html, setHtml] = useState<string | null>(() => (tooLong ? null : renderSync(tex, display)));
  useEffect(() => {
    if (tooLong) { setHtml(null); return undefined; }
    const sync = renderSync(tex, display);
    if (sync !== null) {
      setHtml((prev) => (prev === sync ? prev : sync));
      return undefined;
    }
    let live = true;
    setHtml(null);
    loadKatex().then((k) => {
      if (!live) return;
      const rendered = renderWithKatex(k, tex, display);
      if (rendered !== null) setHtml(rendered);
    }).catch(() => { /* chunk failed to load: keep the source text */ });
    return () => { live = false; };
  }, [tex, display, tooLong]);
  const Tag = 'span'; // a <div> would be invalid inside the <p> that holds inline text
  if (html === null) return <Tag className={display ? 'md-math md-math-display md-math-raw' : 'md-math md-math-raw'}>{display ? `$$${tex}$$` : `$${tex}$`}</Tag>;
  return <Tag className={display ? 'md-math md-math-display' : 'md-math'} data-math="rendered" dangerouslySetInnerHTML={{ __html: html }} />;
}
