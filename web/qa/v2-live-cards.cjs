#!/usr/bin/env node
// Playwright check: every kind of card in a chat at 320, 393 and 1280 px stays inside the page and its frame, a chart shows whole with a name under every
// one of four bars, and code shows its signs unjoined ("!=", "==", "=>") in a chat and in a card that asks for a yes. Offline stub server, made-up content.
//   npm run build && QA_SHOTS=<dir> node qa/v2-live-cards.cjs
'use strict';
const path = require('node:path');
const fs = require('node:fs');
const { spawn } = require('node:child_process');

const ROOT = path.join(__dirname, '..');
const DIST = path.resolve(process.env.QA_DIST || path.join(ROOT, 'dist'));
const PORT = Number(process.env.QA_PORT || 34655);
const SHOTS = process.env.QA_SHOTS || '';
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const BASE = `http://127.0.0.1:${PORT}`;
const CARD = '[data-genui^="ui_"]';
const KINDS = ['fourbars', 'manypoints', 'chart', 'table', 'choices', 'multi', 'questions', 'other', 'form', 'confirm', 'keyvalue', 'progress', 'diagram', 'bigflow', 'checklist'];
const SIGNS = 'if (a != b && c == d) f(x => x >= 1, y -> z)';
let failed = 0;
const check = (ok, m) => { if (!ok) failed++; console.log(`${ok ? 'PASS' : 'FAIL'}: ${m}`); };

/** Is a text drawn as its single signs? A copy with the font's joining switched off by hand must look the same, to the pixel. */
async function unjoined(p, place) {
  const shoot = async (style) => {
    await p.evaluate(([sel, text, css]) => {
      document.getElementById('qa-signs')?.remove();
      const from = document.querySelector(sel); const box = document.createElement('div'); box.id = 'qa-signs';
      box.style.cssText = `position:fixed;left:0;top:0;z-index:99999;background:#000;color:#fff;padding:8px;font:400 20px/1.5 "SUSE Mono";white-space:pre;${css}`;
      if (!css) box.style.fontVariantLigatures = getComputedStyle(from).fontVariantLigatures; box.textContent = text; document.body.append(box);
    }, [place, SIGNS, style]);
    await p.evaluate(() => document.fonts.load('400 20px "SUSE Mono"'));
    return p.locator('#qa-signs').screenshot();
  };
  const here = await shoot(''), apart = await shoot('font-variant-ligatures:none;font-feature-settings:"calt" 0,"liga" 0'), joined = await shoot('font-variant-ligatures:normal');
  await p.evaluate(() => document.getElementById('qa-signs').remove());
  return { same: here.equals(apart), fontJoins: !joined.equals(apart) };
}

async function run(browser, width, colorScheme) {
  const touch = width < 600, tag = `${width} ${colorScheme}`;
  const ctx = await browser.newContext({ viewport: { width, height: touch ? 720 : 800 }, colorScheme, ...(touch ? { isMobile: true, hasTouch: true } : {}) });
  await ctx.addInitScript((s) => localStorage.setItem('noevia.v2.theme', JSON.stringify(s)), colorScheme);
  await ctx.request.post(`${BASE}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
  const p = await ctx.newPage();
  const errors = [];
  p.on('pageerror', (e) => errors.push(e.message));
  const tap = (l) => (touch ? l.tap() : l.click());
  const box = p.locator('textarea[aria-label="Message"]:visible');
  const ask = async (text, until) => {
    await p.goto(`${BASE}/ui-v2.html#/chat`); await p.reload({ waitUntil: 'domcontentloaded' });
    await box.waitFor({ timeout: 15000 }); await box.fill(text);
    const send = p.locator('button[aria-label="Send"]:not([disabled]):visible');
    for (let i = 0; i < 3 && !(await p.locator('[data-role="user"]').count()); i++) { await tap(send).catch(() => undefined); await p.locator('[data-role="user"]').first().waitFor({ timeout: 3000 }).catch(() => undefined); }
    await p.locator(until).last().waitFor({ timeout: 15000 });
  };
  const shot = async (name) => { if (SHOTS) { fs.mkdirSync(SHOTS, { recursive: true }); await p.waitForTimeout(200); await p.screenshot({ path: path.join(SHOTS, `${name}-${width}-${colorScheme}.png`) }); } };
  try {
    for (const kind of KINDS) {
      await ask(`/ui ${kind}`, CARD);
      const card = p.locator(CARD).last();
      const look = await card.evaluate((root) => {
        const r = root.getBoundingClientRect();
        const inScroller = (e) => { for (let x = e.parentElement; x && x !== root; x = x.parentElement) if (/(auto|scroll)/.test(getComputedStyle(x).overflowX)) return true; return false; };
        const out = [...root.querySelectorAll('*')].filter((e) => { const b = e.getBoundingClientRect(); return b.width > 1 && (b.right > r.right + 1 || b.left < r.left - 1) && !inScroller(e); }).map((e) => `${e.tagName}.${String(e.className?.baseVal ?? e.className).slice(0, 40)}`);
        const svg = root.querySelector('svg[role="img"]');
        const drawing = svg && { sideways: svg.parentElement.scrollWidth > svg.parentElement.clientWidth + 1, cut: [...svg.querySelectorAll('text')].filter((x) => { const b = x.getBoundingClientRect(), s = svg.getBoundingClientRect(); return b.left < s.left - 1 || b.right > s.right + 1 || b.top < s.top - 1 || b.bottom > s.bottom + 1; }).map((x) => x.textContent) };
        return { page: document.documentElement.scrollWidth <= innerWidth, inside: r.left >= 0 && r.right <= innerWidth, out: out.slice(0, 4), drawing };
      });
      check(look.page && look.inside && !look.out.length && (!look.drawing || (!look.drawing.sideways && !look.drawing.cut.length)), `${tag}: ${kind} fits (${JSON.stringify(look)})`);
      if (['fourbars', 'manypoints', 'chart'].includes(kind)) {
        const names = await card.locator('[data-genui-point]').evaluateAll((els) => {
          const at = els.map((e) => ({ t: e.textContent, b: e.getBoundingClientRect() }));
          const touching = at.some((a, i) => at.some((b, j) => j > i && a.b.left < b.b.right - 0.5 && b.b.left < a.b.right - 0.5 && a.b.top < b.b.bottom - 4 && b.b.top < a.b.bottom - 4));
          return { touching, spots: new Set(els.map((e) => e.getAttribute('x'))).size, px: els.length ? parseFloat(getComputedStyle(els[0]).fontSize) : 0, words: at.map((a) => a.t).join(' ') };
        });
        check(!names.touching && names.px >= 12 && names.spots >= (kind === 'fourbars' ? 4 : 5 - (kind === 'manypoints')), `${tag}: ${kind}: the names under the bars (${JSON.stringify(names)})`);
      }
      if (['fourbars', 'manypoints', 'table', 'form'].includes(kind)) { await card.scrollIntoViewIfNeeded(); await shot(kind); }
    }
    await ask('show me markdown', '.md-code code');
    const signs = await unjoined(p, '.md-code code');
    check(signs.same, `${tag}: a code block shows every sign (this font joins them otherwise: ${signs.fontJoins})`);
    await ask('/ui confirm-tool', '[data-approval="open"]');
    check((await unjoined(p, '[data-approval="open"]')).same, `${tag}: so does a card that asks for a yes`);
    check(errors.length === 0, `${tag}: no page errors (${errors.join(' | ')})`);
  } catch (e) { check(false, `${tag}: ${e.message.split('\n')[0]}`); await shot('z-failed'); } finally { await ctx.close(); }
}

(async () => {
  const server = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(PORT)], { env: { ...process.env, QA_DIST: DIST, QA_GENUI: '1' }, stdio: 'ignore' });
  let browser;
  try {
    for (let i = 0; ; i++) { try { if ((await fetch(`${BASE}/api/ready`)).status < 500) break; } catch { if (i > 100) throw new Error('stub server did not start'); } await new Promise((r) => setTimeout(r, 100)); }
    browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : { channel: 'chrome' });
    await Promise.all([[320, 'dark'], [393, 'light'], [1280, 'dark']].map(([w, s]) => run(browser, w, s)));
  } catch (e) { check(false, `run threw: ${e.message}`); } finally { if (browser) await browser.close(); server.kill(); }
  console.log(failed ? `${failed} check(s) failed` : 'v2-live-cards: all checks passed');
  process.exit(failed ? 1 : 0);
})();
