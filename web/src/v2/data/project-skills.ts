import { useCallback, useEffect, useRef, useState } from 'react';
import { apiFetch } from '../../shared/api';
import type { ProjectSkill } from '../lib/skills-model';
import { changed, changedReloadFailed, loadFailed, updateFailed } from '../lib/skills-model';

const url = (projectId: string) => `/api/projects/${encodeURIComponent(projectId)}/instruction-skills`;
async function read(response: Response): Promise<ProjectSkill[]> {
  const body = await response.json().catch(() => null) as { skills?: unknown } | null;
  if (!response.ok || !body || !Array.isArray(body.skills)) throw Object.assign(new Error('bad'), { status: response.status });
  return body.skills as ProjectSkill[];
}

/** A project's instruction skills: read when the project changes, switched on or off one at a time. A changed file (409) re-reads the list and says so;
 *  if even that fails, nothing can be switched until the person reloads. Failures are fixed sentences. */
export function useProjectSkills(projectId: string, updatedAt: number, onChanged: () => void | Promise<void>) {
  const [skills, setSkills] = useState<ProjectSkill[] | null>(null);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState<string | null>(null);
  const [recovery, setRecovery] = useState(false);
  const generation = useRef(0);
  const reload = useCallback(async (note?: string): Promise<boolean> => {
    const mine = ++generation.current;
    try {
      const next = await read(await apiFetch(url(projectId)));
      if (mine !== generation.current) return false;
      setSkills(next); setRecovery(false); setError(note ?? '');
      return true;
    } catch {
      if (mine !== generation.current) return false;
      if (note) { setRecovery(true); setError(changedReloadFailed()); } else setError(loadFailed());
      return false;
    }
  }, [projectId]);
  // Another project starts from nothing; a change to the same project (a skill switched, a file added) re-reads the list without closing what is open.
  useEffect(() => { setSkills(null); setError(''); setRecovery(false); setBusy(null); }, [projectId]);
  useEffect(() => { void reload(); return () => { generation.current++; }; }, [projectId, updatedAt, reload]);

  const choose = async (skill: ProjectSkill, enabled: boolean) => {
    if (busy !== null || recovery || !skill.valid) return;
    setBusy(skill.file); setError('');
    try {
      const response = await apiFetch(url(projectId), { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ file: skill.file, hash: skill.hash, enabled }) });
      if (response.status === 409) { setRecovery(true); await reload(changed()); return; }
      const next = await read(response);
      generation.current++;
      setSkills(next);
      await onChanged();
    } catch { setError(updateFailed()); }
    finally { setBusy(null); }
  };
  const retry = async () => { if (busy !== null) return; setBusy('recovery'); await reload(changed()); setBusy(null); };
  return { skills, error, busy, recovery, choose, retry };
}
