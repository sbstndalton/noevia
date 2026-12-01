// The system model is the one the server runs for its decision role ("System one": routing and the
// sensitivity check), never a chat model a person tunes or configures by hand. Kept in one place so
// the library grid, the Engine page and the auto-tune panel agree on what counts as "system".
//
// #1179/#1596: which model holds that role is the server's answer, never its name. The server marks
// it with `system` on each installed row, and fetchInstalledModels records those answers here
// (rememberSystemModels). A name the list has not reported is not a system model.
const explicitSystem = new Map<string, boolean>();

/** Records the explicit system kind of every installed row (replaces the previous list's answers). */
export function rememberSystemModels(rows: readonly { name: string; system?: boolean }[]): void {
  explicitSystem.clear();
  for (const row of rows) if (typeof row.system === 'boolean') explicitSystem.set(row.name, row.system);
}

/** True when the server marked `id` (a model/router id) as the system decision model. */
export function isSystemModel(id: string): boolean {
  const name = String(id || '').trim();
  if (!name) return false;
  return explicitSystem.get(name) === true;
}
