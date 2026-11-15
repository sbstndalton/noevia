#!/usr/bin/env node
'use strict';
// Oracle for tests/budget_get.rs: noevia-core's own inference-budget.cjs createInferenceBudget, run over
// fixtures/budget-get-cases.json. The settings store is a stub that answers, read by read, what better-sqlite3's
// `db.prepare('SELECT value FROM settings WHERE key=?').get(key)?.value` gives for each storage class (features.cjs
// settingsStore); /proc/meminfo and the environment are the case's. reads[0] is the read createInferenceBudget makes
// at its start, every later read is one get(). Node built-ins only, nothing from node_modules.
//
//   NOEVIA_CORE_CHECKOUT=<noevia-core checkout> node crates/model-writes/tests/budget-get-oracle.cjs <cases.json>
//
// stdout: [{ name, startupLogs: [...], gets: [{ get, logs: [...] }] }] in case order.
const fs = require('node:fs');
const path = require('node:path');

const checkout = process.env.NOEVIA_CORE_CHECKOUT;
if (!checkout) {
  process.stderr.write('Set NOEVIA_CORE_CHECKOUT to a noevia-core checkout.\n');
  process.exit(2);
}
const { createInferenceBudget } = require(path.join(path.resolve(checkout), 'server', 'inference-budget.cjs'));
const DEFAULT_MEMINFO = 'MemTotal:       67108864 kB\nMemAvailable:   1 kB\n';

function stored(row) {
  switch (row.class) {
    case 'missing': return undefined;
    case 'null': return null;
    case 'integer': return Number(row.value);
    case 'real': return row.value;
    // better-sqlite3 hands TEXT over as a string decoded from UTF-8 (a bad sequence becomes U+FFFD).
    case 'text': return row.base64 !== undefined ? Buffer.from(row.base64, 'base64').toString('utf8') : row.text;
    case 'blob': return Buffer.from(row.base64 || '', 'base64');
    case 'throws': throw new Error('qa storage detail that must not be logged');
    default: throw new Error(`unknown storage class ${row.class}`);
  }
}

const { cases } = JSON.parse(fs.readFileSync(process.argv[2], 'utf8'));
const out = cases.map((c) => {
  let step = 0;
  const logs = [];
  const store = { get: () => stored(c.reads[step]), set: () => { throw new Error('the oracle writes nothing'); } };
  const env = c.env === undefined ? {} : { INFERENCE_MEMORY_BUDGET_GIB: c.env };
  const readMeminfo = () => {
    if (c.meminfo === null) throw new Error('ENOENT');
    return c.meminfo === undefined ? DEFAULT_MEMINFO : c.meminfo;
  };
  const budget = createInferenceBudget({ store, env, readMeminfo, log: (m) => logs.push(String(m)) });
  const result = { name: c.name, startupLogs: logs.splice(0), gets: [] };
  for (step = 1; step < c.reads.length; step += 1) {
    const got = budget.get();
    result.gets.push({ get: got, logs: logs.splice(0) });
  }
  return result;
});
process.stdout.write(`${JSON.stringify(out)}\n`);
