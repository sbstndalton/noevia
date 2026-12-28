'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const { chatOnly } = require('./chat-only.cjs');
const ON = { NOEVIA_FEATURE_SIGN_IN_OTHER_ANSWERS: '1' };

test('an answer rests on the chat alone only where the project has nothing that could have been shown to the model', () => {
  const says = (turn, env = ON) => chatOnly({ provider: { id: 'home' }, own: 'home', ...turn, env });
  assert.equal(says({}), true, 'a chat outside a project');
  assert.equal(says({ project: { id: 'p', files: [], assets: [], instructions: 'x', memories: ['y'] } }), true);
  for (const [what, project] of [['a file', { files: [{ name: 'a.md' }] }], ['a picture', { assets: [{ id: 'img-1' }] }], ['a list that is none', { files: 'x' }], ['its Code tasks', { sharedContext: { chat: true } }]]) assert.equal(says({ project: { id: 'p', ...project } }), undefined, what);
  assert.equal(says({ routeTarget: { route: 'cloud', reason: 'mode' } }), true);
  for (const routeTarget of [{ route: 'local', reason: 'sensitive-rule' }, {}, { route: 'x' }]) assert.equal(says({ routeTarget }), undefined, 'kept here');
  assert.equal(says({ provider: { id: 'x', machine: { id: 'm' } } }), true, 'a machine');
  assert.equal(says({ provider: { id: 'x', external: true }, routeTarget: { route: 'cloud' } }), true, 'the cloud model');
  for (const provider of [undefined, null, {}, { id: 'added', baseUrl: 'http://box/v1' }, { id: 'added', external: true }]) assert.equal(says({ provider }), undefined, 'an address somebody added');
  for (const env of [{}, { NOEVIA_FEATURE_SIGN_IN_OTHER_ANSWERS: '0' }, { NOEVIA_FEATURE_SIGN_IN_OTHER_ANSWERS: '' }]) assert.equal(says({}, env), undefined, 'switched off, nothing is said');
});
