'use strict';
// One chat open in two tabs, every order of actions (two-tabs-play.cjs): a chat whose oldest messages are in the archive.
const { everyOrder } = require('./two-tabs-play.cjs');

everyOrder([
  ['the first question is archived meanwhile', { archived: 2, kept: true }],
  ['the archive ends between a question and its answer', { archived: 3 }],
  ['each save moves the oldest messages to the archive', { limit: 5 }],
]);
