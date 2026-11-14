'use strict';
// noevia#2798: one rule for every cleanup (prune) of a project's stored originals, here and in the Rust
// front (noevia-rs crates/server-projects/src/in_progress.rs, the same folder and names).
//
// A cleanup removes the files of project-uploads/<sha256 id>, project-documents/<sha256 id> and
// project-assets/<id> that the project's list does not name. An operation that writes such a file
// before it records it (the front's upload while the document processor runs, a sync, a text write)
// would lose it to a cleanup that ran in between, and neither process sees the other's source lock.
// So an operation that may write originals holds a marker from before its first write until its
// record is saved: an empty file <user dir>/project-operations/<sha256 id>/<by>-<boot>-<n>. A cleanup
//   1. lists the files it may remove,
//   2. skips the whole cleanup while busy(): a marker of ANOTHER operation of the project exists,
//   3. only then takes in the list it keeps against (from disk).
// A file listed in step 1 was written after its operation's marker; at step 2 that marker is still
// there (skip) or gone, which happens only once the record is on disk, and so in the list of step 3.
// The skipped cleanup is not lost: the holder runs its own at its end.
//
// Core's own operations are serialised by its own lock (projects.cjs withSourceLock), so core's
// markers of this start are never "another operation" for core's cleanup, which runs only when that
// lock is free. A core marker of an earlier start was left by a process that is gone: it is removed.
// A front marker counts for STALE_MS after it was written (the front removes its own stale ones).
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');

const DIR = 'project-operations';
const STALE_MS = 6 * 60 * 60 * 1000;
const BOOT = crypto.randomBytes(8).toString('hex');
let seq = 0;

const hash = (x) => crypto.createHash('sha256').update(x).digest('hex');
function folder(dir, projectId) { return path.join(dir, DIR, hash(String(projectId))); }

function mkdirIn(at) {
  try { fs.mkdirSync(at, { mode: 0o700 }); }
  catch (err) { if (!(err && err.code === 'EEXIST' && fs.statSync(at).isDirectory())) throw err; }
}

/** Writes this operation's marker for the project; returns its release (idempotent). The user folder
 *  `dir` must exist: it is never made here. A marker that cannot be written is logged and the
 *  operation goes on (its originals sit in the same user folder, which then cannot be written either). */
function hold(dir, projectId) {
  const at = folder(dir, projectId);
  const file = path.join(at, `core-${BOOT}-${seq++}`);
  try {
    if (!fs.statSync(dir).isDirectory()) throw Object.assign(new Error('not a folder'), { code: 'ENOTDIR' });
    mkdirIn(path.join(dir, DIR));
    mkdirIn(at);
    fs.writeFileSync(file, '', { flag: 'wx', mode: 0o600 });
  } catch (err) {
    console.warn(`[projects] a project operation's marker could not be written: ${err && err.code || 'error'}`);
    return () => {};
  }
  let released = false;
  return () => {
    if (released) return;
    released = true;
    try { fs.rmSync(file, { force: true }); }
    catch (err) { console.warn(`[projects] a project operation's marker could not be removed: ${err && err.code || 'error'}`); }
  };
}

/** Whether another operation of the project may hold originals it has not recorded yet (step 2 above).
 *  Unreadable means busy. */
function busy(dir, projectId, now = Date.now()) {
  const at = folder(dir, projectId);
  let names;
  try { names = fs.readdirSync(at); }
  catch (err) { return !(err && err.code === 'ENOENT'); }
  for (const name of names) {
    const [by, boot] = name.split('-');
    if (by === 'core' && boot) {
      if (boot !== BOOT) { try { fs.rmSync(path.join(at, name), { force: true }); } catch { /* the next cleanup retries */ } }
      continue;
    }
    if (by === 'front' && boot) {
      let written;
      try { written = fs.statSync(path.join(at, name)).mtimeMs; } catch (err) { if (err && err.code === 'ENOENT') continue; return true; }
      if (!(now - written >= STALE_MS)) return true;
    }
  }
  return false;
}

/** Step 1: the names a cleanup may remove from `at` (none when it does not exist). */
function present(at) {
  try { return new Set(fs.readdirSync(at)); }
  catch (err) { if (err && err.code === 'ENOENT') return new Set(); throw err; }
}

module.exports = { DIR, STALE_MS, folder, hold, busy, present };
