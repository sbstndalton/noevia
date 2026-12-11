'use strict';

const { denied } = require('./guard.cjs');

async function buildPack({ task, paths = [], files = [], failingTest, tree }, { maxTokens = 6000, lstat } = {}) {
  const touched = [...paths, ...files.map(file => file.path)];
  const refused = () => Object.assign(Error('protected pack path'), { code: 'DENIED' });
  if (denied(touched).length) throw refused();
  const inspected = new Set();
  for (const path of touched) {
    let prefix = '';
    for (const part of path.split('/')) {
      prefix = prefix ? prefix + '/' + part : part;
      if (inspected.has(prefix)) continue;
      inspected.add(prefix);
      try {
        if ((await lstat(prefix)).isSymbolicLink()) throw refused();
      } catch (error) {
        if (error.code !== 'ENOENT') throw error;
      }
    }
  }
  if (!Number.isSafeInteger(maxTokens) || maxTokens < 0) throw new RangeError('invalid pack ceiling');
  const limit = Math.floor(maxTokens * 2.5);
  const parts = [
    ['Task', task],
    ['Failing test', failingTest],
    ...files.map(({ path, content }) => [path, content]),
    ['Tree', tree],
  ].filter(([, content]) => content !== undefined && content !== '');
  const dropped = [];
  let text;
  for (;;) {
    const notice = dropped.length ? 'Dropped: ' + dropped.join(', ') + '.' : '';
    text = [...parts.map(([name, content]) => '## ' + name + '\n' + content), notice]
      .filter(Boolean).join('\n\n');
    if (text.length <= limit || parts.length <= 1) break;
    dropped.push(parts.pop()[0]);
  }
  if (text.length > limit) {
    const notice = '\n\n[Context truncated]';
    text = limit >= notice.length ? text.slice(0, limit - notice.length) + notice : text.slice(0, limit);
  }
  return { text, estimatedTokens: Math.ceil(text.length / 2.5) };
}

module.exports = { buildPack };
