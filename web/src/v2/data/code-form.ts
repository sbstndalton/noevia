import { useContext, useState } from 'react';
import { PLANNER_PREPARATION, type CodeAction, type CodeState, type StartTask } from '../../shared/code/api';
import { effectivePreparationId, offeredPreparations } from '../../shared/code-panel-copy';
import { domainList, needsDomains, needsNetwork } from '../lib/code-tab-model';
import { readPref, writePref } from '../lib/persist';
import { useDraft } from './chat-draft';
import { CODE_DRAFT, nextOldDraft, takeDraft, takeOldDraft } from './code-draft';
import { rememberStart } from './code-again';
import { keepFolder, lastFolder } from './code-folder';
import { useCodeFolders } from './code-import';
import { useBlocker } from './code-blocker';
import type { CodeProject } from './code-project';
import { useFolderYes } from './code-yes';
import { SessionContext } from './session';

/** What he chose for tasks in one project, kept on this device for his account. A choice he never made is absent and follows the server's default.
 *  The way out to the network and its sites are for one task: a task reaches them without asking, so they are never kept, and never taken from what is stored. */
interface Choices { harness?: string; preparation?: string; readPlan?: boolean; capabilities?: CodeAction[]; domains?: string }

/** Only what the server still offers comes back from the device: a permission that is not in its list is never sent. */
function kept(value: unknown): Choices {
  const v = (value && typeof value === 'object' && !Array.isArray(value) ? value : {}) as Record<string, unknown>;
  const text = (k: string) => (typeof v[k] === 'string' ? (v[k] as string) : undefined);
  return { harness: text('harness'), preparation: text('preparation'), domains: text('domains'), readPlan: typeof v.readPlan === 'boolean' ? v.readPlan : undefined,
    capabilities: Array.isArray(v.capabilities) ? v.capabilities.filter((x): x is CodeAction => typeof x === 'string') : undefined };
}

/** The id of a folder of his own (rs code-workspace `folders::valid_id`). */
const OWN = /^f_/;
const forOneTask = (c: Choices): Choices => ({ ...c, domains: undefined, capabilities: c.capabilities?.filter((a) => a !== 'network') });

/** What the box holds and what is sent from it. No look: surfaces/CodeBox.tsx and CodeChoices.tsx draw it. There is one draft for the next task, wherever he writes it: it outlives a question
 *  that takes the box's place, and a change of the project it is listed under. */
export function useCodeForm(projectId: string, state: CodeState, code: CodeProject, onStarted: (taskId: string, own: boolean) => void, /** The folder of the task on the page, when that is one of his own: the next one is meant for it too. */ at = '') {
  const user = useContext(SessionContext)?.user.id ?? '';
  const draft = useDraft(CODE_DRAFT, () => takeOldDraft(user));
  // Text from before the update that is not in the box yet: offered while the box is empty.
  const old = draft.text.trim() ? null : nextOldDraft(user);
  const keyOf = (id: string) => `codeChoices.${user}.${id}`;
  const key = keyOf(projectId);
  const [folder, setFolder] = useState(() => at || lastFolder(user));
  const [choices, setChoices] = useState<Choices>(() => forOneTask(kept(readPref<unknown>(key, null))));
  const choose = (patch: Choices) => { const next = { ...choices, ...patch }; setChoices(next); writePref(key, forOneTask(next)); };
  const online = state.network === true;
  const readPlan = choices.readPlan ?? true;
  const domains = choices.domains ?? '';
  const folders = (useCodeFolders().offer?.folders ?? []).filter((x) => x.kind !== 'server' && !x.closed);
  const own = folders.find((x) => x.id === folder);
  // The one he used last, or the only one there is. Of several he never used, none is taken for him, and none of the server's in place of his own: that one may not be
  // read yet, or be gone.
  const repository = own || state.repositories.some((r) => r.id === folder) ? folder : state.repositories.length === 1 && !OWN.test(folder) ? state.repositories[0].id : '';
  /** What reaches other machines is refused in a folder that stays on his (rs code_folder_routes `checked`). */
  const barred = (a: CodeAction): boolean => !!own?.staysHome && (needsNetwork(a) || a === 'git_push');
  const capabilities = (choices.capabilities ?? state.defaultCapabilities ?? []).filter((a) => state.capabilities.includes(a) && !barred(a));
  const blocker = useBlocker(projectId, state, code)(!!own);
  // A folder of his own has no Planner.
  const offered = offeredPreparations(state.promptPreparation).filter((m) => !own || m.id === 'direct');
  const preparation = own ? 'direct' : effectivePreparationId(offered, choices.preparation ?? 'direct');
  const harness = state.harnesses.some((h) => h.id === choices.harness) ? choices.harness! : state.harnesses[0]?.id ?? '';
  const asksSites = needsDomains(state, capabilities);
  const sites = asksSites ? domainList(domains) : [];
  // While a task is at work the next one can be written and set up, not started. Only a start that is on its way holds the choices.
  const held = code.busy === 'start';
  const could = !!draft.text.trim() && !!harness && !blocker?.holds && !code.busy;
  const ready = could && !!repository;
  const yes = useFolderYes(own?.id ?? '', code.error);
  const begin = async () => {
    if (!ready) return;
    const body: StartTask = {
      repository, prompt: draft.text, capabilities: capabilities.filter((a) => online || !needsNetwork(a)), harness, promptPreparation: preparation,
      ...(preparation === PLANNER_PREPARATION && readPlan ? { approvePlan: true } : {}), domains: sites,
    };
    const id = await code.start(body);
    if (id) { rememberStart(user, id, body); draft.clear(); setChoices(forOneTask); onStarted(id, !!own); }
    // The assistant became another one since it was looked at.
    else if (own && await yes.look()) { yes.want(); code.quiet(); }
  };
  const start = async () => { if (ready && yes.asked) yes.want(); else await begin(); };
  /** The yes; after a Start he pressed the task begins, with the words that are in the box. */
  const allow = async () => { const goesOn = yes.wanted; if (await yes.allow() && goesOn) await begin(); };
  return {
    text: draft.text, setText: draft.setText, older: old && { text: old.text.trim(), take: () => { takeDraft(user, old); draft.setText(old.text); } }, choose, repository, chooseFolder: (id: string) => { setFolder(id); keepFolder(user, id); },
    /** The task is to be listed under another project: what he sees in the box goes along. */
    takeTo: (id: string) => writePref(keyOf(id), forOneTask(choices)),
    /** The folder in words, and whether it is one of his own. */
    folderName: own?.name ?? repository, own: !!own, barred,
    yes, allow,
    /** The task at work or waiting for him; `holds`: it has to end first. */
    blocker,
    harness, preparation, readPlan, capabilities, domains, online, offered, held, ready, start,
    /** Everything is there but the folder, and there is one to choose. */
    needsFolder: could && !repository && state.repositories.length + folders.length > 0,
    toggle: (a: CodeAction) => choose({ capabilities: capabilities.includes(a) ? capabilities.filter((x) => x !== a) : [...capabilities, a] }),
    paused: code.paused, noRepositories: state.repositories.length + folders.length === 0, noHarnesses: state.harnesses.length === 0, asksSites, sites,
    /** The next task has a way out: chosen, or open through the sites an installation needs. */
    network: sites.length > 0 || (online && capabilities.includes('network')),
  };
}
export type CodeForm = ReturnType<typeof useCodeForm>;
