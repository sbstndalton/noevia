'use strict';
// Shared by the project-tab tests (Research, Browser, Skills, Code): one project page in jsdom (through Vite SSR) with an in-memory server behind
// the fetch stub. jsdom is not a real browser: layout, focus rings and real network timing are not covered.
const { withDom, json } = require('./v2-dom-harness.cjs');

const PROJECT = { id: 'p1', name: 'Kitchen', goal: 'Meal plans', instructions: '', memories: [], files: [], chats: [], createdAt: 1, updatedAt: 1 };

/** Renders the project page (`#/projects/p1[/tab]`) for `role`. `routes(rel, method, body, requests)` answers the project-tab routes; the workspace and
 *  the feature switches are answered here. Returns what the test body returns. */
async function openProject(server, { role = 'admin', flags = {}, tab = '', project = {}, routes = () => undefined, shorten = true } = {}, fn) {
  const world = { project: { ...PROJECT, ...project }, flags };
  const handler = (rel, method, body, requests) => {
    if (rel === '/api/features') return { flags: world.flags };
    if (rel === '/api/workspace') return { projects: [world.project], freeChats: [] };
    const own = routes(rel, method, body, requests, world);
    if (own !== undefined) return own;
    if (rel.startsWith('/api/tool-approvals')) return { pending: [] };
    return undefined;
  };
  return withDom(server, { role, hash: `#/projects/p1${tab ? `/${tab}` : ''}`, handler }, async (d) => {
    (await d.ssr('/src/shared/request-cache.ts')).invalidateCached('noevia:features');
    if (shorten) { const { POLL } = await d.ssr('/src/v2/lib/poll.ts'); Object.assign(POLL, { baseMs: 25, fastMs: 20, maxMs: 60 }); }
    const { ProjectsSurface } = await d.ssr('/src/v2/surfaces/Projects.tsx');
    const { WorkspaceProvider } = await d.ssr('/src/v2/data/workspace.tsx');
    await d.mount(d.React.createElement(WorkspaceProvider, null, d.React.createElement(ProjectsSurface)));
    await d.settle(250);
    const press = (el) => d.act(async () => { el.dispatchEvent(new d.w.MouseEvent('mousedown', { bubbles: true, cancelable: true, button: 0 })); el.dispatchEvent(new d.w.MouseEvent('mouseup', { bubbles: true, button: 0 })); el.dispatchEvent(new d.w.MouseEvent('click', { bubbles: true })); });
    const tabs = () => d.qa('[role="tab"]').map((t) => t.textContent.trim());
    const openTab = async (name) => { await press(d.qa('[role="tab"]').find((t) => t.textContent.trim() === name)); await d.settle(150); };
    const button = (label) => d.qa('button').find((b) => b.textContent.trim() === label);
    const dialogButton = (label) => d.qa('[role="alertdialog"] button, [role="dialog"] button').find((b) => b.textContent.trim() === label);
    return fn({ ...d, world, press, tabs, openTab, button, dialogButton });
  });
}
const count = (requests, re, method) => requests.filter((r) => re.test(r.url) && (!method || r.method === method)).length;

module.exports = { openProject, count, json, PROJECT };
