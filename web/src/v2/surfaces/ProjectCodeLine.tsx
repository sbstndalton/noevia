import { useEffect, useState } from 'react';
import { fetchCode, fetchCodeTasks } from '../../shared/code/api';
import { useCodeFolders } from '../data/code-import';
import { useCodeAccess } from '../data/code-tasks';
import { setLastProject } from '../data/code-last-project';
import { writePref } from '../lib/persist';
import { goPath } from '../shell/routes';
import '../i18n/projects';
import { useT } from '../i18n';

/** On a project's page: how many code tasks it has, those in the folder that came from it with them, and the way to them: Code's list, with only this project's, and the next task is listed under it. Nothing while there are none, or where this person has no Code. */
export function ProjectCodeLine({ projectId }: { projectId: string }) {
  const t = useT();
  const allowed = useCodeAccess() === 'allowed';
  const folder = useCodeFolders().offer?.folders.find((f) => f.project?.id === projectId)?.id;
  const [count, setCount] = useState({ projectId: '', n: 0 });
  useEffect(() => {
    if (!allowed) return undefined;
    let live = true;
    const inFolder = folder ? fetchCodeTasks().then((all) => all.tasks.filter((x) => x.projectId === null && x.folder?.id === folder).length) : 0;
    Promise.all([fetchCode(projectId), inFolder]).then(([c, more]) => { if (live) setCount({ projectId, n: c.tasks.length + more }); }, () => undefined);
    return () => { live = false; };
  }, [allowed, projectId, folder]);
  if (!allowed || count.projectId !== projectId || count.n === 0) return null;
  return <button type="button" data-project-code="" className="mt-1 rounded-sm py-1 text-sm text-fg-subtle underline underline-offset-4 hover:text-fg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring phone:min-h-touch" onClick={() => { writePref('codeOnly', projectId); setLastProject(projectId); goPath('code'); }}>{t.plural('projects.home.codeTasks', count.n)}</button>;
}
