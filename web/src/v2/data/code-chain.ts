import { useEffect, useState } from 'react';
import { fetchChain, isUnreadableTask, type CodeTask } from '../../shared/code/api';

/** The tasks before this one that it goes on from, the oldest first. Read when the page opens and when another one becomes the newest: the server looks into the repository for
 *  it, so it is no part of the polling. `broken`: one of them can't be read any more, so nobody can go on from here. */
export function useCodeChain(projectId: string, task: CodeTask | undefined): { earlier: CodeTask[]; broken: boolean } {
  const [read, setRead] = useState<{ of: string; earlier: CodeTask[]; broken: boolean }>({ of: '', earlier: [], broken: false });
  const of = task?.continues ? task.id : '';
  useEffect(() => {
    if (!of) return undefined;
    let live = true;
    fetchChain(projectId, of).then(
      ({ tasks }) => { if (live) { const all = tasks.filter((x): x is CodeTask => !isUnreadableTask(x)); const at = all.findIndex((x) => x.id === of); setRead({ of, earlier: at < 0 ? [] : all.slice(0, at), broken: false }); } },
      (e) => { if (live) setRead((was) => ({ of, earlier: was.earlier, broken: (e as { code?: string }).code === 'chain_broken' })); },
    );
    return () => { live = false; };
  }, [projectId, of]);
  return of && read.of === of ? read : { earlier: of ? read.earlier.filter((x) => x.chain === task?.chain) : [], broken: false };
}
