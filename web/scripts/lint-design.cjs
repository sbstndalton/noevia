#!/usr/bin/env node
'use strict';
// Deterministic design checks kept from a one-off Impeccable 4.1.0 triage (D4, 2026-09-17).
// Dev-only, no dependencies, never shipped in the image. Usage: npm run lint:design [paths...]
//
// Rules:
//   side-tab       a colored border of 2px+ on one side of a box — the most recognisable
//                  "generated UI" accent. Blockquotes are exempt (a quotation rule is typography).
//   overshoot-ease cubic-bezier control points outside 0..1 on the y axis (bounce/elastic motion).
//   gradient-text  background-clip: text.
//   type-scale     letters in px (they do not follow the browser's text size): font-size, line-height, the font shorthand, and the tokens --text-* and --fs-*. A px
//                  limit from 110 % of the size on is fine: min(1rem, 18px); a lower one, or a size that only follows the screen (4vw), is not. Or a font-size in rem off the type scale (16 px is 1rem; tokens.css --text-*); em, %
//                  and keywords stay allowed because they are relative to a scale step.
//                  In a script: fontSize as a number or in px.
//   letter-room    a fixed height in px on what sets a size of letters: with larger letters they run out of it. min-height, or a height that grows: max(20px, 1rem + 4px).
//                  A px limit (max-height) and 1px (hidden from view) are fine.
//   font-weight    a weight other than 400/500/580/600/700 (580: the variable title weight, #951). A weight may
//                  come from a --*-weight token (theme families pick their display weight, #249);
//                  the token's own declaration is then held to the same four weights.
//   transition-all `transition: all` or `transition-property: all`, or a shorthand with no property
//                  (which means all): name what animates (#247). motion.css is exempt from both
//                  motion rules: it holds the reduced-motion floor and describes the contract.
//   motion-token   a literal duration in a transition or animation; use the motion contract in
//                  tokens.css (--motion-immediate/-quick/-considered/-async). tokens.css defines them.
//   undefined-token  var(--x) where --x is defined in no stylesheet or script (a fallback such as
//                  var(--surface, #fff) then silently pins one theme's colour).
//   backdrop-scrim a modal ::backdrop with a literal rgba()/hex background or a literal blur()
//                  instead of var(--scrim) / var(--scrim-blur) (#346), so Reduce transparency
//                  and Increase contrast cannot flatten it from one place. Family/theme overlays
//                  ([data-family], :has(), :root:not()) on an already-tokenized base rule are exempt.
//   radius-token   a border-radius (or a corner longhand) that does not come from the shape tokens
//                  (#529), so one family's corners drift apart. Each corner value must be
//                  var(--radius-*) with no literal fallback, a calc()/max()/min()/clamp() built on
//                  a --radius-* token (a concentric inset; --nx-radius-* is the next front end's, in tokens.css too), or one of RADIUS_ALLOW: 0 (square),
//                  50% (circle), 999px (pill; prefer var(--radius-pill)) and inherit.
//                  tokens.css defines the tokens and is exempt.
// Silence a deliberate case on the line itself or the line above:  /* design-lint: allow <rule> — reason */
const fs = require('node:fs');
const path = require('node:path');

function* files(target) {
  const stat = fs.statSync(target);
  if (stat.isFile()) { if (/\.(css|tsx?|js)$/.test(target) && !/\.min\.js$/.test(target)) yield target; return; }
  for (const entry of fs.readdirSync(target, { withFileTypes: true })) {
    if (entry.name === 'node_modules' || entry.name.startsWith('.')) continue;
    yield* files(path.join(target, entry.name));
  }
}

// The sizes a font-size may use, in px at 100 %, written in rem (the classic --text-* scale; the classic stylesheets that defined it were removed, v2 sets its sizes with Tailwind and is checked by lint:v2).
// 14.5: the concept page's small lines under a question (next front end, 30 Dec 2026: its values are taken over, not rounded).
const TYPE_SCALE = new Set([11, 12, 13, 14, 14.5, 15, 16, 17, /* the page's name in the next front end */ 19, 20, 22, /* the plus in its message box */ 24, 26, /* the name of a task there */ 27, 32, 40, 52]);
// #951: 580 is the variable-font title weight from the reference (page titles, section headings).
const WEIGHTS = new Set(['400', '500', '580', '600', '700', 'normal', 'bold', 'inherit']);
// #529: the only literal corners a component may write. Everything else reads a --radius-* role.
const RADIUS_ALLOW = new Set(['0', '0px', '50%', '999px', 'inherit']);
const RADIUS_DECL = /(?<![-\w])(border(?:-(?:top|bottom)-(?:left|right)|-(?:start|end)-(?:start|end))?-radius)\s*:\s*([^;}]*)/g;

/** The corner values of a border-radius declaration that do not come from the shape tokens. */
function untokenizedRadii(value) {
  const parts = [];
  let depth = 0, current = '';
  for (const ch of value.replace(/!important/, '').trim()) {
    if (ch === '(') depth++;
    if (ch === ')') depth--;
    if (depth === 0 && (/\s/.test(ch) || ch === '/')) { if (current) parts.push(current); current = ''; continue; }
    current += ch;
  }
  if (current) parts.push(current);
  return parts.filter((part) => !(RADIUS_ALLOW.has(part)
    || /^var\(\s*--(?:nx-)?radius-[\w-]+\s*\)$/.test(part)
    || (/^(calc|max|min|clamp)\(/.test(part) && /var\(\s*--(?:nx-)?radius-[\w-]+\s*\)/.test(part) && !/var\(\s*--(?:nx-)?radius-[\w-]+\s*,/.test(part))));
}

/** Why a size of letters doesn't grow with the browser's text size, or null. From the inside out, a function with a part in rem, em, % or a token counts as growing; one that
 *  only follows the screen doesn't, and neither does one with a px limit below 110 % of its own normal size: min(1rem, 16px) is 16 px for good. */
function fixedLetters(value) {
  let rest = value, capped = null;
  for (let was = ''; was !== rest;) {
    was = rest;
    rest = rest.replace(/([\w-]*)\(([^()]*)\)/g, (whole, name, inside) => {
      if (name === 'var') return ' grows ';
      if (!/[\d.](?:rem|em|%)|\bgrows\b/.test(inside)) return ` ${inside} `;
      if (name === 'min' || name === 'clamp') {
        const parts = inside.split(',').map((x) => x.trim()), sizes = parts.filter((x) => /^[\d.]+rem$/.test(x)).map((x) => parseFloat(x) * 16);
        const limits = (name === 'min' ? parts : parts.slice(-1)).filter((x) => /^[\d.]+px$/.test(x)).map(parseFloat);
        if (sizes.length && limits.length && Math.min(...limits) < Math.min(...sizes) * 1.1) capped ??= `${whole.trim()} stops at ${Math.min(...limits)}px, its normal size or little more`;
      }
      return ' grows ';
    });
  }
  const px = rest.match(/(?<![\w.-])[\d.]+px\b/)?.[0];
  if (px && parseFloat(px)) return `${px} does not follow the browser's text size; write ${parseFloat(px) / 16}rem`;
  const screen = rest.match(/(?<![\w.-])[\d.]+(?:[dsl]?v(?:w|h|i|b|min|max)|cq\w+)\b/)?.[0];
  if (screen) return `${screen} follows only the screen, not the browser's text size; give it a part in rem`;
  return capped && `${capped}; a limit from 110 % on, or a written reason`;
}
/** A height in px that nothing beside it lets grow, or null. One that follows the screen has its own reason. */
function fixedHeight(value) {
  let rest = value;
  for (let was = ''; was !== rest;) { was = rest; rest = rest.replace(/[\w-]*\(([^()]*)\)/g, (whole, inside) => (/^var\(/.test(whole) || /[\d.](?:rem|em|%|[a-z]*v[wh]|cq\w+)|\bgrows\b/.test(inside) ? ' grows ' : ` ${inside} `)); }
  return rest.match(/(?<![\w.-])[\d.]+px\b/)?.[0] ?? null;
}

function lint(text, file = '') {
  const findings = [];
  const lines = text.split('\n');
  let selector = '';
  const allowed = (i, rule) => [lines[i], lines[i - 1] || ''].some((l) => new RegExp(`design-lint: allow ${rule}\\b`).test(l));
  lines.forEach((line, i) => {
    const open = line.lastIndexOf('{');
    if (open >= 0) selector = line.slice(0, open).trim() || selector;
    const push = (rule, message) => { if (!allowed(i, rule)) findings.push({ file, line: i + 1, rule, message, snippet: line.trim().slice(0, 160) }); };
    for (const m of line.matchAll(/border-(left|right|inline-start|inline-end)(-width)?\s*:\s*([^;}]*)/g)) {
      const width = m[3].match(/(\d+(?:\.\d+)?)px/);
      if (width && Number(width[1]) >= 2 && !/blockquote/i.test(selector)) push('side-tab', `${m[3].trim()} on one side of ${selector || 'a box'}`);
    }
    for (const m of line.matchAll(/cubic-bezier\(\s*([-\d.]+)\s*,\s*([-\d.]+)\s*,\s*([-\d.]+)\s*,\s*([-\d.]+)\s*\)/g)) {
      const [y1, y2] = [Number(m[2]), Number(m[4])];
      if (y1 < 0 || y1 > 1 || y2 < 0 || y2 > 1) push('overshoot-ease', `${m[0]} overshoots; use an ease-out curve`);
    }
    for (const _ of line.matchAll(/background-clip\s*:\s*text/g)) push('gradient-text', 'gradient text');
    // #346: a modal ::backdrop dims the page behind it; every one of those rules should read
    // --scrim / --scrim-blur (tokens.css) instead of its own rgba()/blur(), so Reduce
    // transparency and Increase contrast can flatten every dialog's scrim from one place.
    // Family/theme overlays that layer onto an already-tokenized base rule ([data-family],
    // :has(), :root:not()) are a separate, pre-existing dialog-sheet system (#249) and are
    // exempt here rather than folded into this fix.
    for (const m of line.matchAll(/([^{};]*::backdrop[^{};]*)\{([^}]*)\}/g)) {
      const sel = m[1].trim();
      if (/\[data-family|:has\(|:root:not\(/.test(sel)) continue;
      const body = m[2];
      const bg = body.match(/background(?:-color)?\s*:\s*([^;]+)/);
      if (bg && /rgba?\(|#[0-9a-fA-F]{3,8}\b/.test(bg[1]) && !/var\(\s*--scrim\b/.test(bg[1])) push('backdrop-scrim', `${sel}::backdrop background ${bg[1].trim()} bypasses the --scrim token`);
      const bf = body.match(/backdrop-filter\s*:\s*([^;]+)/);
      if (bf && /blur\(/.test(bf[1]) && !/var\(\s*--scrim-blur\b/.test(bf[1])) push('backdrop-scrim', `${sel}::backdrop backdrop-filter ${bf[1].trim()} bypasses the --scrim-blur token`);
    }
    for (const m of line.matchAll(/(?<![-\w])font-size\s*:\s*([\d.]+)(px|rem)\b/g)) {
      if (m[2] === 'rem' && !TYPE_SCALE.has(Number(m[1]) * 16)) push('type-scale', `${m[1]}rem (${Number(m[1]) * 16} px) is off the type scale; use a --text-* token`);
    }
    for (const m of line.matchAll(/(?<![-\w])(font-size|line-height|font|--(?:text|fs)-[\w-]+)\s*:\s*([^;}]*)/g)) {
      const why = fixedLetters(m[2]);
      if (why) push('type-scale', `${m[1]}: ${why}`);
    }
    if (/\.[jt]sx?$/.test(file)) for (const m of line.matchAll(/\bfontSize\s*:\s*['"`]?([\d.]+)(?:px)?['"`]?\s*(?=[,}]|$)/g)) push('type-scale', `fontSize: ${m[1]} px does not follow the browser's text size; write '${Number(m[1]) / 16}rem', or a class`);
    for (const m of line.matchAll(/(?<![-\w])font-weight\s*:\s*(var\(\s*--[\w-]*weight[\w-]*[^)]*\)|[\w]+)/g)) {
      if (!m[1].startsWith('var(') && !WEIGHTS.has(m[1])) push('font-weight', `weight ${m[1]}; use 400, 500, 600 or 700`);
    }
    for (const m of line.matchAll(/--[\w-]*weight[\w-]*\s*:\s*([\w]+)/g)) {
      if (!WEIGHTS.has(m[1])) push('font-weight', `weight token ${m[1]}; use 400, 500, 600 or 700`);
    }
    if (/\.css$/.test(file) && !/(^|\/)tokens\.css$/.test(file)) {
      for (const m of line.matchAll(RADIUS_DECL)) {
        const bad = untokenizedRadii(m[2]);
        if (bad.length) push('radius-token', `${m[1]}: ${m[2].trim().slice(0, 50)} hard-codes ${bad.join(' ')}; use a --radius-* token (0, 50%, 999px and inherit are the only literals)`);
      }
    }
    // motion.css owns the reduced-motion floor (1ms) and documents the rules in prose.
    if (/\.css$/.test(file) && !/(^|\/)motion\.css$/.test(file)) {
      for (const m of line.matchAll(/(?<![-\w])transition(-property)?\s*:\s*([^;}]*)/g)) {
        const value = m[2].trim();
        if (/^all\b|,\s*all\b/.test(value) || (!m[1] && /^(?:var\(|[\d.]+m?s\b|ease|linear|cubic-bezier)/.test(value))) push('transition-all', `transition: ${value.slice(0, 40)} animates every property; name them`);
      }
      if (!/tokens\.css$/.test(file)) for (const m of line.matchAll(/(?<![-\w])(transition|animation)(-duration|-delay)?\s*:\s*([^;}]*)/g)) {
        if (/(?<![\w.-])\d*\.?\d+m?s\b/.test(m[3].replace(/var\([^)]*\)/g, '')) && !/^\s*(none|0m?s)\s*$/.test(m[3])) push('motion-token', `${m[1]}${m[2] || ''}: ${m[3].trim().slice(0, 50)} uses a literal duration; use a --motion-* token`);
      }
    }
  });
  if (!file || /\.css$/.test(file)) {
    // A rule may run over several lines; comments keep their length, so that a place stays a line.
    const bare = text.replace(/\/\*[^]*?\*\//g, (c) => c.replace(/[^\n]/g, ' '));
    for (const rule of bare.matchAll(/\{([^{}]*)\}/g)) {
      if (!/(?<![-\w])(?:font-size|line-height|font)\s*:/.test(rule[1])) continue;
      for (const m of rule[1].matchAll(/(?<![-\w])height\s*:\s*([^;}]*)/g)) {
        const px = fixedHeight(m[1]), i = bare.slice(0, rule.index + 1 + m.index).split('\n').length - 1;
        if (px && parseFloat(px) > 1 && !allowed(i, 'letter-room')) findings.push({ file, line: i + 1, rule: 'letter-room', message: `height: ${px} does not grow with the letters in it; use min-height, or max(${px}, ...rem)`, snippet: lines[i].trim().slice(0, 160) });
      }
    }
  }
  return findings;
}

/** Cross-file: custom properties referenced but never defined (CSS, style objects or setProperty). */
function undefinedTokens(files) {
  const defined = new Set();
  for (const { text } of files) {
    for (const m of text.matchAll(/(--[\w-]+)['"]?\s*:/g)) defined.add(m[1]);
    for (const m of text.matchAll(/setProperty\(\s*['"`](--[\w-]+)/g)) defined.add(m[1]);
  }
  const findings = [];
  for (const { file, text } of files) {
    text.split('\n').forEach((line, i) => {
      for (const m of line.matchAll(/var\(\s*(--[\w-]+)/g)) if (!defined.has(m[1])) findings.push({ file, line: i + 1, rule: 'undefined-token', token: m[1], message: `${m[1]} is not defined anywhere`, snippet: line.trim().slice(0, 160) });
    });
  }
  return findings;
}

if (require.main === module) {
  const root = path.resolve(__dirname, '..');
  // public/ holds the scripts that set runtime tokens (viewport height, glass pointer position).
  const targets = process.argv.slice(2).length ? process.argv.slice(2) : [path.join(root, 'src'), path.join(root, 'public')];
  const all = [];
  const sources = [];
  for (const target of targets) for (const file of files(path.resolve(target))) sources.push({ file: path.relative(root, file), text: fs.readFileSync(file, 'utf8') });
  for (const source of sources) all.push(...lint(source.text, source.file));
  all.push(...undefinedTokens(sources));
  for (const f of all) console.error(`${f.file}:${f.line}  ${f.rule}  ${f.message}\n    ${f.snippet}`);
  console.log(all.length ? `design lint: ${all.length} finding${all.length === 1 ? '' : 's'}` : 'design lint: clean');
  process.exitCode = all.length ? 1 : 0;
}

module.exports = { lint, undefinedTokens, untokenizedRadii, TYPE_SCALE, RADIUS_ALLOW };
