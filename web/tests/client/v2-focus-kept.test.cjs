'use strict';
// The keyboard keeps its place (live check, 24 Dec 2026): a narrow sheet takes the focus from the page it covers; a deleted or archived project hands it to the next
// card; "Only active" keeps it when its heading moves; Tab goes round inside the phone's menu, so Escape still closes it. jsdom has no layout: the real Tab key, at
// 640 and 1280 px, is qa/v2-keyboard-focus.cjs. Synthetic data only.
if (!globalThis.DOMRect) { globalThis.DOMRect = class { constructor(x = 0, y = 0, w = 0, h = 0) { this.x = x; this.y = y; this.width = w; this.height = h; this.top = y; this.left = x; this.right = x + w; this.bottom = y + h; } }; }
const test = require('node:test');
const assert = require('node:assert/strict');
const { startServer, withDom } = require('./v2-dom-harness.cjs');

let server;
test.before(async () => { server = await startServer(); });
test.after(async () => { await server.close(); });

const now = Date.now();
const DAY = 86400000;
const key = (d, el, k, more = {}) => d.act(async () => { el.dispatchEvent(new d.w.KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true, ...more })); });
const at = (d) => d.w.document.activeElement;
const fresh = async (d) => (await d.ssr('/src/shared/request-cache.ts')).clearRequestCache();

test('a narrow sheet takes the focus itself, and a caller with a place of its own keeps it', async () => {
  await withDom(server, {}, async (d) => {
    const { Drawer, DrawerContent, DrawerTitle, DrawerDescription, DrawerTrigger } = await d.ssr('/src/v2/components/ui/drawer.tsx');
    const E = d.React.createElement;
    const sheet = (props) => E(Drawer, null, E(DrawerTrigger, null, 'Open it'), E(DrawerContent, props, E(DrawerTitle, null, 'Sheet'), E(DrawerDescription, null, 'Sheet'), E('input', { 'aria-label': 'Search' }), E('button', { id: 'own' }, 'Own')));
    await d.mount(E('div', null, E('button', null, 'Behind'), sheet({ key: 'a' })));
    const trigger = d.byText('button', 'Open it');
    trigger.focus();
    await d.click(trigger);
    const open = await d.waitFor(() => d.q('[data-slot="drawer-content"]'), { what: 'the sheet' });
    await d.waitFor(() => at(d) === open, { timeout: 3000, what: 'the focus on the sheet itself, not on its field' });
    assert.equal(open.getAttribute('aria-modal'), 'true');
    await d.mount(E('div', null, sheet({ key: 'b', onOpenAutoFocus: (e) => { e.preventDefault(); d.q('#own').focus(); } })));
    await d.click(d.byText('button', 'Open it'));
    await d.waitFor(() => d.q('#own') && at(d) === d.q('#own'), { timeout: 3000, what: 'the caller\'s own place' });
  });
});

test('a sheet opened by code gives the focus back to what opened it, unless he has gone on', async () => {
  await withDom(server, {}, async (d) => {
    const { Drawer, DrawerContent, DrawerTitle, DrawerDescription } = await d.ssr('/src/v2/components/ui/drawer.tsx');
    const E = d.React.createElement;
    function Page() {
      const [open, setOpen] = d.React.useState(false);
      const goesOn = d.React.useRef(false);
      // While it is open the sheet holds the focus: he can only go on once it closes.
      d.React.useEffect(() => { if (!open && goesOn.current) d.q('#next').focus(); }, [open]);
      return E('div', null, E('button', { id: 'opens', onClick: () => setOpen(true) }, 'Open it'), E('input', { id: 'next' }),
        E(Drawer, { open, onOpenChange: setOpen }, E(DrawerContent, null, E(DrawerTitle, null, 'Sheet'), E(DrawerDescription, null, 'Sheet'), E('button', { id: 'goes-on', onClick: () => { goesOn.current = true; setOpen(false); } }, 'Go on'))));
    }
    await d.mount(E(Page));
    const opener = d.q('#opens');
    const open = async () => { opener.focus(); await d.click(opener); return d.waitFor(() => { const s = d.q('[data-slot="drawer-content"][data-state="open"]'); return s && at(d) === s && s; }, { timeout: 3000, what: 'the focus in the sheet' }); };
    await key(d, await open(), 'Escape');
    await d.waitFor(() => at(d) === opener, { timeout: 4000, what: 'the focus on the button that opened it' });
    await open();
    await d.waitFor(() => d.q('#goes-on'), { what: 'its button' });
    await d.click(d.q('#goes-on'));
    await d.waitFor(() => !d.q('[data-slot="drawer-content"][data-state="open"]'), { what: 'the sheet to close' });
    await d.settle(600);
    assert.ok(at(d) === d.q('#next'), `the focus stays where he went: ${at(d).outerHTML.slice(0, 80)}`);
  });
});

test('a sheet opened by code: back within the window it was opened from, never to a text field under a finger, nor to what can\'t be seen', async () => {
  await withDom(server, {}, async (d) => {
    const { Drawer, DrawerContent, DrawerTitle, DrawerDescription } = await d.ssr('/src/v2/components/ui/drawer.tsx');
    const E = d.React.createElement;
    let setOpen;
    function Sheet() {
      const [open, set] = d.React.useState(false);
      setOpen = set;
      return E(Drawer, { open, onOpenChange: set }, E(DrawerContent, null, E(DrawerTitle, null, 'Sheet'), E(DrawerDescription, null, 'Sheet')));
    }
    await d.mount(E('div', null, E('div', { id: 'page' }, E('button', { id: 'opens' }, 'Open it'), E('textarea', { id: 'field' })), E('div', { id: 'over' }), E(Sheet)));
    const body = d.w.document.body; const over = d.q('#over'); const page = d.q('#page');
    const sheet = () => d.q('[data-slot="drawer-content"][data-state="open"]');
    /** Opened by code while the focus is on `from`, closed again; `first` happens just before. */
    const cycle = async (from, first = () => {}) => {
      from.focus();
      await d.act(async () => { setOpen(true); });
      await d.waitFor(() => sheet() && at(d) === sheet(), { timeout: 3000, what: 'the focus in the sheet' });
      first();
      await d.act(async () => { setOpen(false); });
      await d.waitFor(() => !sheet(), { timeout: 3000, what: 'the sheet to close' });
      await d.settle(600);
      return at(d);
    };
    const was = d.w.matchMedia;
    const finger = (on) => { d.w.matchMedia = (q) => (/coarse/.test(q) ? { matches: on, media: q, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} } : was.call(d.w, q)); global.matchMedia = d.w.matchMedia; };
    const globalWas = global.matchMedia;
    try {
      finger(true);
      assert.ok(await cycle(d.q('#opens')) === d.q('#opens'), 'a button gets it back');
      assert.ok(await cycle(d.q('#field')) === body, 'a text field would bring the keyboard up again');
      finger(false);
      assert.ok(await cycle(d.q('#field')) === d.q('#field'), 'with a keyboard on the desk he goes on writing');
    } finally { d.w.matchMedia = was; global.matchMedia = globalWas; }
    over.innerHTML = '<div role="dialog" data-state="open"><button id="inside">Inside</button></div>';
    assert.ok(await cycle(d.q('#inside')) === d.q('#inside'), 'inside the window it was opened from');
    over.innerHTML = '';
    assert.ok(await cycle(d.q('#opens'), () => { over.innerHTML = '<div role="alertdialog" data-state="open"><button>In it</button></div>'; }) === body, 'another window has opened over it');
    over.innerHTML = '';
    assert.ok(await cycle(d.q('#opens'), () => page.setAttribute('inert', '')) === body, 'its page can\'t be used');
  });
});

const projects = () => ['Alder', 'Birch', 'Cedar'].map((name, i) => ({ id: `p${i}`, name, goal: '', instructions: '', memories: [], files: [], chats: [], createdAt: 1, updatedAt: now - i * DAY }));
const projectWorld = () => {
  const w = { projects: projects() };
  w.handler = (rel, method, body) => {
    if (rel === '/api/workspace') return { projects: w.projects, freeChats: [] };
    const m = rel.match(/^\/api\/projects\/([^/]+)(\/config)?$/);
    if (m && method === 'DELETE') { w.projects = w.projects.filter((p) => p.id !== m[1]); return { ok: true }; }
    if (m && m[2]) { const p = w.projects.find((x) => x.id === m[1]); Object.assign(p, body); return { project: p, ...p }; }
    if (rel === '/api/features') return { flags: {} };
    return undefined;
  };
  return w;
};
const mountProjects = async (d) => {
  await fresh(d);
  const { ProjectsSurface } = await d.ssr('/src/v2/surfaces/Projects.tsx');
  const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
  const { TooltipProvider } = await d.ssr('/src/v2/components/ui/tooltip.tsx');
  const E = d.React.createElement;
  await d.mount(E(TooltipProvider, null, E(WorkspaceProvider, null, E('main', null, E(ProjectsSurface)))));
};
const actions = (d, name) => d.q(`button[aria-label="${name} actions"]`);
const choose = async (d, button, item, confirm) => {
  button.focus();
  await key(d, button, 'Enter');
  await d.click(await d.waitFor(() => d.byText('[role=menuitem]', item), { what: item }));
  await d.click(await d.waitFor(() => d.byText('[role=alertdialog] button', confirm), { what: `the question about ${item}` }));
};

/** A page with a window of its own in which a question is opened by code, as in Settings and in the phone's menu. */
async function nested(d) {
  const { Dialog, DialogContent, DialogTitle } = await d.ssr('/src/v2/components/ui/dialog.tsx'), { AlertDialog, AlertDialogContent, AlertDialogTitle, AlertDialogDescription, AlertDialogCancel } = await d.ssr('/src/v2/components/ui/alert-dialog.tsx');
  const E = d.React.createElement, set = {};
  function Page() {
    const [win, setWin] = d.React.useState(false), [ask, setAsk] = d.React.useState(false), [gone, setGone] = d.React.useState(false), [main, setMain] = d.React.useState(true);
    Object.assign(set, { win: setWin, ask: setAsk, gone: setGone, main: setMain });
    return E('div', null, main && E('main', null, E('h1', null, 'The page'), !gone && E('button', { id: 'outer', onClick: () => setWin(true) }, 'Settings'), E('textarea', { id: 'box' })),
      E(Dialog, { open: win, onOpenChange: setWin }, E(DialogContent, { 'aria-describedby': undefined }, E(DialogTitle, null, 'Settings'), !gone && E('button', { id: 'inner', 'aria-label': 'Forget it', onClick: () => setAsk(true) }, 'Forget'), E('input', { id: 'field' }))),
      E(AlertDialog, { open: ask, onOpenChange: setAsk }, E(AlertDialogContent, null, E(AlertDialogTitle, null, 'Sure?'), E(AlertDialogDescription, null, 'Really?'), E(AlertDialogCancel, null, 'Cancel'))));
  }
  await d.mount(E(Page));
  const question = () => d.q('[role=alertdialog]'), window_ = () => d.q('[role=dialog]');
  const comes = async (what, get) => { await d.waitFor(() => at(d) === get(), { timeout: 4000, what }).catch(() => { throw new Error(`${what}; it is at ${at(d).outerHTML.slice(0, 90)}`); }); };
  return { set, question, window_, comes, open: async () => { d.q('#outer').focus(); await d.click(d.q('#outer')); await d.waitFor(window_, { what: 'the window' }); await d.settle(60); }, ask: async (by = d.q('#inner')) => { by.focus(); await d.click(d.q('#inner')); await d.waitFor(question, { what: 'the question' }); await d.settle(60); },
    shut: async () => { await key(d, question(), 'Escape'); await d.waitFor(() => !question(), { what: 'the question to close' }); await d.settle(60); } };
}

test('a question opened inside a window gives the focus back inside that window, and the window gives it back to the page', async () => {
  await withDom(server, {}, async (d) => {
    const n = await nested(d);
    await n.open(); await n.ask(); await n.shut(); await n.comes('back on the button inside the window', () => d.q('#inner'));
    // The button went with what it stood for: the window itself, not the page behind it and not nowhere.
    await n.ask(); await d.act(async () => n.set.gone(true)); await n.shut(); await n.comes('on the window he is in', n.window_);
    await d.act(async () => n.set.gone(false)); await key(d, n.window_(), 'Escape'); await d.waitFor(() => !n.window_(), { what: 'the window to close' });
    await n.comes('nothing of where he was is left: the heading of the page', () => d.q('main h1'));
    assert.equal(at(d).getAttribute('tabindex'), '-1'); at(d).blur(); assert.equal(d.q('main h1').getAttribute('tabindex'), null, 'only lent');
  });
});

test('where the focus goes when nothing is left: the heading, or the main part, and never nowhere', async () => {
  await withDom(server, {}, async (d) => {
    const n = await nested(d);
    await n.open(); await n.ask(); await d.act(async () => { n.set.gone(true); n.set.win(false); }); await d.settle(60);
    await n.shut(); await n.comes('the heading: Tab goes on from the page', () => d.q('main h1'));
    d.q('main h1').remove(); await d.act(async () => n.set.gone(false)); await n.open(); await d.act(async () => n.set.gone(true)); await key(d, n.window_(), 'Escape'); await d.waitFor(() => !n.window_(), { what: 'the window to close' });
    await n.comes('no heading: the main part', () => d.q('main'));
  });
});

test('nothing of where he was is left and the heading is out of view: it takes the focus, and the page stays where he has it', async () => {
  await withDom(server, {}, async (d) => {
    const n = await nested(d), to = d.w.HTMLElement.prototype.focus, moved = [], h1 = d.q('main h1');
    d.w.innerHeight = 800; h1.getBoundingClientRect = () => ({ top: -900, bottom: -860, left: 0, right: 300, width: 300, height: 40 });
    d.w.HTMLElement.prototype.focus = function (o) { moved.push([this.tagName, !!o?.preventScroll]); return to.call(this, o); };
    try {
      // A file is deleted: the list is read again before the question closes, so its row and its button are gone.
      await n.open(); await d.act(async () => n.set.gone(true)); await key(d, n.window_(), 'Escape'); await d.waitFor(() => !n.window_(), { what: 'the window to close' });
      await n.comes('the heading', () => h1);
      assert.deepEqual(moved.filter(([x]) => x === 'H1'), [['H1', true]], 'the page is not moved for a place he never was at');
      h1.remove(); d.q('main').getBoundingClientRect = h1.getBoundingClientRect; moved.length = 0;
      await d.act(async () => n.set.gone(false)); await n.open(); await d.act(async () => n.set.gone(true)); await key(d, n.window_(), 'Escape'); await d.waitFor(() => !n.window_(), { what: 'the window to close' });
      await n.comes('the main part', () => d.q('main')); assert.deepEqual(moved.filter(([x]) => x === 'MAIN'), [['MAIN', true]]);
    } finally { d.w.HTMLElement.prototype.focus = to; }
  });
});

test('a button that answers a question is no twin: a new request with the same words gets no focus, and a key answers nothing', async () => {
  await withDom(server, {}, async (d) => {
    const n = await nested(d), doc = d.w.document;
    const put = (html) => { const x = doc.createElement('div'); x.innerHTML = html; doc.querySelector('main').append(x); return x; };
    for (const [what, html] of [['an assistant\'s run', '<button data-answers="" aria-label="Forget it" data-new="">Approve</button>'], ['a guarded one', '<button data-armed="" aria-label="Forget it" data-new="">Allow</button>'],
      ['anything in an open question', '<div data-approval="open"><button aria-label="Forget it" data-new="">Details</button></div>']]) {
      await n.open(); await n.ask(); const fresh = put(html);
      // The button he came from goes with its window; the new one has the same name.
      await d.act(async () => { n.set.gone(true); n.set.win(false); }); await d.settle(60); await n.shut();
      await n.comes(`${what}: the page, not the new request`, () => d.q('main h1'));
      assert.ok(at(d) !== fresh.querySelector('[data-new]'), what); fresh.remove(); await d.act(async () => n.set.gone(false));
    }
    // An ordinary twin still is one.
    await n.open(); await n.ask(); const twin = put('<button aria-label="Forget it" data-new="">Forget</button>');
    await d.act(async () => { n.set.gone(true); n.set.win(false); }); await d.settle(60); await n.shut(); await n.comes('the same button, drawn again', () => twin.querySelector('button')); twin.remove(); await d.act(async () => n.set.gone(false));
    // The first of that name can't be seen, and the second stands out of view: that one, and the page shows it.
    await n.open(); await n.ask(); const two = put('<div hidden><button aria-label="Forget it">Forget</button></div><button aria-label="Forget it" data-new="">Forget</button>').querySelector('[data-new]'), moved = [], to = two.focus;
    two.getBoundingClientRect = () => ({ top: 5000, bottom: 5040, left: 0, right: 40, width: 40, height: 40 }); two.focus = function (o) { moved.push(!!o?.preventScroll); return to.call(this, o); };
    await d.act(async () => { n.set.gone(true); n.set.win(false); }); await d.settle(60); await n.shut(); await n.comes('the second one', () => two); assert.deepEqual(moved, [false], 'it is brought into view');
  });
});

test('who writes goes on writing: a closing window takes the focus from no box, and gives it back to the box he wrote in', async () => {
  await withDom(server, {}, async (d) => {
    const n = await nested(d), box = d.q('#box');
    // He wrote, and pressed a button that leaves him the keyboard: the box had the focus all the time.
    box.focus(); await d.act(async () => { d.q('#outer').dispatchEvent(new d.w.MouseEvent('pointerdown', { bubbles: true })); n.set.win(true); }); await d.waitFor(n.window_, { what: 'the window' }); await d.settle(60);
    await key(d, n.window_(), 'Escape'); await d.waitFor(() => !n.window_(), { what: 'the window to close' }); await n.comes('back in the box he wrote in', () => box);
    // It closes by itself while he is in the box already.
    box.blur(); await n.open(); const to = d.w.HTMLElement.prototype.focus, asked = [];
    // Not before it is gone: an open window lets nobody out.
    await d.act(async () => { n.set.win(false); }); assert.ok(!n.window_(), 'gone'); box.focus(); d.w.HTMLElement.prototype.focus = function (...a) { asked.push(this.id || this.tagName); return to.apply(this, a); };
    try { await d.settle(200); } finally { d.w.HTMLElement.prototype.focus = to; }
    assert.ok(at(d) === box, `still in the box, not ${at(d).outerHTML.slice(0, 60)}`); assert.deepEqual(asked.filter((x) => x !== 'box'), [], 'and nothing else was tried');
  });
});

test('with a finger the focus goes to no text field of a window; the page is not moved for a place in view, and never while a question waits', async () => {
  await withDom(server, {}, async (d) => {
    const n = await nested(d), was = d.w.matchMedia, to = d.w.HTMLElement.prototype.focus, moved = [];
    d.w.matchMedia = (q) => ({ matches: /coarse/.test(q), addEventListener() {}, removeEventListener() {} });
    try {
      await n.open(); await n.ask(d.q('#field')); await n.shut(); await n.comes('the window, not its field', n.window_);
      d.w.HTMLElement.prototype.focus = function (o) { moved.push([this.id, !!o?.preventScroll]); return to.call(this, o); };
      const inner = d.q('#inner'), put = (top) => { inner.getBoundingClientRect = () => ({ top, bottom: top + 40, left: 0, right: 40, width: 40, height: 40 }); }, last = () => moved.filter(([id]) => id === 'inner').at(-1);
      d.w.innerHeight = 800; put(100); for (const x of [d.w.document.body, d.w.document.documentElement, n.window_()]) x.getBoundingClientRect = () => ({ top: 0, bottom: 800, left: 0, right: 1000, width: 1000, height: 800 });
      await n.ask(); await n.shut(); await n.comes('the button', () => inner); assert.deepEqual(last(), ['inner', true], 'in view: nothing moves');
      put(2000); await n.ask(); await n.shut(); await n.comes('the button', () => inner); assert.deepEqual(last(), ['inner', false], 'out of view: it is shown');
      const card = d.w.document.createElement('div'); card.setAttribute('data-approval', 'open'); d.w.document.body.append(card);
      await n.ask(); await n.shut(); await n.comes('the button', () => inner); assert.deepEqual(last(), ['inner', true], 'a question waits: nothing moves'); card.remove();
    } finally { d.w.matchMedia = was; d.w.HTMLElement.prototype.focus = to; }
  });
});

test('a deleted project hands the focus to the card that takes its place, the last one to New project', async () => {
  const w = projectWorld();
  await withDom(server, { hash: '#/projects', handler: w.handler }, async (d) => {
    await mountProjects(d);
    await d.waitFor(() => actions(d, 'Cedar'), { what: 'the cards' });
    // Not even for a moment on the page itself: a screen reader would read the heading out first.
    const page = []; d.w.document.addEventListener('focusin', (e) => { if (e.target.matches('main, h1, h2')) page.push(e.target.tagName); });
    await choose(d, actions(d, 'Birch'), 'Delete project', 'Delete project');
    await d.waitFor(() => !actions(d, 'Birch') && at(d) === actions(d, 'Cedar'), { timeout: 4000, what: 'the focus on the card that moved up' }); assert.deepEqual(page, [], 'and nowhere else on the way');
    await choose(d, actions(d, 'Cedar'), 'Delete project', 'Delete project');
    await d.waitFor(() => !actions(d, 'Cedar') && at(d) === actions(d, 'Alder'), { timeout: 4000, what: 'the focus on the card before the last' });
    await choose(d, actions(d, 'Alder'), 'Archive project', 'Archive project');
    await d.waitFor(() => !actions(d, 'Alder') && at(d) === d.q('[data-projects-new]'), { timeout: 4000, what: 'the focus on New project, with no card left' });
  });
});

test('a project deleted from its own page leaves the focus on New project in the list', async () => {
  const w = projectWorld();
  await withDom(server, { hash: '#/projects/p1', handler: w.handler }, async (d) => {
    await mountProjects(d);
    const own = await d.waitFor(() => d.q('button[aria-label="Project actions"]'), { what: 'the project page' });
    await choose(d, own, 'Delete project', 'Delete project');
    await d.waitFor(() => d.q('[data-projects-new]') && at(d) === d.q('[data-projects-new]'), { timeout: 4000, what: 'the focus on New project' });
    assert.equal(d.w.location.hash, '#/projects');
  });
});

test('while somebody knows a better place, the page itself never takes the focus, not even for a moment', async () => {
  await withDom(server, {}, async (d) => {
    const { focusAfterRemoval } = await d.ssr('/src/v2/lib/focus-return.ts'), n = await nested(d), card = d.w.document.createElement('div'), page = [];
    d.w.document.body.append(card); d.w.document.addEventListener('focusin', (e) => { if (e.target.matches('main, h1')) page.push(e.target.tagName); });
    // The question closes, the button it came from is gone, and what is deleted is still on the page.
    await n.open(); await n.ask(); await d.act(async () => { n.set.gone(true); n.set.win(false); }); await d.settle(60);
    focusAfterRemoval(card, () => d.q('#box')); await n.shut();
    assert.deepEqual(page, [], 'not the heading'); assert.ok(at(d) === d.w.document.body, 'it waits for the better place');
    card.remove(); await n.comes('the better place', () => d.q('#box')); assert.deepEqual(page, []);
  });
});

test('focus he has put somewhere himself is not taken away', async () => {
  await withDom(server, {}, async (d) => {
    const { focusAfterRemoval } = await d.ssr('/src/v2/lib/focus-return.ts');
    const E = d.React.createElement;
    await d.mount(E('div', null, E('button', { id: 'his' }, 'His'), E('button', { id: 'next' }, 'Next')));
    const gone = d.w.document.createElement('div');
    d.q('#his').focus();
    focusAfterRemoval(gone, () => d.q('#next'));
    await d.settle(120);
    assert.equal(at(d), d.q('#his'));
    d.q('#his').blur();
    focusAfterRemoval(gone, () => d.q('#next'));
    await d.settle(120);
    assert.equal(at(d), d.q('#next'));
  });
});

const CHATS = [{ id: 'c1', title: 'Harbour notes', pinned: true, updatedAt: now - 9 * DAY, createdAt: 1 }, { id: 'c2', title: 'Garden plan', updatedAt: now - 2000, createdAt: 1 }];
test('"Only active" keeps the focus on and off, also when the pinned chats go and its heading moves', async () => {
  await withDom(server, { hash: '#/chat', handler: (rel) => (rel === '/api/workspace' ? { projects: [], freeChats: CHATS } : rel === '/api/features' ? { flags: {} } : undefined) }, async (d) => {
    await fresh(d);
    const { RailList } = await d.ssr('/src/v2/shell/Rail.tsx');
    const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
    const { TooltipProvider } = await d.ssr('/src/v2/components/ui/tooltip.tsx');
    const E = d.React.createElement;
    await d.mount(E(TooltipProvider, null, E(WorkspaceProvider, null, E(RailList, { mode: 'chat', surface: 'chat', collapsed: false, rail: [{ id: 'recents', visible: true }], agentNav: {}, onNavigate() {} }))));
    const filter = () => d.q('[data-rail-section="chats"] button[aria-pressed]');
    await d.waitFor(() => d.q('[data-chat-row="c1"]') && filter(), { what: 'the list' });
    const before = filter();
    before.focus();
    await d.click(before);
    assert.equal(d.q('[data-chat-row="c1"]'), null, 'the pinned one is old');
    assert.notEqual(filter(), before, 'the heading did move, or this test shows nothing');
    assert.equal(filter().getAttribute('aria-pressed'), 'true');
    assert.equal(at(d), filter());
    await d.click(filter());
    assert.ok(d.q('[data-chat-row="c1"]'));
    assert.equal(at(d), filter());
    // Pressed without holding the focus (a finger, or a mouse in Safari): it is not pulled there.
    filter().blur();
    await d.click(filter());
    assert.equal(at(d), d.w.document.body);
  });
});

test('Tab goes round inside the phone\'s menu, both ways, and Escape still closes it', async () => {
  const handler = (rel) => (rel === '/api/workspace' ? { projects: [], freeChats: CHATS } : rel === '/api/features' ? { flags: {} } : rel.startsWith('/api/code/active') ? { tasks: [] } : undefined);
  await withDom(server, { hash: '#/chat', handler }, async (d) => {
    d.w.matchMedia = (q) => ({ matches: q === '(max-width: 767px)' || q === '(prefers-reduced-motion: reduce)', addEventListener() {}, removeEventListener() {} });
    // jsdom draws nothing; everything counts as visible, except what is hidden here on purpose.
    d.w.Element.prototype.getClientRects = function rects() { return this.closest('[data-test-hidden]') ? [] : [new globalThis.DOMRect(0, 0, 10, 10)]; };
    await fresh(d);
    const load = async (file, name) => (await d.ssr(`/src/v2/${file}`))[name];
    const providers = [await load('lib/unfinished.tsx', 'UnfinishedProvider'), await load('data/workspace.tsx', 'WorkspaceProvider'), await load('data/active-tasks.tsx', 'ActiveTasksProvider'), await load('data/agents-availability.tsx', 'AgentsAvailabilityProvider')];
    const E = d.React.createElement;
    await d.mount(providers.reduceRight((child, P) => E(P, null, child), E(await load('shell/AppShell.tsx', 'AppShell'))));
    const button = await d.waitFor(() => d.q('main [data-menu-button]'), { what: 'the menu button' });
    button.focus();
    await d.click(button);
    const menu = await d.waitFor(() => d.q('[role="dialog"][data-phone-menu]'), { what: 'the menu' });
    const close = d.q('[data-menu-close]');
    assert.equal(at(d), menu);
    await key(d, menu, 'Tab', { shiftKey: true });
    assert.equal(at(d), close, 'back from the menu itself is its last button');
    await key(d, close, 'Tab');
    const first = at(d);
    assert.ok(menu.contains(first) && first !== close && first !== menu, 'on from the last is the first');
    await key(d, first, 'Tab', { shiftKey: true });
    assert.equal(at(d), close, 'and back from the first is the last');
    first.setAttribute('data-test-hidden', '');
    await key(d, close, 'Tab');
    assert.notEqual(at(d), first, 'what is not drawn is no stop');
    await key(d, at(d), 'Escape');
    assert.equal(d.q('[role="dialog"][data-phone-menu]'), null);
    assert.equal(at(d), button);
  });
});

test('both answers of an assistant\'s run carry the mark', () => {
  const src = require('node:fs').readFileSync(require('node:path').join(__dirname, '../../src/v2/surfaces/Assistants.tsx'), 'utf8');
  assert.equal(src.match(/data-answers=""\n\s*aria-label=\{t\('spaces\.asst\.run\.(?:approve|decline)Aria'/g)?.length, 2);
});
