#!/usr/bin/env node
// Runs the browser QA scripts in qa/ for CI (.github/workflows/qa-browser.yml) and prints one line per script:
//   pass <name> ...  |  FAIL <name> ...  |  skipped <name>: <reason>
// Every qa/*.cjs is accounted for: it runs, or it is named in scripts/qa-ci/skip.txt with the reason (a script that needs
// something CI cannot give). A skip entry whose script is gone, or without a reason, is an error, so the list cannot rot.
//
// A script passes only if ALL of these hold; anything else is a FAIL, so a failing script cannot pass unnoticed:
//   - it exited 0 within its time limit (a killed or timed-out script fails),
//   - it printed no line that starts with FAIL or "not ok" (the harness prints one per failed check),
//   - it printed at least one pass line: PASS ... (the harness), ok ..., "<name>: PASS", "N checks passed" or "...: passed"
//     (a script that checks nothing, or says nothing, is not a pass).
// A failed script is run once more if there is time; a pass on the second try is printed as such ("ONLY ON THE 2ND TRY"), a
// real failure fails twice.
//
// Environment (the workflow sets these; qa/v2-smoke.cjs shows what a script reads):
//   QA_DIST            built client the scripts serve (npm run build: dist/ with ui-v2.html and index.html)
//   PLAYWRIGHT_MODULE  the pinned playwright package               QA_CHROME_PATH   the browser binary
//   QA_APP_ROOT        the checkout under test (default: this one)
//   QA_SCRIPTS         optional list (space/comma separated) to run instead of the default set; skip.txt is then ignored
//   QA_SHOTS_ROOT      screenshots root (default qa-shots-ci); passing scripts' folders are removed, so only failures stay
//   QA_JOBS            scripts at once (default 4)   QA_SCRIPT_TIMEOUT_S  per script (default 240)   QA_DEADLINE_S  whole run (default 780)
'use strict';
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawn } = require('node:child_process');

const ROOT = path.resolve(process.env.QA_APP_ROOT || path.join(__dirname, '../..')); // the tree under test (its qa/ is what runs)
const QA = path.join(ROOT, 'qa');
const SKIP_FILE = path.join(__dirname, 'skip.txt');
const num = (v, d) => (Number.isFinite(Number(v)) && Number(v) > 0 ? Number(v) : d);
const JOBS = num(process.env.QA_JOBS, 4);
const SCRIPT_TIMEOUT_MS = num(process.env.QA_SCRIPT_TIMEOUT_S, 240) * 1000;
const DEADLINE_MS = Date.now() + num(process.env.QA_DEADLINE_S, 780) * 1000;
const SHOTS_ROOT = path.resolve(ROOT, process.env.QA_SHOTS_ROOT || 'qa-shots-ci');
const NAME = /^[A-Za-z0-9][A-Za-z0-9._-]*\.cjs$/;
const PASS_LINE = /^(PASS|ok)\b|: (PASS|pass|passed|ok)\b|\bchecks? passed\b|\bQA passed\b/;

/** A refusal to run is red, and is written where a reviewer reads the run (a red run with no row is not proof of anything). */
function die(message) {
  console.error(`qa-ci: ${message}`);
  if (process.env.GITHUB_STEP_SUMMARY) fs.appendFileSync(process.env.GITHUB_STEP_SUMMARY, `### Browser QA did not run\n\n${message}\n`);
  process.exit(2);
}

function readSkips() {
  const skips = new Map();
  fs.readFileSync(SKIP_FILE, 'utf8').split('\n').forEach((raw, i) => {
    const line = raw.trim();
    if (!line || line.startsWith('#')) return;
    const m = /^(\S+)\s+(\S.*)$/.exec(line);
    if (!m || !NAME.test(m[1])) die(`${path.relative(ROOT, SKIP_FILE)}:${i + 1}: expected "<script>.cjs <reason>"`);
    if (skips.has(m[1])) die(`${path.relative(ROOT, SKIP_FILE)}:${i + 1}: ${m[1]} is listed twice`);
    skips.set(m[1], m[2]);
  });
  return skips;
}

const all = fs.readdirSync(QA).filter((f) => f.endsWith('.cjs')).sort();
const requested = (process.env.QA_SCRIPTS || '').split(/[\s,]+/).filter(Boolean)
  .map((s) => s.replace(/^qa\//, '')).map((s) => (s.endsWith('.cjs') ? s : `${s}.cjs`));
let toRun, skipped = [];
if (requested.length) {
  for (const n of requested) {
    if (!NAME.test(n)) die(`"${n}" is not a script name (letters, digits, dot, dash, underscore; ends in .cjs)`);
    if (!all.includes(n)) die(`qa/${n} does not exist in this checkout (take it from another ref with qa_ref)`);
  }
  toRun = [...new Set(requested)];
} else {
  const skips = readSkips();
  for (const n of skips.keys()) if (!all.includes(n)) die(`skip.txt names ${n}, which is not in qa/ (remove the entry)`);
  toRun = all.filter((n) => !skips.has(n));
  skipped = all.filter((n) => skips.has(n)).map((n) => [n, skips.get(n)]);
}
if (!toRun.length) die('nothing to run');
for (const v of ['QA_DIST', 'PLAYWRIGHT_MODULE', 'QA_CHROME_PATH']) if (!process.env[v]) die(`${v} is not set`);
if (!fs.existsSync(path.join(process.env.QA_DIST, 'index.html'))) die(`QA_DIST has no index.html: ${process.env.QA_DIST}`);

fs.rmSync(SHOTS_ROOT, { recursive: true, force: true });
fs.mkdirSync(SHOTS_ROOT, { recursive: true });

// Every script runs in a process group of its own (so a timeout can kill it and everything it started, its stub server included). If this runner is
// stopped instead (the job's time limit, Ctrl-C, a closed terminal), those groups would be left running, so they are all ended on the way out.
const live = new Set();
const reapAll = () => { for (const pid of live) { try { process.kill(-pid, 'SIGKILL'); } catch { /* gone */ } } live.clear(); };
process.on('exit', reapAll);
for (const [sig, code] of [['SIGTERM', 143], ['SIGINT', 130], ['SIGHUP', 129]]) process.on(sig, () => { reapAll(); process.exit(code); });

let portCounter = 0;
const nextPort = () => 24000 + 4 * (portCounter++);

/** Runs one script; resolves { name, ok, reason, seconds, checks, output }. */
function runScript(name) {
  return new Promise((resolve) => {
    const shots = path.join(SHOTS_ROOT, name.replace(/\.cjs$/, ''));
    fs.mkdirSync(shots, { recursive: true });
    const port = nextPort(); // a port of its own for every run, below the range the system hands out to outgoing connections
    const started = Date.now();
    const child = spawn(process.execPath, [path.join('qa', name)], {
      cwd: ROOT, detached: true, stdio: ['ignore', 'pipe', 'pipe'],
      env: { ...process.env, QA_RUNNER_PID: String(process.pid), QA_PORT: String(port), QA_SHOTS: shots, QA_SCREENSHOTS: shots, QA_SCREENSHOT: shots, QA_SHOT_ON_CLOSE: '1', CI: '1' },
    });
    live.add(child.pid);
    let output = '', timedOut = false, sawFail = '';
    const keep = (d) => {
      const hit = /(?:^|\n)\s*((?:FAIL\b|not ok\b)[^\n]*)/.exec(String(d));
      if (hit && !sawFail) sawFail = hit[1];
      output += d; if (output.length > 400000) output = `${output.slice(0, 100000)}\n[...cut...]\n${output.slice(-200000)}`; };
    child.stdout.on('data', keep);
    child.stderr.on('data', keep);
    // No script may run past the run deadline (plus a few seconds), so the job's own time limit never cuts the table off.
    const limit = Math.min(SCRIPT_TIMEOUT_MS, Math.max(5000, DEADLINE_MS - Date.now() + 5000));
    const timer = setTimeout(() => { timedOut = true; try { process.kill(-child.pid, 'SIGKILL'); } catch { /* gone */ } }, limit);
    const finish = (code, signal) => {
      clearTimeout(timer);
      try { process.kill(-child.pid, 'SIGKILL'); } catch { /* nothing left */ }
      live.delete(child.pid);
      const lines = output.split('\n');
      const failLine = sawFail || lines.find((l) => /^\s*(FAIL\b|not ok\b)/.test(l));
      const checks = lines.filter((l) => PASS_LINE.test(l.trim())).length;
      let reason = '';
      if (timedOut) reason = `timed out after ${Math.round(limit / 1000)}s`;
      else if (signal) reason = `killed by ${signal}`;
      else if (code !== 0) reason = `exit code ${code}`;
      else if (failLine) reason = 'exit 0 but printed a FAIL line';
      else if (!checks) reason = 'exit 0 but printed no PASS line (it checked nothing, or uses another output format)';
      if (failLine) reason += `${reason ? '; ' : ''}${failLine.trim().slice(0, 200)}`;
      resolve({ name, ok: !reason, reason, failLine, seconds: Math.round((Date.now() - started) / 1000), checks, output });
    };
    child.on('error', (e) => { output += `\nspawn error: ${e.message}`; finish(1, null); });
    child.on('close', finish);
  });
}

async function runWithRetry(name) {
  const first = await runScript(name);
  // A script that fails is run once more if there is time: a hiccup under load passes the second time and is printed as
  // such (never hidden); a real failure fails both times and the run is red.
  if (first.ok || DEADLINE_MS - Date.now() < 120000) return first;
  const second = await runScript(name);
  return second.ok ? { ...second, flaky: first.reason } : { ...second, reason: `${second.reason} (first try: ${first.reason})` };
}

(async () => {
  const results = new Map();
  const queue = [...toRun];
  const workers = Array.from({ length: Math.min(JOBS, queue.length, Math.max(1, os.cpus().length * 2)) }, async () => {
    while (queue.length) {
      const name = queue.shift();
      if (Date.now() >= DEADLINE_MS) { results.set(name, { name, ok: false, reason: 'not run: the run deadline passed', seconds: 0, checks: 0, output: '' }); continue; }
      const r = await runWithRetry(name);
      results.set(name, r);
      if (r.ok) fs.rmSync(path.join(SHOTS_ROOT, name.replace(/\.cjs$/, '')), { recursive: true, force: true });
      // Progress as it happens, so a hung run shows where it stopped.
      console.log(`  done ${name}: ${r.ok ? 'pass' : 'FAIL'} (${r.seconds}s)`);
    }
  });
  await Promise.all(workers);

  console.log('\n===== browser QA results =====');
  const rows = [...toRun.map((n) => results.get(n)), ...skipped.map(([name, reason]) => ({ name, skip: reason }))].sort((a, b) => a.name.localeCompare(b.name));
  for (const r of rows) {
    if (r.skip) console.log(`skipped ${r.name}: ${r.skip}`);
    else if (r.ok) console.log(`pass    ${r.name} (${r.checks} checks, ${r.seconds}s${r.flaky ? `; ONLY ON THE 2ND TRY, first try: ${r.flaky}` : ''})`);
    else console.log(`FAIL    ${r.name} (${r.seconds}s): ${r.reason}`);
  }
  const failed = rows.filter((r) => !r.skip && !r.ok);
  const passed = rows.filter((r) => !r.skip && r.ok);
  const flaky = passed.filter((r) => r.flaky).length;
  const total = `${passed.length} passed${flaky ? ` (${flaky} only on a second try)` : ''}, ${failed.length} failed, ${skipped.length} skipped, ${rows.length} scripts`;
  console.log(`\n${total}`);
  if (process.env.GITHUB_STEP_SUMMARY) {
    const md = [`### Browser QA: ${total}`, '', '| script | result |', '|---|---|',
      ...rows.map((r) => `| ${r.name} | ${r.skip ? `skipped: ${r.skip}` : r.ok ? `pass (${r.checks} checks${r.flaky ? `; only on the 2nd try, first try: ${r.flaky.replace(/\|/g, '\\|')}` : ''})` : `**FAIL**: ${r.reason.replace(/\|/g, '\\|')}`} |`)].join('\n');
    fs.appendFileSync(process.env.GITHUB_STEP_SUMMARY, `${md}\n`);
  }

  for (const r of failed) {
    console.log(`\n::group::output of failed ${r.name}`);
    console.log(r.output.split('\n').slice(-60).join('\n'));
    console.log('::endgroup::');
  }
  process.exit(failed.length ? 1 : 0);
})();
