// A server-supplied address becomes an href or a tab's location only when it is a web address of the kind expected (review A3):
// never `javascript:`, `data:` or anything else a hostile or confused answer could carry. Sign-in pages (Google, ChatGPT) must be https.
// A Nextcloud on the home network is often plain http, so its sign-in page may be either.

function protocolOf(url: unknown): string | null {
  if (typeof url !== 'string' || !url) return null;
  try { return new URL(url).protocol; } catch { return null; }
}

/** The address when it is https, else undefined. */
export const httpsUrl = (url: unknown): string | undefined => (protocolOf(url) === 'https:' ? (url as string) : undefined);
/** The address when it is http or https, else undefined. */
export const webUrl = (url: unknown): string | undefined => { const p = protocolOf(url); return p === 'https:' || p === 'http:' ? (url as string) : undefined; };
