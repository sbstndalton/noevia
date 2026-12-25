// The first look at a result: its lines as plain words, without the signs of its Markdown. For places that show a line or three; the whole text goes through
// MarkdownPreview. Only signs go, never a word: a name with underscores, "2 * 3" and "#4711" stay as they are. No DOM, so a model file can use it.

const FENCE_OPEN = /^(`{3,}|~{3,})(?:\s*[\w.+#-]+)?$/;
const LINK_TARGET = /^(?:https?:\/\/|mailto:|ftp:\/\/|tel:|data:|#|\/|\.\.?\/|[^/\s]+\/)/i;

/** Strip Markdown signs from a text chunk outside code spans. */
function stripPlainText(part: string): string {
  return part
    .replace(/(?<![\w)\]])!?\[([^\]]*)\]\(((?:[^()\s]|\([^()\s]*\))+)\)/g, (m: string, label: string, href: string) => (LINK_TARGET.test(href) ? label : m))
    .replace(/(^|[^\w*/])\*\*(?!\s|\/)([^*]+?)(?<!\s|\/)\*\*(?![\w*/])/g, '$1$2')
    .replace(/(^|[^\w*])\*(?!\s)([^*]+?)(?<!\s)\*(?![\w*])/g, '$1$2');
}

/** Match inline backtick spans in linear time O(L); code stays verbatim, outside text goes through stripPlain. */
function stripInline(line: string, stripPlain: (s: string) => string): string {
  const runs: { pos: number; len: number }[] = [];
  const byLen = new Map<number, number[]>();
  for (let i = 0; i < line.length;) {
    if (line[i] !== '`') { i++; continue; }
    let j = i;
    while (j < line.length && line[j] === '`') j++;
    const len = j - i;
    runs.push({ pos: i, len });
    let list = byLen.get(len);
    if (!list) { list = []; byLen.set(len, list); }
    list.push(i);
    i = j;
  }
  if (runs.length < 2) return stripPlain(line);

  const cursor = new Map<number, number>();
  const out: string[] = [];
  let emit = 0;
  for (const run of runs) {
    if (run.pos < emit) continue;
    const positions = byLen.get(run.len);
    if (!positions) continue;
    let idx = cursor.get(run.len) ?? 0;
    while (idx < positions.length && (positions[idx] ?? -1) <= run.pos) idx++;
    cursor.set(run.len, idx);
    const closePos = positions[idx];
    if (closePos === undefined) continue;
    cursor.set(run.len, idx + 1);
    if (run.pos > emit) out.push(stripPlain(line.slice(emit, run.pos)));
    let code = line.slice(run.pos + run.len, closePos);
    if (code.length >= 2 && code.startsWith(' ') && code.endsWith(' ') && code.trim().length > 0) {
      code = code.slice(1, -1);
    }
    out.push(code);
    emit = closePos + run.len;
  }
  if (emit < line.length) out.push(stripPlain(line.slice(emit)));
  return out.join('');
}

/** One line without its signs. A link keeps its words, a picture its description. */
function plain(line: string): string {
  const head = line
    .replace(/^(?:>\s?(?!\d))+/, '')
    .replace(/^#{1,6}\s+/, '')
    .replace(/^[-*+]\s+(?:\[[ xX]\]\s+)?/, '');
  return stripInline(head, stripPlainText).trim();
}

/** The lines of a text that say something: no empty ones, no rules, no fences. What stands between fences is code and stays as written. */
export function plainLines(text: string): string[] {
  const out: string[] = [];
  let fence: { char: '`' | '~'; len: number } | null = null;
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.trim();
    if (fence) {
      if (line.length >= fence.len && (fence.char === '`' ? /^`+$/ : /^~+$/).test(line)) {
        fence = null;
        continue;
      }
      if (line) out.push(line);
      continue;
    }
    const open = FENCE_OPEN.exec(line);
    const marks = open?.[1];
    if (marks) {
      fence = { char: marks[0] === '~' ? '~' : '`', len: marks.length };
      continue;
    }
    if (!line || /^([-*_])(\s*\1){2,}$/.test(line)) continue;
    const words = plain(line);
    if (words) out.push(words);
  }
  return out;
}
