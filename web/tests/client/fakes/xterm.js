// A stand-in for @xterm/xterm and @xterm/addon-fit in jsdom (which has no canvas or layout): it keeps what is written as the host's text so a
// test can read it, counts resets, and lets a test type with `globalThis.__fakeXterm.type(text)`. Aliased in by v2-subscription-signin-334.test.cjs.
export class Terminal {
  constructor(options) {
    this.options = options;
    this.cols = 100;
    this.rows = 30;
    this.text = '';
    this.resets = 0;
    this.dataListeners = new Set();
    this.resizeListeners = new Set();
    globalThis.__fakeXterm = this;
  }
  loadAddon(addon) { addon.activate?.(this); }
  open(el) { this.el = el; el.setAttribute('data-fake-xterm', ''); }
  write(d) { this.text += d; if (this.el) this.el.textContent = this.text; }
  reset() { this.text = ''; this.resets += 1; if (this.el) this.el.textContent = ''; }
  focus() {}
  onData(fn) { this.dataListeners.add(fn); return { dispose: () => this.dataListeners.delete(fn) }; }
  onResize(fn) { this.resizeListeners.add(fn); return { dispose: () => this.resizeListeners.delete(fn) }; }
  type(d) { for (const fn of this.dataListeners) fn(d); }
  dispose() { this.disposed = true; if (globalThis.__fakeXterm === this) globalThis.__fakeXterm = null; }
}

export class FitAddon {
  activate() {}
  fit() {}
  dispose() {}
}
