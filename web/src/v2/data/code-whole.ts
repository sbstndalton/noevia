import { isBinary } from '../lib/code-diff';
import { fetchChangePiece, type ChangePiece, type CodeChanges } from '../../shared/code/api';

type Lines = Extract<CodeChanges, { available: true }>;
/** More than this many characters is no page any more: a browser would stand still, and nobody reads it. */
export const MOST = { chars: 2_000_000 };
/** Why the rest isn't there: the server's code, or `too_long` for the page. */
export class NotWhole extends Error { constructor(readonly code: string) { super(code); } }

/** A file without lines whose sizes were not read yet. */
export const needsSize = (f: Lines['files'][number]): boolean => !f.binary && isBinary(f.patch);

/** Every line of a change whose list was cut: the files that are whole stay, the others are read in pieces, and those that were not listed too. All of it is of the one
 *  version `changes` names; anything else, or a file that can't be read to its end, and there is no whole change. */
export async function readWhole(projectId: string | null, id: string, changes: Lines): Promise<Lines> {
  const head = changes.headSha;
  if (!head) throw new NotWhole('changed');
  let chars = 0;
  const count = (text: string) => { chars += text.length; if (chars > MOST.chars) throw new NotWhole('too_long'); };
  const piece = async (file: number, from: number): Promise<ChangePiece> => {
    const p = await fetchChangePiece(projectId, id, head, file, from);
    if (p.available !== true || typeof p.patch !== 'string' || typeof p.path !== 'string') throw new NotWhole(p.code || 'unreadable');
    return p;
  };
  const read = async (file: number, first?: ChangePiece) => {
    let p = first ?? await piece(file, 0);
    const { path } = p; let patch = p.patch; count(p.patch);
    for (let at = 0; p.next !== null;) {
      // Forwards only, or it would never end.
      if (typeof p.next !== 'number' || p.next <= at) throw new NotWhole('unreadable');
      at = p.next; p = await piece(file, at);
      if (p.path !== path) throw new NotWhole('changed');
      patch += p.patch; count(p.patch);
    }
    // A file that is no text has no lines: its sizes are all there is to show, and without them it is not all here.
    const size = (v: unknown) => (typeof v === 'number' ? v : null);
    if (!isBinary(patch) && !p.binary) return { path, patch, truncated: false };
    if (!p.binary || (size(p.binary.before) === null && size(p.binary.after) === null)) throw new NotWhole('unreadable');
    return { path, patch, truncated: false, binary: { before: size(p.binary.before), after: size(p.binary.after) } };
  };
  for (const f of changes.files) if (!f.truncated) count(f.patch);
  // How many files there are, only a piece says.
  const first = changes.truncated ? await piece(0, 0) : undefined;
  const total = first ? first.files : changes.files.length;
  if (!Number.isInteger(total) || total < changes.files.length) throw new NotWhole('unreadable');
  const files: Lines['files'] = [];
  for (let i = 0; i < total; i += 1) {
    const listed = changes.files[i];
    const f = listed && !listed.truncated && !needsSize(listed) ? listed : await read(i, i === 0 ? first : undefined);
    if (listed && listed.path !== f.path) throw new NotWhole('changed');
    files.push(f);
  }
  return { ...changes, truncated: false, files };
}
