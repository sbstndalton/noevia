'use strict';
// Focused client test for L16 (r1/l16-logo-fade):
// Mounts the real <NextLogo> component and drives all 8 combinations of (working, needs, ready)
// through the real stores (tellHer, tellNavTasks, setTaskLights).
// Verifies:
//   - All 3 <g class="nx-lit-*"> SVG groups exist from mount (even when all 3 lights are off)
//   - Exact same 3 DOM node references (===) across all 8 state combinations (no remount!)
//   - Remount occurs ONLY when resolution level changes (e.g. 34px 'l' -> 20px 'xs')
//   - data-lit attribute reflects the exact combination
const test = require('node:test');
const assert = require('node:assert/strict');
const { withDom, startServer } = require('./v2-dom-harness.cjs');

const tick = (n = 1) => new Promise((r) => { const step = (i) => (i <= 0 ? r() : setTimeout(() => step(i - 1), 0)); step(n); });

const COMBOS = [
  [false, false, false],
  [true, false, false],
  [true, true, false],
  [true, true, true],
  [false, true, true],
  [false, false, true],
  [true, false, true],
  [false, true, false],
  [false, false, false],
];

test('r1-L16: NextLogo preserves the exact 3 <g class="nx-lit-*"> DOM nodes across all 8 state combinations and only remounts on resolution change', async () => {
  const server = await startServer();
  try {
    await withDom(server, {}, async (d) => {
      const { NextLogo } = await d.ssr('/src/v2/next/NextLogo.tsx');
      const { SessionContext } = await d.ssr('/src/v2/data/session.tsx');
      const { tellHer } = await d.ssr('/src/v2/data/novie-mood.ts');
      const { tellNavTasks } = await d.ssr('/src/v2/shell/nav-tasks.ts');
      const { setTaskLights } = await d.ssr('/src/v2/lib/dots/task-lights.ts');

      const apply = async (w, n, r) => {
        await d.act(async () => {
          tellHer({ at: 'open', mood: 'awake', working: w, running: false, asleepOver: false, wrote: false, stop: null, asksUntil: n ? Date.now() + 60000 : 0 });
          tellNavTasks({ on: true, count: n ? 1 : 0 });
          setTaskLights(r ? [{ id: 't1', state: 'ready' }] : [], true);
          await tick(2);
        });
      };

      const render = (size) => d.React.createElement(
        SessionContext.Provider,
        { value: { user: { id: 'u1' }, signOut() {}, setDiaryEnabled() {} } },
        d.React.createElement(NextLogo, { size }),
      );

      await apply(false, false, false);
      await d.mount(render(34)); // level 's' at dpr 1 (wait: levelFor(34) === 's')

      const getNodes = () => ({
        working: d.q('.nx-logo .nx-lit-working'),
        needs: d.q('.nx-logo .nx-lit-needs'),
        ready: d.q('.nx-logo .nx-lit-ready'),
        lit: d.q('.nx-logo')?.dataset.lit,
      });

      const first = getNodes();
      assert.ok(first.working, 'nx-lit-working <g> must be mounted even when off');
      assert.ok(first.needs, 'nx-lit-needs <g> must be mounted even when off');
      assert.ok(first.ready, 'nx-lit-ready <g> must be mounted even when off');
      assert.equal(first.lit, undefined);

      for (const [w, n, r] of COMBOS) {
        await apply(w, n, r);
        const cur = getNodes();
        const want = [w && 'working', n && 'needs', r && 'ready'].filter(Boolean).join(' ') || undefined;
        assert.equal(cur.lit, want, `data-lit for (${w},${n},${r})`);
        assert.strictEqual(cur.working, first.working, `working <g> node identity kept for (${w},${n},${r})`);
        assert.strictEqual(cur.needs, first.needs, `needs <g> node identity kept for (${w},${n},${r})`);
        assert.strictEqual(cur.ready, first.ready, `ready <g> node identity kept for (${w},${n},${r})`);
      }

      // Now change resolution level: 34 ('s') -> 20 ('xs') must remount to the xs drawing.
      await d.mount(render(20));
      const resized = getNodes();
      assert.ok(resized.working && resized.needs && resized.ready, 'all 3 <g> present at xs');
      assert.notStrictEqual(resized.working, first.working, 'changing resolution level updates <g> drawing');

      await d.act(async () => {
        tellHer(null);
        tellNavTasks(null);
        setTaskLights([], false);
      });
    });
  } finally {
    await server.close();
  }
});
