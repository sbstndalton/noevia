/** A server error message is shown only when it reads like a sentence for a person; route names, status lines and
 *  stack-like text fall back to the plain wording. */
export function plainError(e: unknown, fallback: string): string {
  const m = e instanceof Error ? e.message.trim() : '';
  if (!m || m.length > 160 || /\/api\/|^stub:|^HTTP \d|^\w*Error:|\bat \S+:\d+/.test(m)) return fallback;
  return m;
}
