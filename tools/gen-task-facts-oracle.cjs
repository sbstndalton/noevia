#!/usr/bin/env node
// Test-oracle glue only: records what noevia-core's rust-task-facts.cjs (createTaskFactsBridge) answers to
// POST /internal/tasks/facts for every combination of surface, role, flag and front ownership, with synthetic
// services (QA data only; nothing is opened). Port queue 02 (noevia#2976). bins/noevia-server/src/task_routes.rs
// (`native_reply`) replays every case; `node` is the only thing it runs.
//
//   node tools/gen-task-facts-oracle.cjs <noevia-core checkout> <output.json>
//   node tools/gen-task-facts-oracle.cjs <noevia-core checkout> --check <fixture.json>
'use strict';
const fs = require('node:fs');
const path = require('node:path');

const core = path.resolve(process.argv[2] || '');
const checkAt = process.argv[3] === '--check' ? process.argv[4] : null;
const out = checkAt ? null : process.argv[3];
if (!process.argv[2] || (!out && !checkAt)) throw Error('usage: gen-task-facts-oracle.cjs <core> <output.json> | --check <fixture.json>');
const { createTaskFactsBridge, PATH, FLAGS } = require(path.join(core, 'server', 'rust-task-facts.cjs'));

const SECRET = 'synthetic-store-token-0123456789abcdef';
const FACTS = { approvals: {}, qa: true };
const cases = [];
(async () => {
  for (const surface of ['code', 'browser']) {
    for (const admin of [false, true]) {
      for (const enabled of [false, true]) {
        for (const owns of [false, true]) {
          let asked = [];
          const handle = createTaskFactsBridge({
            secret: SECRET,
            asUser: async (user, fn) => { asked.push(user); return fn(); },
            features: { enabled: (name) => { asked.push(name); return enabled; } },
            services: { code: { facts: () => FACTS }, browser: { facts: () => FACTS } },
            workspace: () => 'qa-workspace', log: () => {},
            frontOwns: () => owns, browserOwns: () => owns,
            json: (res, status, body) => { res.reply = { status, body }; },
            readJson: async () => ({ user: 'qa-user', surface, admin }),
          });
          const req = { url: PATH, method: 'POST', headers: { 'x-noevia-store-token': SECRET }, socket: { remoteAddress: '127.0.0.1' } };
          const res = {};
          if (await handle(req, res) !== true) throw Error('not handled');
          cases.push({ surface, admin, enabled, owns, reply: res.reply, flag: FLAGS[surface], asked });
        }
      }
    }
  }
  const text = JSON.stringify({ source: 'core server/rust-task-facts.cjs', cases }, null, 2) + '\n';
  if (checkAt) { if (fs.readFileSync(checkAt, 'utf8') !== text) { console.error('fixture differs'); process.exit(1); } }
  else if (out === '-') process.stdout.write(text); else fs.writeFileSync(out, text);
})();
