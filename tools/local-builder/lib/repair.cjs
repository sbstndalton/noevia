'use strict';

const refused = error => ({ ok: false, error });
const stripComma = text => text.replace(/([^,\s[{])\s*,\s*$/, '$1');

function repairHazard(json) {
  const objects = [];
  // JSON.parse has already checked syntax. Scan complete tokens before serializing its values.
  for (const [token, key] of json.matchAll(/("(?:\\.|[^"\\])*")(?=\s*:)|"(?:\\.|[^"\\])*"|[{}[\]]|-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/g)) {
    if (token === '{' || token === '[') objects.push(new Set());
    else if (token === '}' || token === ']') objects.pop();
    else if (key) {
      const name = JSON.parse(key), seen = objects.at(-1);
      if (seen.has(name)) return 'duplicate object key';
      seen.add(name);
    } else if (/^-?\d/.test(token)) {
      const value = Number(token);
      if (!Number.isFinite(value) || (Number.isInteger(value) && !Number.isSafeInteger(value))) return 'number out of range';
    }
  }
  return null;
}

function repairToolArguments(text) {
  if (typeof text !== 'string') return refused('arguments must be text');
  const start = text.indexOf('{');
  if (start < 0 || /[\[\]}]/.test(text.slice(0, start))) return refused('expected one object');

  const closes = [];
  let json = '', quote = '', escaped = false, end = text.length;
  for (let i = start; i < text.length; i++) {
    const c = text[i];
    if (quote) {
      if (escaped) {
        json += quote === "'" && c === "'" ? "'" : '\\' + c;
        escaped = false;
      } else if (c === '\\') {
        escaped = true;
      } else if (c === quote) {
        json += '"';
        quote = '';
      } else {
        json += c === '"' ? '\\"' : c === '\n' ? '\\n' : c === '\r' ? '\\r' : c === '\t' ? '\\t' : c;
      }
      continue;
    }
    if (c === '"' || c === "'") {
      quote = c;
      json += '"';
      continue;
    }
    if (c === '{' || c === '[') closes.push(c === '{' ? '}' : ']');
    if (c === '}' || c === ']') {
      // One missing inner closer can be recovered when the outer closer is present.
      if (closes.at(-1) !== c && closes.at(-2) === c) {
        json = stripComma(json) + closes.pop();
      }
      if (closes.pop() !== c) return refused('mismatched closing delimiter');
      json = stripComma(json);
    }
    json += c;
    if (!closes.length) {
      end = i + 1;
      break;
    }
  }
  if (quote || /[{}\[\]]/.test(text.slice(end))) return refused('incomplete string or ambiguous object');
  if (closes.length > 1) return refused('more than one closing delimiter is missing');
  if (closes.length) json = stripComma(json) + closes.pop();

  try {
    const value = JSON.parse(json);
    const error = repairHazard(json);
    return error ? refused(error) : { ok: true, value };
  } catch (error) {
    const position = error.message.match(/\bat position (\d+)/)?.[1];
    return refused(position ? 'invalid JSON at position ' + position : 'invalid JSON object');
  }
}

module.exports = { repairToolArguments };
