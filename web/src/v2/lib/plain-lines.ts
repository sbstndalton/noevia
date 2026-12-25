// The first look at a result: its lines as plain words, without the signs of its Markdown. For places that show a line or three; the whole text goes through
// MarkdownPreview. Only signs go, never a word: a name with underscores, "2 * 3" and "#4711" stay as they are. No DOM, so a model file can use it.

/** One line without its signs. A link keeps its words, a picture its description. */
function plain(line: string): string {
  return line
    .replace(/^(?:>\s?)+/, '').replace(/^#{1,6}\s+/, '').replace(/^[-*+]\s+(?:\[[ xX]\]\s+)?/, '')
    .split(/(`[^`]+`)/).map((part, i) => (i % 2 ? part.slice(1, -1) : part
      .replace(/!?\[([^\]]*)\]\((?:[^()\s]|\([^()\s]*\))+\)/g, '$1')
      .replace(/\*\*([^*]+)\*\*/g, '$1')
      .replace(/(^|[^\w*])\*(?!\s)([^*]+?)(?<!\s)\*(?![\w*])/g, '$1$2')))
    .join('').trim();
}

/** The lines of a text that say something: no empty ones, no rules, no fences. What stands between fences is code and stays as written. */
export function plainLines(text: string): string[] {
  const out: string[] = [];
  let code = false;
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.trim();
    if (/^(```|~~~)/.test(line)) { code = !code; continue; }
    if (!line || (!code && /^([-*_])(\s*\1){2,}$/.test(line))) continue;
    const words = code ? line : plain(line);
    if (words) out.push(words);
  }
  return out;
}
