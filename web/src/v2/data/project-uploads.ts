import { useRef, useState } from 'react';
import { planFolderImport, uploadProjectFile } from '../../shared/api';
import { fileToBase64 } from '../../shared/sources';
import { uploadTakenNames, uploadUnderFreeName } from '../../shared/project-files';
import { FOLDER_IMPORT_DEFAULTS, sha256, sortFolder, type FolderFile, type SkippedItem } from '../../shared/folder-import';
import { fileProblem, folderSummary, stageText, uploadFailureMessage, uploadOutcome, type FolderResult } from '../lib/projects-model';
import type { Project } from '../../shared/types';
import '../i18n/projects';
import { t } from '../i18n';

// Adding files to a project from the v2 screens. The server work is classic's own: uploadProjectFile (progress,
// busy retries, the stored copy), uploadUnderFreeName (a taken name is saved as a numbered copy, never over the
// original) and the same size limit (sources.ts uploadLimit). This hook only keeps the plain-words progress rows.

export interface UploadApi { upload: typeof uploadProjectFile; plan: typeof planFolderImport }
export const realUploadApi: UploadApi = { upload: uploadProjectFile, plan: planFolderImport };

export interface UploadRow { id: number; name: string; stage: string; percent?: number; done: boolean; failed: boolean }

export function useProjectUploads(project: Project | null, onChanged: () => void | Promise<void>, api: UploadApi = realUploadApi) {
  const [rows, setRows] = useState<UploadRow[]>([]);
  const [busy, setBusy] = useState(false);
  const working = useRef(false);
  const latest = useRef(project);
  latest.current = project;
  const next = useRef(1);
  const [folder, setFolder] = useState<FolderResult | null>(null);
  const [folderError, setFolderError] = useState<string | null>(null);

  const of = useRef(project?.id);
  /** What failed before stays to be read until he clears it, tries that file again, or uploads into another project. */
  const start = (names: string[], to: string): number[] => {
    const same = of.current === to; of.current = to;
    const ids = names.map(() => next.current++);
    setRows((list) => [...list.filter((r) => same && r.failed && !names.includes(r.name)), ...names.map((name, i) => ({ id: ids[i], name, stage: t('projects.upload.waiting'), done: false, failed: false }))]);
    return ids;
  };
  const patch = (id: number, value: Partial<UploadRow>) => setRows((list) => list.map((r) => (r.id === id ? { ...r, ...value } : r)));

  /** Adds the chosen files one after another. A file that cannot go says why and the rest carry on. */
  const addFiles = async (files: File[]): Promise<void> => {
    const target = latest.current;
    if (!target || !files.length || working.current) return;
    working.current = true; setBusy(true);
    const ids = start(files.map((f) => f.name), target.id);
    // The names already taken, plus the ones this batch is given, so two files in one go cannot collide.
    const taken = uploadTakenNames(target);
    try {
      for (let i = 0; i < files.length; i++) {
        const file = files[i];
        const id = ids[i];
        const problem = fileProblem(file);
        if (problem) { patch(id, { stage: problem, done: true, failed: true }); continue; }
        try {
          patch(id, { stage: t('projects.upload.reading') });
          const dataBase64 = await fileToBase64(file);
          const { name, result } = await uploadUnderFreeName(file.name, taken, (candidate) =>
            api.upload(target.id, { name: candidate, dataBase64 }, (value) => patch(id, { stage: stageText(value), percent: value.percent })));
          taken.push({ name });
          const outcome = uploadOutcome(result, name, file.name);
          patch(id, { stage: outcome.text, percent: outcome.failed ? undefined : 100, done: true, failed: outcome.failed });
          await onChanged();
        } catch (err) {
          patch(id, { stage: uploadFailureMessage(err), percent: undefined, done: true, failed: true });
        }
      }
    } finally { working.current = false; setBusy(false); }
  };

  /** #1805: a whole folder. The server plans it first (new, changed, unchanged, left out, within its limits); only what the
   *  plan accepts is sent, each file with its path inside the folder, so importing the same folder again lands on the same files. */
  const addFolder = async (items: FolderFile[], walkedSkipped: SkippedItem[] = []): Promise<void> => {
    const target = latest.current;
    if (!target || working.current) return;
    working.current = true; setBusy(true); setFolder(null); setFolderError(null);
    const result: FolderResult = { added: 0, updated: 0, unchanged: 0, failed: 0, skipped: [...walkedSkipped], limits: FOLDER_IMPORT_DEFAULTS };
    try {
      const { candidates, skipped } = sortFolder(items);
      result.skipped.push(...skipped);
      if (candidates.length) {
        const [checking] = start([`Checking ${candidates.length} ${candidates.length === 1 ? 'file' : 'files'} in the folder`], target.id);
        patch(checking, { stage: t('projects.upload.readingFiles') });
        const byPath = new Map(candidates.map((c) => [c.path, c.file]));
        const entries = [];
        for (const c of candidates) entries.push({ path: c.path, size: c.file.size, sha256: c.file.size <= 60 * 1024 * 1024 ? await sha256(c.file).catch(() => '') : '' });
        const plan = await api.plan(target.id, entries);
        result.limits = plan.limits;
        result.unchanged = plan.unchanged.length;
        result.skipped.push(...plan.skipped.map((s) => ({ path: s.path, code: s.code as SkippedItem['code'], reason: s.reason, max: s.max })));
        const ids = start(plan.accepted.map((a) => a.path), target.id);
        for (let i = 0; i < plan.accepted.length; i++) {
          const a = plan.accepted[i];
          const file = byPath.get(a.path);
          try {
            if (!file) throw new Error(t('projects.upload.gone'));
            patch(ids[i], { stage: t('projects.upload.reading') });
            const dataBase64 = await fileToBase64(file);
            const done = await api.upload(target.id, { name: a.path.split('/').pop() || a.path, dataBase64, relativePath: a.path, importId: plan.importId }, (value) => patch(ids[i], { stage: stageText(value), percent: value.percent }));
            const outcome = uploadOutcome(done, a.path, a.path);
            if (done.unchanged) result.unchanged += 1; else if (a.change === 'changed') result.updated += 1; else result.added += 1;
            patch(ids[i], { stage: done.unchanged ? t('projects.upload.unchanged') : a.change === 'changed' && !outcome.failed ? t('projects.upload.updated') : outcome.text, percent: 100, done: true, failed: outcome.failed });
          } catch (err) {
            const message = uploadFailureMessage(err);
            result.failed += 1;
            result.skipped.push({ path: a.path, code: 'failed', reason: message });
            patch(ids[i], { stage: message, percent: undefined, done: true, failed: true });
          }
          if (i % 10 === 9) void onChanged();
        }
        await onChanged();
      }
      setFolder(result);
    } catch (err) {
      setFolderError(uploadFailureMessage(err, t('projects.upload.folderCheckFailed')));
      setRows([]);
    } finally { working.current = false; setBusy(false); }
  };

  return { rows, busy, addFiles, addFolder, folder, folderError, folderNote: folder ? folderSummary(folder) : '', clear: () => { setRows([]); setFolder(null); setFolderError(null); } };
}
