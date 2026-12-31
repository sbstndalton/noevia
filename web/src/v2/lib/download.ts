/** Save text as a file through a temporary object URL (chat export, copy-out of agent outputs). */
export function downloadText(filename: string, text: string, type = 'text/markdown') {
  const url = URL.createObjectURL(new Blob([text], { type }));
  const a = document.createElement('a');
  a.href = url;
  a.download = filename;
  a.click();
  window.setTimeout(() => URL.revokeObjectURL(url), 0);
}

export const slug = (s: string) => s.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '') || 'untitled';

/** Save a Blob (a ZIP the server built) through a temporary object URL; the URL is kept for a minute so a slow download can start.
 *  Gives back what ends it sooner. */
export function saveBlob(blob: Blob, filename: string): () => void {
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = filename;
  a.click();
  const timer = window.setTimeout(() => URL.revokeObjectURL(url), 60000);
  return () => { window.clearTimeout(timer); URL.revokeObjectURL(url); };
}
