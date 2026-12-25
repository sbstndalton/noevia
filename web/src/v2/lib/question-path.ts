import type { CodeApproval } from '../../shared/code/api';
import { showDirectionControls } from '../../shared/visible-controls';

// How a file is named in a question: inside the task's own folder by its place in it, everything else whole. He approves by this name, so nothing is guessed. A path is
// shortened only when both agree: its text begins with the folder the server names, by whole parts, and the server's own check, which follows links, says it is inside.
// Without the server's two fields (hub lanes/ui/code-start-shapes.md, 8) every path stands as it came.

/** Parts of a plain absolute path, or null: something empty, `.`, `..`, a backslash, a sign that isn't seen or a space at the edge of a part is no plain path. */
function partsOf(path: unknown): string[] | null {
  if (typeof path !== 'string' || !path.startsWith('/') || path.includes('\\') || /[\t\r\n]/.test(path) || showDirectionControls(path) !== path) return null;
  const parts = path.slice(1).split('/');
  return parts.every((p) => p !== '' && p !== '.' && p !== '..' && p === p.trim()) ? parts : null;
}

/** What the server says of this path, spelled as in the question. Two answers for one path are none. */
function placeOf(a: CodeApproval, path: string): boolean | null {
  const said = (Array.isArray(a.placed) ? a.placed : []).filter((x) => x && x.path === path).map((x) => x.inside);
  return said.length > 0 && said.every((x) => x === said[0]) && typeof said[0] === 'boolean' ? said[0] : null;
}

export interface ShownPath { /** What stands on the page. */ text: string; /** It was shortened: the whole path belongs into the details. */ short: boolean; /** The server says that it is not in the task's folder. */ outside: boolean }

export function shownPath(a: CodeApproval, path: string): ShownPath {
  const place = placeOf(a, path);
  const whole = { text: path, short: false, outside: place === false };
  if (place !== true) return whole;
  const root = partsOf(a.workspace); const parts = partsOf(path);
  if (!root || !parts || parts.length <= root.length || !root.every((p, i) => p === parts[i])) return whole;
  return { text: parts.slice(root.length).join('/'), short: true, outside: false };
}

/** Every path the question names, once, in its order. */
export function pathsIn(a: CodeApproval): string[] {
  const changes = (Array.isArray(a.changes) ? a.changes : []).map((c) => c?.path);
  return [...new Set([...changes, a.diff?.path, ...(Array.isArray(a.paths) ? a.paths : [])].filter((p): p is string => typeof p === 'string' && p !== ''))];
}
/** The server's title is a word before a path that the question names anyway ("Edit /…/tally.py"): it would show that path once more, whole. */
export const titleIsPath = (a: CodeApproval): boolean => { const m = /^\S+ (\/.+)$/.exec((a.title ?? '').trim()); return !!m && pathsIn(a).includes(m[1]); };
