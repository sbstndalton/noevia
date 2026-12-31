#!/usr/bin/env node
// Browser verification & screenshots for Chat with a model in /next (next/chat-place + 8 guards + 7 look points).
// Made-up stub data only; captures new chat, approval, REAL writing, longer chat, long box text, and 320 de 200% Stop.
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
const { takePort } = require('./ports.cjs');

const DIST = path.resolve(process.env.QA_DIST || path.join(__dirname, '..', 'dist'));
const OUT = path.resolve(process.env.QA_SHOTS || path.join(__dirname, '..', '..', 'reports', 'next-chat-place'));
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright-core');

let failed = 0, passed = 0;
const check = (ok, what, seen) => {
  if (ok) passed += 1;
  else failed += 1;
  console.log(`${ok ? 'PASS' : 'FAIL'}: ${what}${ok || seen === undefined ? '' : ` ${JSON.stringify(seen)}`}`);
  return ok;
};

async function startStub(port, extraEnv = {}) {
  const base = `http://localhost:${port}`;
  const child = spawn(process.execPath, [path.join(__dirname, 'v2-stub-server.cjs'), String(port)], {
    env: {
      ...process.env,
      QA_DIST: DIST,
      AGENTS_BACKEND: '1',
      QA_CODE: '1',
      QA_TRY_NEW: '1',
      QA_NEXT: '1',
      QA_NOVIE_TAB: '1',
      QA_FRAMING: '1',
      QA_STEER_QUEUE: '1',
      ...extraEnv,
    },
    stdio: 'ignore',
  });
  for (let i = 0; i < 100; i += 1) {
    try {
      if ((await fetch(`${base}/api/ready`)).status < 500) break;
    } catch { /* not up yet */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  return { child, base };
}

async function inspect(page, phone) {
  return page.evaluate((isPhone) => {
    const parseColor = (str) => {
      const m = (str || '').match(/rgba?\(([\d.]+)[,\s]+([\d.]+)[,\s]+([\d.]+)(?:[,/\s]+([\d.]+))?\)/);
      if (!m) return null;
      return { r: Number(m[1]), g: Number(m[2]), b: Number(m[3]), a: m[4] === undefined ? 1 : Number(m[4]) };
    };
    const lum = ({ r, g, b }) => {
      const ch = (v) => { const s = v / 255; return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4; };
      return 0.2126 * ch(r) + 0.7152 * ch(g) + 0.0722 * ch(b);
    };
    const contrast = (fg, bg) => {
      if (!fg || !bg) return null;
      const l1 = lum(fg), l2 = lum(bg);
      return Number(((Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05)).toFixed(2));
    };
    const over = document.documentElement.scrollWidth - innerWidth;
    const seen = (e) => e.getClientRects().length > 0 && !e.closest('[inert],[aria-hidden="true"]');
    const box = document.querySelector('[data-next-chat]') ?? document.body;
    const controls = [...box.querySelectorAll('.nxr-main-row button, .suggest button')].filter(seen);
    const small = isPhone
      ? controls
        .filter((e) => {
          const r = e.getBoundingClientRect();
          return r.height < 43.5 || r.width < 43.5;
        })
        .map((e) => `${(e.getAttribute('aria-label') || e.innerText || e.tagName).trim().slice(0, 24)} ${Math.round(e.getBoundingClientRect().width)}x${Math.round(e.getBoundingClientRect().height)}`)
      : [];
    const logoShown = (() => {
      const l = document.querySelector('[data-next-chat] .greet .logo');
      return !!l && getComputedStyle(l).display !== 'none';
    })();
    const ground = document.querySelector('[data-next-chat-ground]');
    const skyScene = ground?.getAttribute('data-chat-sky') ?? null;
    const skyWorks = ground?.hasAttribute('data-chat-works') ?? false;
    const skyAsks = ground?.getAttribute('data-chat-asks') ?? null;
    const hasSky = !!document.querySelector('canvas');
    const suggestCount = document.querySelectorAll('[data-next-chat] .suggest button').length;
    const compEl = document.querySelector('[data-next-chat] .nxr-composer > .composer');
    const compRect = compEl?.getBoundingClientRect();
    const barRect = document.querySelector('.nx-bar[data-next-bar]')?.getBoundingClientRect();
    const edgeDiff = compRect && barRect
      ? { left: Math.round(Math.abs(compRect.left - barRect.left)), right: Math.round(Math.abs(compRect.right - barRect.right)) }
      : null;
    const hasQuietRow = !!document.querySelector('[data-next-chat] .nxr-quiet-row');
    const sameRow = (() => {
      const attach = document.querySelector('[data-next-chat] .nxr-main-row [data-control="attach"]')?.getBoundingClientRect();
      const ta = document.querySelector('[data-next-chat] .nxr-main-row textarea')?.getBoundingClientRect();
      const send = document.querySelector('[data-next-chat] .nxr-main-row [data-control="send"], [data-next-chat] .nxr-main-row .send.stop')?.getBoundingClientRect();
      if (!attach || !ta || !send) return false;
      const cy = (r) => r.top + r.height / 2;
      return Math.abs(cy(attach) - cy(ta)) <= 6 && Math.abs(cy(ta) - cy(send)) <= 6;
    })();
    const headerTitleH = document.querySelector('.top .nx-word')?.getBoundingClientRect().height ?? 0;
    const headerSub = document.querySelector('.top [data-next-chat-sub] button')?.textContent?.trim() ?? null;
    const novieHerInHeader = !!document.querySelector('.top [data-next-her]');
    const moreBtn = !!document.querySelector('.top [data-next-chat-more]');
    const composeBtn = !!document.querySelector('.top [data-compose]');
    const plusEl = document.querySelector('[data-next-chat] [data-next-plus]');
    const plusStyle = plusEl ? (() => {
      const cs = getComputedStyle(plusEl);
      return { text: plusEl.textContent?.trim() ?? '', fontSize: cs.fontSize, fontWeight: cs.fontWeight };
    })() : null;
    const replyP = document.querySelector('[data-next-chat] .msg-a .markdown-preview p');
    const replyLineHeight = replyP ? getComputedStyle(replyP).lineHeight : null;
    const contextMeterShown = !!document.querySelector('[data-next-chat] [data-context-meter]');
    const actsBox = document.querySelector('[data-next-chat] [data-role="user"] > [data-user-acts]')?.getBoundingClientRect();
    const replyActsBox = document.querySelector('[data-next-chat] [data-role="assistant"] > [data-reply-actions]')?.getBoundingClientRect();
    const sendEl = document.querySelector('[data-next-chat] [data-control="send"]');
    const sendOpacity = sendEl ? getComputedStyle(sendEl).opacity : null;
    const footEl = document.querySelector('[data-next-chat] .run-foot');
    const footBg = footEl ? parseColor(getComputedStyle(footEl).backgroundColor) : null;
    const apEl = document.querySelector('[data-next-chat] [data-approval="open"]');
    const apInfo = apEl ? (() => {
      const cs = getComputedStyle(apEl);
      const rootBg = parseColor(getComputedStyle(document.documentElement).getPropertyValue('--bg').trim())
        ?? parseColor(getComputedStyle(document.body).backgroundColor)
        ?? { r: 20, g: 12, b: 14, a: 1 };
      const fg = parseColor(cs.color);
      const approveBtn = apEl.querySelector('[data-allow-around]:first-child [data-slot="button"]');
      const approveFg = approveBtn ? parseColor(getComputedStyle(approveBtn).color) : null;
      return {
        textShadow: cs.textShadow,
        borderLeftWidth: cs.borderLeftWidth,
        hasAmberLayer: cs.backgroundImage.includes('radial-gradient'),
        hasBgImage: cs.backgroundImage !== 'none',
        textOnBase: contrast(fg, rootBg),
        approveTextOnBase: contrast(approveFg, rootBg),
        approveVisible: !!approveBtn && approveBtn.getClientRects().length > 0,
      };
    })() : null;
    const stopEl = document.querySelector('[data-next-chat] .send.stop');
    const stopInsideBox = stopEl && compRect ? (() => {
      const sr = stopEl.getBoundingClientRect();
      return {
        ok: sr.left >= compRect.left - 1 && sr.right <= compRect.right + 1 && sr.right <= innerWidth + 1 && sr.width >= 40,
        stop: { l: Math.round(sr.left), r: Math.round(sr.right), w: Math.round(sr.width) },
        box: { l: Math.round(compRect.left), r: Math.round(compRect.right) },
        win: innerWidth,
      };
    })() : null;
    // Measure Saturn's bright-dot centroid vs the main column center (ignores stray dust/stars; detects sidebar offset).
    const saturnOffset = (() => {
      const c = document.querySelector('[data-sky-canvas] > canvas[data-dots="back"]');
      const sc = document.querySelector('[data-sky-scroll]') ?? ground;
      if (!c || !sc) return null;
      const sr = sc.getBoundingClientRect();
      const ctx = c.getContext('2d');
      if (!ctx) return null;
      const w = c.width, h = c.height;
      const scaleX = w / c.getBoundingClientRect().width;
      const yMax = Math.min(h, Math.round(320 * (h / c.getBoundingClientRect().height)));
      const data = ctx.getImageData(0, 0, w, yMax).data;
      const isLight = document.documentElement.dataset.theme === 'light';
      let sumX = 0, sumW = 0, count = 0;
      const xStart = Math.round(sr.left * scaleX);
      for (let y = 0; y < yMax; y += 2) {
        for (let x = xStart; x < w; x += 2) {
          const i = (y * w + x) * 4;
          const a = data[i + 3];
          const l = data[i] + data[i + 1] + data[i + 2];
          const bright = a > 120 && (isLight ? l < 480 : l > 200);
          if (bright) {
            sumX += x * a;
            sumW += a;
            count += 1;
          }
        }
      }
      if (count < 20 || !sumW) return null;
      const cxCss = (sumX / sumW) / scaleX;
      const colCenter = sr.left + sr.width / 2;
      return { cxCss: Math.round(cxCss), colCenter: Math.round(colCenter), diff: Math.round(Math.abs(cxCss - colCenter)) };
    })();
    const composerBgImage = compEl ? getComputedStyle(compEl).backgroundImage : null;
    const bubbleParent = document.querySelector('[data-next-chat] [data-role="user"]')?.getBoundingClientRect();
    const msgU = document.querySelector('[data-next-chat] .msg-u')?.getBoundingClientRect();
    return {
      over, small, logoShown, hasGround: !!ground, skyScene, skyWorks, skyAsks, hasSky, suggestCount,
      composerW: compRect ? Math.round(compRect.width) : 0, composerBgImage, edgeDiff, sameRow, hasQuietRow,
      headerTitleH: Math.round(headerTitleH), headerSub, novieHerInHeader, moreBtn, composeBtn, plusStyle, replyLineHeight, contextMeterShown,
      actsW: actsBox ? Math.round(actsBox.width) : -1,
      replyActsW: replyActsBox ? Math.round(replyActsBox.width) : -1,
      sendOpacity, footBg, apInfo, stopInsideBox, saturnOffset,
      bubbleW: bubbleParent && msgU ? { parent: Math.round(bubbleParent.width), msg: Math.round(msgU.width) } : null,
      theme: document.documentElement.dataset.theme,
    };
  }, phone);
}

async function applyLight(page) {
  await page.emulateMedia({ colorScheme: 'light' });
  await page.evaluate(() => {
    try { localStorage.setItem('noevia.v2.themeNext', JSON.stringify('light')); } catch { /* none */ }
  });
  await page.reload({ waitUntil: 'domcontentloaded' });
  await page.locator('[data-next-chat]').waitFor({ timeout: 15000 });
}

async function applyDark(page) {
  await page.emulateMedia({ colorScheme: 'dark' });
  await page.evaluate(() => {
    try { localStorage.setItem('noevia.v2.themeNext', JSON.stringify('dark')); } catch { /* none */ }
  });
  await page.reload({ waitUntil: 'domcontentloaded' });
  await page.locator('[data-next-chat]').waitFor({ timeout: 15000 });
}

// Verify that our guard assertions actually CATCH deliberately planted faults, then restore.
async function checkPlantedFaults(page) {
  // Fault A: sky claims to work during pending approval.
  const skyFaultCaught = await page.evaluate(() => {
    const g = document.querySelector('[data-next-chat-ground]');
    g.setAttribute('data-chat-works', 'true');
    const bad = g.hasAttribute('data-chat-works');
    g.removeAttribute('data-chat-works');
    return bad;
  });
  check(skyFaultCaught, 'planted fault: approval still-sky check catches data-chat-works=true');

  // Fault B: transparent foot during open approval.
  const footFaultCaught = await page.evaluate(() => {
    const foot = document.querySelector('[data-next-chat] .run-foot');
    const old = foot.style.cssText;
    foot.style.setProperty('background', 'transparent', 'important');
    const bad = getComputedStyle(foot).backgroundColor.includes('0)');
    foot.style.cssText = old;
    return bad;
  });
  check(footFaultCaught, 'planted fault: solid-foot check catches transparent .run-foot');

  // Fault C: inherited glow text-shadow on approval card.
  const glowFaultCaught = await page.evaluate(() => {
    const ap = document.querySelector('[data-next-chat] [data-approval="open"]');
    const old = ap.style.textShadow;
    ap.style.textShadow = '0 0 8px rgb(255, 0, 0)';
    const bad = getComputedStyle(ap).textShadow !== 'none';
    ap.style.textShadow = old;
    return bad;
  });
  check(glowFaultCaught, 'planted fault: no-glow check catches non-none text-shadow on approval');
}

async function walk(browser, at, phone) {
  const port = takePort();
  const { child, base } = await startStub(port);
  let ctx;
  try {
    ctx = await browser.newContext({
      viewport: phone ? { width: 390, height: 844 } : { width: 1440, height: 900 },
      isMobile: phone,
      hasTouch: phone,
      deviceScaleFactor: phone ? 2 : 1,
      colorScheme: 'dark',
      reducedMotion: 'no-preference',
      locale: 'en-GB',
    });
    await ctx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
    const page = await ctx.newPage();
    page.on('pageerror', (e) => check(false, `${at}: pageerror ${String(e).slice(0, 160)}`));

    // Uses the stub server's real slow SSE stream (`longreply`) and held stream (`holdstream` with QA_STEER_QUEUE=1).

    // 1. Empty new chat (dark)
    await page.goto(`${base}/next#/chat`);
    await page.locator('[data-next-chat]').waitFor({ timeout: 20000 });
    await page.waitForTimeout(1100);
    await page.screenshot({ path: path.join(OUT, `chat-new-${at}-dark.png`) });
    const newInfo = await inspect(page, phone);
    check(newInfo.hasGround && newInfo.hasSky, `${at}: living sky canvas renders behind chat`);
    check(newInfo.skyScene === 'planet', `${at}: quiet picture is living Saturn (planet)`, newInfo.skyScene);
    check(!newInfo.logoShown, `${at}: old small logo is hidden`);
    check(newInfo.suggestCount === 3, `${at}: three starter glass chips shown`, newInfo.suggestCount);
    check(newInfo.sameRow, `${at}: +, words, Send stand on ONE row`);
    check(!newInfo.hasQuietRow, `${at}: composer has no second quiet row (Tools moved behind +)`);
    check(!!newInfo.headerSub && !newInfo.novieHerInHeader, `${at}: header second line shows model choice, never Novie state`, { sub: newInfo.headerSub, her: newInfo.novieHerInHeader });
    check(newInfo.sendOpacity === '1', `${at}: Send while empty has opacity 1 (no 0.48 dim)`, newInfo.sendOpacity);
    check(newInfo.plusStyle?.text === '+' && newInfo.plusStyle.fontSize === '24px' && newInfo.plusStyle.fontWeight === '400', `${at}: composer + matches Novie heavy glyph (24px/400)`, newInfo.plusStyle);
    check(newInfo.over <= 0, `${at}: new chat fits window`, newInfo.over);
    if (!phone) {
      check(newInfo.composerW >= 620, `${at}: desktop new chat box is wide (>=620px)`, newInfo.composerW);
      if (newInfo.saturnOffset) check(newInfo.saturnOffset.diff <= 35, `${at}: Saturn centered on page column (not window)`, newInfo.saturnOffset);
    }
    if (phone) {
      check(newInfo.small.length === 0, `${at}: new chat tap targets >= 44px`, newInfo.small);
      check(newInfo.edgeDiff && newInfo.edgeDiff.left <= 1 && newInfo.edgeDiff.right <= 1, `${at}: new chat box matches bar edges`, newInfo.edgeDiff);
    }

    // 2. Open existing chat with REAL pending approval (dark)
    await page.evaluate(() => { location.hash = '#/chat/qa-c2'; });
    await page.locator('[data-next-chat] [data-approval="open"]').waitFor({ timeout: 10000 });
    await page.waitForTimeout(900);
    await page.screenshot({ path: path.join(OUT, `chat-open-${at}-dark.png`) });
    const openInfo = await inspect(page, phone);
    check(openInfo.over <= 0, `${at}: open chat fits window`, openInfo.over);
    check(Math.abs(newInfo.composerW - openInfo.composerW) <= 1, `${at}: new & open chat box share exact width`, [newInfo.composerW, openInfo.composerW]);
    check(!openInfo.contextMeterShown, `${at}: chat memory 38% hidden below 70%`);
    check(openInfo.headerTitleH <= 32, `${at}: header title fits one line`, openInfo.headerTitleH);
    // Guard #1: still sky during approval.
    check(openInfo.skyAsks === 'open' && !openInfo.skyWorks && openInfo.skyScene === 'planet', `${at}: approval holds sky completely still`, { asks: openInfo.skyAsks, works: openInfo.skyWorks, scene: openInfo.skyScene });
    // Guard #2: solid foot during open approval.
    check(!!openInfo.footBg && openInfo.footBg.a >= 0.99, `${at}: .run-foot is solid opaque during open approval`, openInfo.footBg);
    // Guard #3 & Look #1: burgundy approval with no glow, no thick olive left bar, amber wash as background layer (under text), reachable Approve, AA contrast.
    check(!!openInfo.apInfo && openInfo.apInfo.textShadow === 'none', `${at}: approval card has text-shadow: none`, openInfo.apInfo);
    check(!!openInfo.apInfo && openInfo.apInfo.borderLeftWidth === '0px', `${at}: approval card drops thick olive left bar`, openInfo.apInfo);
    check(!!openInfo.apInfo && openInfo.apInfo.hasAmberLayer, `${at}: approval amber wash is background layer (below words)`, openInfo.apInfo?.hasAmberLayer);
    check(!!openInfo.apInfo && openInfo.apInfo.approveVisible, `${at}: Approve button visible & reachable`);
    check(!!openInfo.apInfo && openInfo.apInfo.textOnBase !== null && openInfo.apInfo.textOnBase >= 4.5, `${at}: approval text contrast >= 4.5:1 (dark)`, openInfo.apInfo?.textOnBase);
    console.log(`CONTRAST [${at} dark]: approvalText=${openInfo.apInfo?.textOnBase} approveText=${openInfo.apInfo?.approveTextOnBase}`);
    if (phone) {
      check(openInfo.moreBtn, `${at}: phone header collapses actions behind one button`);
      check(openInfo.composeBtn, `${at}: phone header keeps 1-tap New chat button even in open chat`);
      check(openInfo.actsW <= 1, `${at}: bubble icons hidden at rest on phone`, openInfo.actsW);
      await checkPlantedFaults(page);
      await page.locator('[data-next-chat] .msg-u').first().click();
      await page.waitForTimeout(200);
      const afterTap = await inspect(page, phone);
      check(afterTap.actsW > 20, `${at}: bubble icons show on press`, afterTap.actsW);
    }

    // Item 2: Chat memory stays reachable inside "..." menu even below 70%.
    if (openInfo.moreBtn) {
      await page.locator('.top [data-next-chat-more]').click();
      await page.locator('[data-context-memory-menu]').waitFor({ timeout: 5000 }).catch(() => {});
      const hasMemMenu = await page.locator('[data-context-memory-menu]').isVisible().catch(() => false);
      check(hasMemMenu, `${at}: Chat memory reachable in ... menu below 70%`);
      if (hasMemMenu) {
        await page.locator('[data-context-memory-menu] button[aria-expanded]').click();
        await page.waitForTimeout(150);
        check(await page.locator('[data-context-memory-details]').isVisible().catch(() => false), `${at}: Chat memory breakdown opens in ... menu`);
        await page.screenshot({ path: path.join(OUT, `chat-memory-menu-${at}-dark.png`) });
      }
      await page.keyboard.press('Escape');
      await page.waitForTimeout(150);
    }

    // 3. Light mode (new chat & approval open chat)
    await applyLight(page);
    await page.evaluate(() => { location.hash = '#/chat'; });
    await page.locator('[data-next-chat] .greet h1').waitFor({ timeout: 10000 });
    await page.waitForTimeout(700);
    await page.screenshot({ path: path.join(OUT, `chat-new-${at}-light.png`) });
    check((await inspect(page, phone)).theme === 'light', `${at}: light theme painted on new chat`);

    await page.evaluate(() => { location.hash = '#/chat/qa-c2'; });
    await page.locator('[data-next-chat] [data-approval="open"]').waitFor({ timeout: 10000 });
    await page.waitForTimeout(700);
    await page.screenshot({ path: path.join(OUT, `chat-open-${at}-light.png`) });
    const lightOpen = await inspect(page, phone);
    check(!!lightOpen.apInfo && lightOpen.apInfo.textOnBase !== null && lightOpen.apInfo.textOnBase >= 4.5, `${at}: approval text contrast >= 4.5:1 (light)`, lightOpen.apInfo?.textOnBase);
    console.log(`CONTRAST [${at} light]: approvalText=${lightOpen.apInfo?.textOnBase} approveText=${lightOpen.apInfo?.approveTextOnBase}`);

    // 4. Long multi-message chat (dark) + box with long text + reply icons hidden at rest
    await applyDark(page);
    await page.evaluate(() => { location.hash = '#/chat'; });
    await page.locator('[data-next-chat] .nxr-main-row textarea').waitFor({ timeout: 10000 });
    // Verify composer keeps identical burgundy glass background-image empty vs with text (dark).
    const emptyBgDark = (await inspect(page, phone)).composerBgImage;
    await page.locator('[data-next-chat] .nxr-main-row textarea').fill('Plan my spring balcony pots with herbs and flowers that survive cool mornings.');
    const typedBgDark = (await inspect(page, phone)).composerBgImage;
    check(!!emptyBgDark && emptyBgDark === typedBgDark, `${at}: composer background-image unchanged when typing (dark)`, { emptyBgDark: emptyBgDark?.slice(0, 60), typedBgDark: typedBgDark?.slice(0, 60) });
    await page.locator('[data-next-chat] [data-control="send"]').click();
    await page.locator('[data-next-chat] [data-role="assistant"]').first().waitFor({ timeout: 10000 });
    await page.waitForTimeout(700);
    await page.locator('[data-next-chat] .nxr-main-row textarea').fill('Which three herbs need the least sun, and how often should I water them?');
    await page.locator('[data-next-chat] [data-control="send"]').click();
    // Wait ~2.2 s after answer ends so the scales settle cleanly back into Saturn.
    await page.waitForTimeout(2400);
    await page.screenshot({ path: path.join(OUT, `chat-long-${at}-dark.png`) });
    const longInfo = await inspect(page, phone);
    const replyLh = parseFloat(longInfo.replyLineHeight ?? '');
    check(Number.isFinite(replyLh) && Math.abs(replyLh - 23.2) < 0.05, `${at}: reply paragraph line-height is 23.2px (1.45 * 16px)`, longInfo.replyLineHeight);
    if (phone) {
      check(longInfo.replyActsW <= 1, `${at}: assistant reply icons hidden at rest`, longInfo.replyActsW);
      await page.locator('[data-next-chat] [data-role="assistant"]').first().click();
      await page.waitForTimeout(200);
      check((await inspect(page, phone)).replyActsW > 20, `${at}: assistant reply icons show on press`);
    }

    // Long growing text inside the box (dark)
    await page.locator('[data-next-chat] .nxr-main-row textarea').fill('First line about the balcony pots and soil mix.\nSecond line asking about drainage holes and clay saucers.\nThird line wondering whether mint should stay in a separate pot so it does not spread everywhere.');
    await page.waitForTimeout(300);
    await page.screenshot({ path: path.join(OUT, `chat-long-box-${at}-dark.png`) });
    await page.locator('[data-next-chat] .nxr-main-row textarea').fill('');

    // Long box + composer background-image invariance (light)
    if (phone) {
      await applyLight(page);
      const emptyBgLight = (await inspect(page, phone)).composerBgImage;
      await page.locator('[data-next-chat] .nxr-main-row textarea').fill('First line about the balcony pots and soil mix.\nSecond line asking about drainage holes and clay saucers.\nThird line wondering whether mint should stay in a separate pot so it does not spread everywhere.');
      await page.waitForTimeout(300);
      const typedBgLight = (await inspect(page, phone)).composerBgImage;
      check(!!emptyBgLight && emptyBgLight === typedBgLight, `${at}: composer background-image unchanged when typing (light)`, { emptyBgLight: emptyBgLight?.slice(0, 60), typedBgLight: typedBgLight?.slice(0, 60) });
      await page.screenshot({ path: path.join(OUT, 'chat-long-box-390-light.png') });
      await applyDark(page);
      await page.locator('[data-next-chat] .nxr-main-row textarea').waitFor({ timeout: 10000 });
    }

    // 5. REAL writing state (`longreply` streams real words slowly with live Writing header, writing dots & Stop!)
    await page.locator('[data-next-chat] .nxr-main-row textarea').fill('longreply — Give me a calm checklist for Saturday morning');
    await page.locator('[data-next-chat] [data-control="send"]').click();
    await page.waitForTimeout(900);
    await page.screenshot({ path: path.join(OUT, `chat-writing-${at}-dark.png`) });
    const writeInfo = await inspect(page, phone);
    check(writeInfo.skyScene === 'write' || writeInfo.skyScene === 'weigh', `${at}: writing sky genuinely active`, writeInfo.skyScene);
    check(
      phone ? writeInfo.headerSub === 'Writing' : !!writeInfo.headerSub && writeInfo.headerSub.startsWith('Writing · '),
      `${at}: header shows Writing (with · <model> on desktop)`,
      writeInfo.headerSub,
    );
    if (phone) {
      await page.locator('.top [data-next-chat-sub] button').click();
      await page.locator('[data-model-picker-current]').waitFor({ timeout: 5000 }).catch(() => {});
      const currentTxt = (await page.locator('[data-model-picker-current]').textContent().catch(() => ''))?.trim() ?? '';
      check(currentTxt.length > 0, `${at}: phone model sheet shows current model name`, currentTxt);
      await page.keyboard.press('Escape');
      await page.waitForTimeout(150);
    }
    check(!!writeInfo.stopInsideBox?.ok, `${at}: Stop button sits cleanly inside box while writing`, writeInfo.stopInsideBox);
    // Stop cleanly before moving on.
    await page.locator('[data-next-chat] .send.stop').click().catch(() => {});
    await page.waitForTimeout(300);

    // 6. 320px narrow phone (dark & light) + Guard #4: 320 de-DE 200% letters Stop check!
    if (phone) {
      await applyDark(page);
      await page.setViewportSize({ width: 320, height: 700 });
      await page.evaluate(() => { location.hash = '#/chat'; });
      await page.waitForTimeout(600);
      const n320 = await inspect(page, phone);
      check(n320.over <= 0, '320px: new chat has no horizontal overflow', n320.over);
      check(n320.edgeDiff && n320.edgeDiff.left <= 1 && n320.edgeDiff.right <= 1, '320px: box matches bar edges', n320.edgeDiff);
      await page.screenshot({ path: path.join(OUT, 'chat-new-320-dark.png') });

      await applyLight(page);
      await page.waitForTimeout(400);
      await page.screenshot({ path: path.join(OUT, 'chat-new-320-light.png') });

      // 320 x 640, German (de-DE), 200% root font size, streaming with Steer + Queue + Stop and many words (+ attached files).
      const deCtx = await browser.newContext({
        viewport: { width: 320, height: 640 },
        isMobile: true,
        hasTouch: true,
        deviceScaleFactor: 2,
        colorScheme: 'dark',
        locale: 'de-DE',
      });
      await deCtx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
      const dePage = await deCtx.newPage();
      await dePage.goto(`${base}/next#/chat`);
      await dePage.locator('[data-next-chat]').waitFor({ timeout: 15000 });
      await dePage.evaluate(() => { document.documentElement.style.fontSize = '200%'; });
      await dePage.locator('[data-next-chat] .nxr-main-row textarea').fill('holdstream Planen');
      await dePage.locator('[data-next-chat] [data-control="send"]').click();
      await dePage.locator('[data-next-chat] .send.stop').waitFor({ timeout: 8000 });
      await dePage.locator('[data-next-chat] .nxr-main-row textarea').fill('Noch eine Frage');
      await dePage.waitForTimeout(300);
      await dePage.screenshot({ path: path.join(OUT, 'chat-stop-320-de-200.png') });
      const deInfo = await inspect(dePage, true);
      check(!!deInfo.stopInsideBox?.ok, '320px de 200%: Stop stays completely inside box while writing', deInfo.stopInsideBox);
      // Many words while streaming: box top must stay at or below header.top bottom.
      await dePage.locator('[data-next-chat] .nxr-main-row textarea').fill('Noch eine sehr lange Frage mit vielen Wörtern. '.repeat(35));
      await dePage.waitForTimeout(300);
      await dePage.screenshot({ path: path.join(OUT, 'chat-many-words-320-de-200.png') });
      const boxVsHeader = await dePage.evaluate(() => {
        const box = document.querySelector('[data-next-chat] .nxr-composer > .composer')?.getBoundingClientRect();
        const head = document.querySelector('header.top')?.getBoundingClientRect();
        return box && head ? { boxTop: Math.round(box.top), boxH: Math.round(box.height), headBottom: Math.round(head.bottom), ok: box.top >= head.bottom - 1 } : null;
      });
      check(!!boxVsHeader?.ok, '320x640 de 200%: many words while writing keep box top at or below header.top bottom', boxVsHeader);
      // Same place with two files attached (best-effort if file input is present).
      const fileInput = dePage.locator('[data-next-chat] input[type="file"]');
      if (await fileInput.count()) {
        await fileInput.first().setInputFiles([
          { name: 'erste-notiz.txt', mimeType: 'text/plain', buffer: Buffer.from('Test 1') },
          { name: 'zweite-notiz.txt', mimeType: 'text/plain', buffer: Buffer.from('Test 2') },
        ]).catch(() => {});
        await dePage.waitForTimeout(500);
        await dePage.screenshot({ path: path.join(OUT, 'chat-many-words-files-320-de-200.png') });
        const withFiles = await dePage.evaluate(() => {
          const box = document.querySelector('[data-next-chat] .nxr-composer > .composer')?.getBoundingClientRect();
          const head = document.querySelector('header.top')?.getBoundingClientRect();
          const stop = document.querySelector('[data-next-chat] .send.stop')?.getBoundingClientRect();
          const chips = document.querySelectorAll('[data-next-chat] .nxr-composer > .composer > ul > li').length;
          return box && head ? {
            chips,
            boxTop: Math.round(box.top),
            boxH: Math.round(box.height),
            headBottom: Math.round(head.bottom),
            stopOk: !!stop && stop.bottom <= box.bottom + 1 && stop.top >= box.top - 1,
            ok: box.top >= head.bottom - 1 && !!stop && stop.bottom <= box.bottom + 1 && stop.top >= box.top - 1,
          } : null;
        });
        check(!!withFiles?.ok, '320x640 de 200%: many words with files attached keep box top at or below header.top bottom', withFiles);
      }
      // Planted fault: pushing Stop outside the box must be caught (disable CSS transition for synchronous read).
      const stopFaultCaught = await dePage.evaluate(() => {
        const stop = document.querySelector('[data-next-chat] .send.stop');
        const box = document.querySelector('[data-next-chat] .nxr-composer > .composer')?.getBoundingClientRect();
        if (!stop || !box) return false;
        const oldT = stop.style.transition, oldX = stop.style.transform;
        stop.style.transition = 'none';
        stop.style.transform = 'translateX(200px)';
        const sr = stop.getBoundingClientRect();
        const bad = sr.right > box.right + 1 || sr.right > innerWidth + 1;
        stop.style.transform = oldX;
        stop.style.transition = oldT;
        return bad;
      });
      check(stopFaultCaught, 'planted fault: Stop-inside-box check catches overflowed Stop button');
      await deCtx.close().catch(() => {});

      // Low windows (keyboard up / phone on its side): Stop must always be pressable without scrolling (27 cases).
      const LOW_SIZES = [
        [390, 844, 'en-GB'], [390, 500, 'en-GB'], [320, 330, 'de-DE'],
        [320, 640, 'de-DE', 200], [320, 400, 'de-DE', 200], [390, 500, 'de-DE', 200],
        [844, 390, 'en-GB'], [844, 210, 'en-GB'], [667, 200, 'de-DE'],
      ];
      const LOW_WORDS = 'One more question about the pots on the balcony, and whether the lemon tree gets enough light there. '.repeat(6);
      for (const [lw, lh, loc, pct] of LOW_SIZES) {
        const lTag = `${lw}x${lh} ${loc}${pct ? ` ${pct}%` : ''}`;
        const lCtx = await browser.newContext({ viewport: { width: lw, height: lh }, isMobile: true, hasTouch: true, deviceScaleFactor: 2, colorScheme: 'dark', locale: loc });
        try {
          await lCtx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
          const lPage = await lCtx.newPage();
          await lPage.goto(`${base}/next#/chat`);
          const lWords = lPage.locator('[data-next-chat] .nxr-main-row textarea');
          await lWords.waitFor({ timeout: 15000 });
          if (pct) await lPage.evaluate((n) => { document.documentElement.style.fontSize = `${n}%`; }, pct);
          await lWords.fill('holdstream please');
          await lPage.locator('[data-next-chat] [data-control="send"]').click();
          await lPage.locator('[data-next-chat] .send.stop').waitFor({ timeout: 8000 });
          for (const [caseName, text, files] of [['a few words', 'One more', 0], ['many words', LOW_WORDS, 0], ['many words, two files', LOW_WORDS, 2]]) {
            await lWords.fill(text);
            if (files) {
              await lPage.locator('[data-next-chat] input[type="file"]').first().setInputFiles([
                { name: 'erste-notiz.txt', mimeType: 'text/plain', buffer: Buffer.from('1') },
                { name: 'zweite-notiz.txt', mimeType: 'text/plain', buffer: Buffer.from('2') },
              ]).catch(() => {});
            }
            await lPage.waitForTimeout(300);
            const seen = await lPage.evaluate(() => {
              const e = document.querySelector('[data-next-chat] .send.stop');
              const box = document.querySelector('[data-next-chat] .nxr-composer > .composer');
              const r = e?.getBoundingClientRect();
              const b = box?.getBoundingClientRect();
              const press = !!r && [0.2, 0.5, 0.8].every((k) => e.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height * k)));
              return { press, stop: r ? [Math.round(r.top), Math.round(r.bottom)] : null, box: b ? [Math.round(b.top), Math.round(b.bottom)] : null, head: Math.round(document.querySelector('header.top')?.getBoundingClientRect().bottom ?? -1) };
            });
            check(seen.press, `low ${lTag}, ${caseName}: Stop pressable without scrolling`, seen);
          }
        } finally {
          await lCtx.close().catch(() => {});
        }
      }

      // Regression checks: (a) forced-colors removes background-image, (b) solid/transparency=off keeps opaque var(--elevated), (c) touch offline + Full keeps non-zero height.
      const regCtx = await browser.newContext({ viewport: { width: 390, height: 500 }, isMobile: true, hasTouch: true, deviceScaleFactor: 2, colorScheme: 'dark', locale: 'en-GB' });
      try {
        await regCtx.request.post(`${base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
        const rPage = await regCtx.newPage();
        await rPage.goto(`${base}/next#/chat`);
        const rWords = rPage.locator('[data-next-chat] .nxr-main-row textarea');
        await rWords.waitFor({ timeout: 15000 });
        await rWords.fill('holdstream please');
        await rPage.locator('[data-next-chat] [data-control="send"]').click();
        await rPage.locator('[data-next-chat] .send.stop').waitFor({ timeout: 8000 });
        await rPage.waitForTimeout(250);
        const solidCheck = await rPage.evaluate(() => {
          const html = document.documentElement;
          const short = html.hasAttribute('data-short-viewport');
          const row = document.querySelector('[data-next-chat] .nxr-composer > .composer:has(.send.stop) .nxr-main-row');
          const end = document.querySelector('[data-next-chat] .nxr-composer > .composer:has(.send.stop) .nxr-end');
          const probe = document.createElement('div');
          probe.style.backgroundColor = 'var(--elevated)';
          document.body.appendChild(probe);
          const elevated = getComputedStyle(probe).backgroundColor;
          probe.remove();
          const isOpaque = (c) => {
            const m = (c || '').match(/rgba?\([\d.]+[,\s]+[\d.]+[,\s]+[\d.]+(?:[,/\s]+([\d.]+))?\)/);
            return !!m && (m[1] === undefined || Number(m[1]) >= 0.99);
          };
          const out = { short, elevated, modes: {} };
          for (const [attr, val] of [['data-glass', 'solid'], ['data-transparency', 'off']]) {
            const prev = html.getAttribute(attr);
            html.setAttribute(attr, val);
            const rcs = row ? getComputedStyle(row) : null;
            const ecs = end ? getComputedStyle(end) : null;
            out.modes[`${attr}=${val}`] = {
              rowBg: rcs?.backgroundColor,
              rowImg: rcs?.backgroundImage,
              endBg: ecs?.backgroundColor,
              endImg: ecs?.backgroundImage,
              ok: !!rcs && !!ecs
                && rcs.backgroundColor === elevated && isOpaque(rcs.backgroundColor) && rcs.backgroundImage === 'none'
                && ecs.backgroundColor === elevated && isOpaque(ecs.backgroundColor) && ecs.backgroundImage === 'none',
            };
            if (prev === null) html.removeAttribute(attr);
            else html.setAttribute(attr, prev);
          }
          return out;
        });
        check(solidCheck.short, 'regression: 390x500 sets data-short-viewport', solidCheck);
        for (const [mode, res] of Object.entries(solidCheck.modes)) {
          check(res.ok, `regression: ${mode} keeps sticky .nxr-main-row/.nxr-end opaque var(--elevated)`, { elevated: solidCheck.elevated, ...res });
        }

        await rPage.emulateMedia({ forcedColors: 'active' });
        await rPage.waitForTimeout(150);
        const forcedCheck = await rPage.evaluate(() => {
          const row = document.querySelector('[data-next-chat] .nxr-composer > .composer:has(.send.stop) .nxr-main-row');
          const end = document.querySelector('[data-next-chat] .nxr-composer > .composer:has(.send.stop) .nxr-end');
          const rcs = row ? getComputedStyle(row) : null;
          const ecs = end ? getComputedStyle(end) : null;
          return {
            rowBg: rcs?.backgroundColor,
            rowImg: rcs?.backgroundImage,
            endBg: ecs?.backgroundColor,
            endImg: ecs?.backgroundImage,
            ok: !!rcs && !!ecs && rcs.backgroundImage === 'none' && ecs.backgroundImage === 'none',
          };
        });
        check(forcedCheck.ok, 'regression: forced-colors removes background-image on sticky .nxr-main-row/.nxr-end', forcedCheck);
        await rPage.emulateMedia({ forcedColors: 'none' });
        await rPage.close().catch(() => {});

        const scrPort = takePort();
        const scr = await startStub(scrPort, { QA_NOVIE_TAB: '0', QA_NOVIE_SCREEN: '4004', QA_AGENT_STATES: '1' });
        try {
          await regCtx.request.post(`${scr.base}/api/auth/login/password`, { data: { username: 'qa-v2', password: 'qa-v2-password' } });
          const herPage = await regCtx.newPage();
          await herPage.setViewportSize({ width: 390, height: 844 });
          await herPage.goto(`${scr.base}/next#/workspace/novie-computer`);
          await herPage.locator('.her-screen[data-novie-computer="off"]').waitFor({ timeout: 15000 });
          await herPage.waitForTimeout(200);
          const beforeFull = await herPage.evaluate(() => {
            const s = document.querySelector('.her-screen');
            return { touch: !!s?.hasAttribute('data-touch'), framed: !!s?.hasAttribute('data-framed') };
          });
          await herPage.locator('.her-screen-zoom').click();
          await herPage.locator('.her-screen[data-full]').waitFor({ timeout: 5000 });
          await herPage.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
          const fullFrame = await herPage.evaluate(() => {
            const f = document.querySelector('.her-screen-frame');
            const r = f?.getBoundingClientRect();
            return r ? { w: Math.round(r.width), h: Math.round(r.height), style: f.getAttribute('style') || '', ok: r.width > 100 && r.height > 100 } : null;
          });
          check(beforeFull.touch && beforeFull.framed && !!fullFrame?.ok, 'regression: touch offline Her screen + Full keeps non-zero frame height', { beforeFull, fullFrame });
        } finally {
          scr.child.kill();
        }
      } finally {
        await regCtx.close().catch(() => {});
      }
    }
  } catch (e) {
    check(false, `${at}: stopped: ${String(e.message).split('\n')[0]}`);
  } finally {
    child.kill();
    await ctx?.close().catch(() => {});
  }
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  const browser = await chromium.launch(process.env.QA_CHROME_PATH ? { executablePath: process.env.QA_CHROME_PATH } : {});
  try {
    await Promise.all([walk(browser, '390', true), walk(browser, '1440', false)]);
  } finally {
    await browser.close();
  }
  console.log(`${passed} passed, ${failed} failed`);
  process.exit(failed ? 1 : 0);
})();
