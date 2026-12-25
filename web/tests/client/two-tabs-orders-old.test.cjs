'use strict';
// One chat open in two tabs, every order of actions (two-tabs-play.cjs): messages without a time, and messages that share a mark.
const { everyOrder } = require('./two-tabs-play.cjs');

everyOrder([
  ['messages from before they had a time', { dated: false }],
  ['the same, and the server keeps the replies', { dated: false, kept: true, byText: true }],
  ['every message has the same mark', { twins: true }],
  ['the same, and the server keeps the replies', { twins: true, kept: true }],
]);
