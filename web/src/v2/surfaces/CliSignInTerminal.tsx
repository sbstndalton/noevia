// The sign-in terminal (xterm), in its own chunk: CliProviders.tsx loads it with lazyNamed the first time a sign-in sheet opens, so
// xterm and its stylesheet are not in the main bundle. It only draws what it is given and reports keystrokes, pastes and its size;
// it keeps nothing and logs nothing.
import { useEffect, useRef } from 'react';
import { Terminal } from '@xterm/xterm';
import { FitAddon } from '@xterm/addon-fit';
import '@xterm/xterm/css/xterm.css';
import { signInHref } from '../../shared/cli-providers-api';

export interface CliTerminalHandle {
  write: (d: string) => void;
  /** Clears the screen and scrollback (a replayed buffer starts from nothing). */
  reset: () => void;
  focus: () => void;
}

/** The theme from the page's own colour tokens, read where the terminal sits, so it follows light, dark and the theme families. */
function tokenTheme(el: HTMLElement) {
  const css = getComputedStyle(el);
  const v = (name: string) => css.getPropertyValue(name).trim() || undefined;
  return { background: v('--surface'), foreground: v('--text'), cursor: v('--text'), cursorAccent: v('--surface'), selectionBackground: v('--selected') };
}

export function CliSignInTerminal({ label, onReady, onData, onResize }: {
  label: string;
  onReady: (handle: CliTerminalHandle | null) => void;
  onData: (data: string) => void;
  onResize: (cols: number, rows: number) => void;
}) {
  const host = useRef<HTMLDivElement>(null);
  const cb = useRef({ onReady, onData, onResize });
  cb.current = { onReady, onData, onResize };

  useEffect(() => {
    const el = host.current;
    if (!el) return undefined;
    const css = getComputedStyle(el);
    const term = new Terminal({
      cursorBlink: true,
      fontFamily: css.getPropertyValue('--mono-font').trim() || 'monospace',
      fontSize: 13, // design-lint: allow type-scale — the terminal draws its own letters and takes a number in px only
      scrollback: 2000,
      theme: tokenTheme(el),
      // Program output can carry its own links (OSC 8). xterm opens any http(s) one by default, so they go through the same four-host check
      // as Open sign-in page: an allowed address opens in a new tab, any other does nothing (#335 review).
      linkHandler: { activate: (_event, uri) => { const href = signInHref(uri); if (href) window.open(href, '_blank', 'noopener,noreferrer'); } },
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(el);
    const refit = () => { try { fit.fit(); } catch { /* not laid out yet */ } };
    refit();
    const subs = [
      term.onData((d) => cb.current.onData(d)),
      term.onResize(({ cols, rows }) => cb.current.onResize(cols, rows)),
    ];
    const observer = new ResizeObserver(refit);
    observer.observe(el);
    cb.current.onReady({ write: (d) => term.write(d), reset: () => term.reset(), focus: () => term.focus() });
    cb.current.onResize(term.cols, term.rows);
    term.focus();
    return () => {
      observer.disconnect();
      for (const s of subs) s.dispose();
      cb.current.onReady(null);
      term.dispose();
    };
  }, []);

  return <div ref={host} role="group" aria-label={label} data-cli-terminal="" className="h-64 overflow-hidden rounded-md bg-surface p-2" />;
}
