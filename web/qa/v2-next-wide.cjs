#!/usr/bin/env node
// The next front end's frame on a computer: dark, light, and in German: one PASS line for each thing. The code, and what it needs, is in v2-next.cjs, which does the phones by itself.
//   npm run build && node qa/v2-next-wide.cjs
'use strict';
process.env.QA_PART = 'wide';
require('./v2-next.cjs');
