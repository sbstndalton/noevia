'use strict';

const rules = require('./deny.json').map(pattern => new RegExp(pattern, 'i'));

function denied(paths) {
  return paths.filter(path => typeof path !== 'string' || !path ||
    /[\\:\x00-\x1f\x7f]/.test(path) ||
    path.split('/').some(part => !part || part === '.' || part === '..') ||
    rules.some(rule => rule.test(path)));
}

module.exports = { denied };
