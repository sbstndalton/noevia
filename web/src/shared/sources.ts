/** What a project source may be, shared by every path that adds one. */

export const MAX_DOCUMENT_BYTES = 25 * 1024 * 1024;
export const uploadLimit = (name: string) => /\.pdf$/i.test(name) ? 60 * 1024 * 1024 : MAX_DOCUMENT_BYTES;

/** base64 without the data: prefix, read in one pass. */
export function fileToBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = () => reject(new Error(`could not read ${file.name}`));
    reader.onload = () => {
      const out = String(reader.result || '');
      const comma = out.indexOf(',');
      resolve(comma >= 0 ? out.slice(comma + 1) : out);
    };
    reader.readAsDataURL(file);
  });
}
