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

test('a window that closes leaves the focus alone when its opener is covered, hidden or gone, or he is elsewhere', async () => {
  await withDom(server, {}, async (d) => {
    const { useFocusReturn } = await d.ssr('/src/v2/lib/focus-return.ts');
    const E = d.React.createElement;
    let focus;
    function Uses() { focus = useFocusReturn(); return null; }
    await d.mount(E('div', null, E(Uses), E('div', { id: 'page' }, E('button', { id: 'opens', 'aria-label': 'Tools' }, 'Tools')), E('input', { id: 'next' }), E('div', { id: 'over' })));
    const doc = d.w.document;
    const opener = d.q('#opens'); const page = d.q('#page'); const over = d.q('#over');
    /** Opened from the button and closed again; `between` happens after closing, before the next frame. */
    const cycle = async (between) => {
      opener.focus();
      focus.onOpenAutoFocus(new d.w.Event('open', { cancelable: true }));
      opener.blur();
      focus.onCloseAutoFocus(new d.w.Event('close', { cancelable: true }));
      between();
      await d.settle(60);
      return at(d);
    };
    assert.ok(await cycle(() => {}) === opener, 'as a rule it goes back');
    assert.ok(await cycle(() => d.q('#next').focus()) === d.q('#next'), 'he has moved it himself');
    for (const role of ['dialog', 'alertdialog', 'menu']) {
      assert.ok(await cycle(() => { over.innerHTML = `<div role="${role}" data-state="open"><button>In it</button></div>`; }) === doc.body, `another ${role} has opened`);
      over.innerHTML = '';
    }
    for (const how of ['hidden', 'inert', 'aria-hidden']) {
      assert.ok(await cycle(() => page.setAttribute(how, 'true')) === doc.body, `its page is ${how}`);
      page.removeAttribute(how);
    }
    // Gone and drawn anew: its twin, which must be something that takes a focus and can be seen.
    const twin = '<svg aria-label="Tools"></svg><span aria-label="Tools"></span><button hidden aria-label="Tools">1</button><button disabled aria-label="Tools">2</button>';
    assert.ok(await cycle(() => { opener.remove(); over.innerHTML = twin; }) === doc.body, 'no twin that takes a focus');
    page.append(opener);
    assert.ok(await cycle(() => { opener.remove(); over.innerHTML = `${twin}<button id="twin" aria-label="Tools">3</button>`; }) === d.q('#twin'), 'the twin that does');
    over.innerHTML = '';
    page.append(opener);
  });
});

test('a window opened from inside another gives the focus back inside that one', async () => {
  await withDom(server, {}, async (d) => {
    const { useFocusReturn } = await d.ssr('/src/v2/lib/focus-return.ts');
    const E = d.React.createElement;
    let focus;
    function Uses() { focus = useFocusReturn(); return null; }
    await d.mount(E('div', null, E(Uses), E('button', { id: 'behind' }, 'Behind'), E('div', { role: 'dialog', 'data-state': 'open' }, E('button', { id: 'inside' }, 'Inside'))));
    d.q('#behind').focus();
    d.q('#inside').focus();
    focus.onOpenAutoFocus(new d.w.Event('open', { cancelable: true }));
    d.q('#inside').blur();
    focus.onCloseAutoFocus(new d.w.Event('close', { cancelable: true }));
    await d.settle(60);
    assert.ok(at(d) === d.q('#inside'), `not behind it: ${at(d).outerHTML.slice(0, 80)}`);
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

test('a deleted project hands the focus to the card that takes its place, the last one to New project', async () => {
  const w = projectWorld();
  await withDom(server, { hash: '#/projects', handler: w.handler }, async (d) => {
    await mountProjects(d);
    await d.waitFor(() => actions(d, 'Cedar'), { what: 'the cards' });
    await choose(d, actions(d, 'Birch'), 'Delete project', 'Delete project');
    await d.waitFor(() => !actions(d, 'Birch') && at(d) === actions(d, 'Cedar'), { timeout: 4000, what: 'the focus on the card that moved up' });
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
