#!/usr/bin/env node
// The next front end's frame with very large letters, on a phone on its side, and on a tablet: one PASS line for each thing. The code, and what it needs, is in v2-next.cjs, which does the phones by itself.
//   npm run build && node qa/v2-next-small.cjs
'use strict';
process.env.QA_PART = 'small';
require('./v2-next.cjs');
