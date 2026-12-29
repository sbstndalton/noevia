#!/usr/bin/env node
'use strict';
// Makes dist-alive: a copy of the built app with the living background (src/v2/dust) added in its one place, so it can be looked at and measured while the app itself doesn't
// have it. Every browser check runs on it with QA_DIST=<that folder>.   npm run build && node qa/alive-dist.cjs [folder]
const fs = require('node:fs');
const path = require('node:path');

const WEB = path.join(__dirname, '..'), FROM = path.resolve(process.env.QA_DIST || path.join(WEB, 'dist')), TO = path.resolve(process.argv[2] || path.join(WEB, 'dist-alive'));
const esbuild = require(require.resolve('esbuild', { paths: [require.resolve('vite')] }));
fs.rmSync(TO, { recursive: true, force: true });
fs.cpSync(FROM, TO, { recursive: true });
esbuild.buildSync({ entryPoints: [path.join(__dirname, 'alive-mount.tsx')], bundle: true, minify: true, format: 'iife', target: 'es2022', jsx: 'automatic', outfile: path.join(TO, 'alive.js'), loader: { '.woff2': 'dataurl', '.svg': 'dataurl' },
  define: { 'process.env.NODE_ENV': '"production"', 'import.meta.env.DEV': 'false', 'import.meta.env.PROD': 'true', 'import.meta.env.MODE': '"production"', 'import.meta.env.BASE_URL': '"/"' }, logLevel: 'warning' });
const own = fs.existsSync(path.join(TO, 'alive.css')) ? fs.readFileSync(path.join(TO, 'alive.css'), 'utf8') : '';
fs.writeFileSync(path.join(TO, 'alive.css'), own + fs.readFileSync(path.join(__dirname, 'alive.css'), 'utf8'));
const page = path.join(TO, 'ui-v2.html'), html = fs.readFileSync(page, 'utf8');
if (!html.includes('</head>')) throw new Error('no head in ui-v2.html');
fs.writeFileSync(page, html.replace('</head>', '<link rel="stylesheet" href="/alive.css"><script defer src="/alive.js"></script></head>'));
console.log(`${TO}: ${Math.round(fs.statSync(path.join(TO, 'alive.js')).size / 1024)} KB of script`);
