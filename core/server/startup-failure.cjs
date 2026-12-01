'use strict';
// noevia#2275: the one startup line that names why Core's readiness or initialisation failed, so an
// intermittent boot failure (a race with the front's project store, say) can be settled from the log.
// Names the error class, its code and the first line of its message, bounded; credentials in a URL
// (userinfo, query) are removed. Never the stack, never a request or user content.
const MAX = 240;

function describeStartupFailure(error) {
  if (error === null || error === undefined) return 'unknown error';
  const name = typeof error?.name === 'string' && error.name ? error.name : typeof error;
  const code = typeof error?.code === 'string' && /^[A-Za-z0-9_.-]{1,64}$/.test(error.code) ? ` ${error.code}` : '';
  let message = '';
  try { message = String(error?.message ?? (typeof error === 'string' ? error : '')); } catch { /* unprintable */ }
  message = message.split(/\r?\n/, 1)[0]
    .replace(/(\b[a-z][a-z0-9+.-]*:\/\/)[^\s/@]*@/gi, '$1')
    .replace(/\?[^\s)]*/g, '?')
    .replace(/[\u0000-\u001f\u007f]/g, ' ')
    .slice(0, MAX);
  return `${name}${code}${message ? `: ${message}` : ''}`;
}

module.exports = { describeStartupFailure };
