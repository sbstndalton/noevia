import { DiaryStorageStatus } from './DiaryStorageStatus';
import { searchMarkdownFolder } from '../diary-file-search';
import { recoverDiaryTurns } from '../diary-server-recovery';
import { listLocalRecovery, saveLocalRecovery, forgetLocalRecovery, restoredLocalState } from '../diary-local-recovery';
import type { LocalRecovery, RecoveryState } from '../diary-local-recovery';
import { ReasoningControl } from './ReasoningControl';
import { DiaryMarkdownWorkspace } from './DiaryMarkdownWorkspace';
import { ComposerActions } from './ComposerActions';
import { ComposerModel } from './ComposerModel';
import { ModelPopup } from './ModelPopup';
import { useChatScroll } from '../useChatScroll';
import { LiveTimer, ThinkingBlock } from './ChatView';
import { TOOL_RESULT_LIMIT, ToolCalls } from './ToolCalls';
import { finishedToolCall, pendingToolCall } from '../tool-call-state';
import { prepareDiaryExtras } from '../diary-extras';
import type { Project, ToolCallView } from '../types';
import { SendIcon } from './Icons';
import { ComposerTextarea } from './ComposerTextarea';
import { DiaryCalendar } from './DiaryCalendar';
import { DiaryLoadedSearch } from './DiaryLoadedSearch';
import { mergeLoadedDays, type LoadedDays } from '../diary-loaded-search';
import { DiaryContextPanel } from './DiaryContextPanel';
import { useEffect, useRef, useState } from 'react';
import type { KeyboardEvent } from 'react';
import { isFocusable } from '../focus-utils';
import { apiFetch, fetchProfile, deleteProjectFile, fetchDiaryMonth, fetchDiarySource, fetchStorage, streamChat } from '../api';
import type { StorageConnection } from '../api';
import { dateInText, dayLabel as formatDayLabel, localDay, monthLabel as formatMonthLabel, splitDays } from '../diary-data';
import { appLocale } from '../user-preferences';
import { diaryErrorText, diaryStreamFailure } from '../diary-errors';
import { DiaryRequestError, diaryRequest, directoryPicker, directoryPickerBlockedReason, invalidateFileListings, listFiles, randomSessionId, readFile, saveLocal, scanLocal, syncFileChange, writeFile } from '../diary-workspace';
import type { DiaryFile, DirectoryHandle, FileEntry } from '../diary-workspace';
import { DiaryModal, MarkdownPreview } from './DiaryModal';
import { StoragePicker } from './StoragePicker';
import { useT } from '../i18n';
import '../i18n/diary';

import { diaryExchangeTarget } from '../diary-conversation';
import type { DiaryTurn as Turn } from '../diary-conversation';

/** #2456: what the Diary view shows instead of an empty panel. `off`: the account's Diary add-on is off (a button leads to Settings);
 *  `unreachable`: it is on but did not answer (Try again). Never the server's own error text. */
export function DiaryNotice({ kind, onSettings, onRetry }: { kind: 'off' | 'unreachable'; onSettings?: () => void; onRetry?: () => void }) {
  const t = useT();
  return <main className="main diary-workspace">
    <section className="diary-notice" aria-labelledby="diary-notice-title" role={kind === 'unreachable' ? 'alert' : undefined}>
      <h1 id="diary-notice-title">{kind === 'off' ? t('diary.off.title') : t('diary.unreachable.title')}</h1>
      <p>{kind === 'off' ? t('diary.off.body') : t('diary.unreachable.body')}</p>
      {kind === 'off'
        ? onSettings && <button type="button" className="modal-btn" onClick={onSettings}>{t('diary.off.openSettings')}</button>
        : <button type="button" className="modal-btn" onClick={onRetry}>{t('diary.calendar.retryLoad')}</button>}
    </section>
  </main>;
}

// Dates read in the interface's Intl locale, not the browser's (#619).
const dayLabel = (id: string): string => formatDayLabel(id, appLocale());
const monthLabel = (id: string): string => formatMonthLabel(id, appLocale());
type Pending = { before: string | null; content: string };
// `active` is false while the Diary view is mounted but not on screen
// (App.tsx keeps it alive so an in-progress draft, open editor, and
// scroll position survive switching to chat and back; since #1635 its DOM is
// detached from the document meanwhile, see KeptOffDocument). Data-fetching effects
// below gate on `active` so a hidden Diary makes zero /api/diary requests;
// switching a still-mounted instance back to active re-runs those effects to
// pick up anything that changed while it was hidden.
export function DiaryView({ inferenceUp, active = true }: { inferenceUp?: boolean | null; active?: boolean }) {
  const t = useT();
  const [extrasEnabled, setExtrasEnabled] = useState(false);
  const [extraProject, setExtraProject] = useState<Project | null>(null);
  const [extraBusy, setExtraBusy] = useState(false);
  const [extraStatus, setExtraStatus] = useState('');
  const [extraModels, setExtraModels] = useState(false);
  const [extraFiles, setExtraFiles] = useState(false);
  const extraAbort = useRef<AbortController | null>(null);
  useEffect(() => () => extraAbort.current?.abort(), []);
  const refreshExtraProject = async () => {
    const response = await apiFetch('/api/diary/context');
    if (!response.ok) throw new Error(t('diary.errors.loadAttachments'));
    setExtraProject((await response.json()).project);
  };
  const toggleExtras = async () => {
    if (busyRef.current || extraBusy) return;
    if (extrasEnabled) { setExtrasEnabled(false); setExtraStatus(t('diary.extras.off')); return; }
    invalidateLocalRefresh();
    setExtraBusy(true);
    try {
      const response = await apiFetch('/api/diary/context', { method: 'POST' });
      if (!response.ok) throw new Error(t('diary.errors.enableExtras'));
      setExtraProject((await response.json()).project); setExtrasEnabled(true); setExtraStatus(t('diary.extras.on'));
    } catch (err) { setExtraStatus(err instanceof Error ? err.message : t('diary.errors.enableExtrasShort')); }
    finally { setExtraBusy(false); }
  };
  const [month, setMonth] = useState<string | null>(null);
  const [day, setDay] = useState<string | null>(null);
  // #1518: the calendar cell that holds the tab stop; the day last opened or focused. Kept here so it survives the grid unmounting while a day is open.
  const [calendarFocus, setCalendarFocus] = useState<string | null>(null);
  const [overview, setOverview] = useState<{ready: boolean; failed: boolean; memory: FileEntry[]; sources: FileEntry[]; recentDays: string[]}>({ready:false,failed:false,memory:[],sources:[],recentDays:[]});
  const [months, setMonths] = useState<string[]>([]);
  const [days, setDays] = useState<Record<string,string>>({});
  // #1453: every day text this session has loaded (the months the view opened), for the loaded-months search.
  const [loadedDays, setLoadedDays] = useState<LoadedDays>({});
  useEffect(() => { setLoadedDays(prev => mergeLoadedDays(prev, days)); }, [days]);
  const [draft, setDraft] = useState('');
  const [turns, setTurns] = useState<Record<string,Turn[]>>({});
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const [error, setError] = useState('');
  const [status, setStatus] = useState('');
  const [storageMode, setStorageMode] = useState<'managed' | 'legacy'>('legacy');
  const [storage, setStorage] = useState<StorageConnection | null>(null);
  const storageRequest = useRef(0);
  const [storageAttempt, setStorageAttempt] = useState(0);
  const [storageError, setStorageError] = useState('');
  const [folder, setFolder] = useState<DirectoryHandle | null>(null);
  const [localFiles, setLocalFiles] = useState<Record<string,string>>({});
  const [sync, setSync] = useState(true);
  const [pendingSync, setPendingSync] = useState<Record<string,Pending>>({});
  const pendingSyncRef = useRef(pendingSync); pendingSyncRef.current = pendingSync;
  const [pendingLocal, setPendingLocal] = useState<Record<string,Pending>>({});
  const [wizard, setWizard] = useState<'choose' | 'local' | 'online' | null>(null);
  const [filePath, setFilePath] = useState('');
  const [files, setFiles] = useState<FileEntry[]>([]);
  const [editor, setEditor] = useState<DiaryFile | null>(null);
  const [editText, setEditText] = useState('');
  const [editorError, setEditorError] = useState('');
  const [editorNavigation, setEditorNavigation] = useState(0);
  const [filesLoading, setFilesLoading] = useState(false);
  const [filesError, setFilesError] = useState('');
  const [fileRevision, setFileRevision] = useState(0);
  const [editorStatus, setEditorStatus] = useState('');
  const [storedVersion, setStoredVersion] = useState<DiaryFile | null>(null);
  const [revision, setRevision] = useState(0);
  // A rescan may update the disk snapshot, never working copies or unsynced save bases.
  const localRefreshEpoch = useRef(0);
  const localRefreshFlight = useRef<{handle:DirectoryHandle;epoch:number;controller:AbortController;promise:Promise<void>} | null>(null);
  const localRefreshState = useRef({folder,active,extraBusy,draft,editor,editText,storedVersion,pendingLocal,pendingSync});
  localRefreshState.current = {folder,active,extraBusy,draft,editor,editText,storedVersion,pendingLocal,pendingSync};
  const invalidateLocalRefresh = () => { localRefreshEpoch.current += 1; localRefreshFlight.current?.controller.abort(); };
  const localRefreshBlocked = () => {
    const state = localRefreshState.current;
    return busyRef.current || state.extraBusy || !!state.draft.trim() || !!state.storedVersion ||
      !!(state.editor && state.editText !== (state.editor.content ?? '')) ||
      Object.keys(state.pendingLocal).length > 0 || Object.keys(pendingSyncRef.current).length > 0;
  };
  const refreshLocalFolder = (): Promise<void> => {
    const state = localRefreshState.current, handle = state.folder;
    if (!handle || !state.active || document.visibilityState === 'hidden') return Promise.resolve();
    if (localRefreshBlocked()) {
      setFilesError(`${t(busyRef.current || state.extraBusy ? 'diary.workspace.working' : 'diary.workspace.unsavedChanges')} · ${t('diary.workspace.refreshFiles')}`);
      return Promise.resolve();
    }
    const running = localRefreshFlight.current;
    if (running?.handle === handle && running.epoch === localRefreshEpoch.current) return running.promise;
    running?.controller.abort();
    const epoch = ++localRefreshEpoch.current, controller = new AbortController();
    const current = () => epoch === localRefreshEpoch.current && localRefreshState.current.folder === handle &&
      localRefreshState.current.active && document.visibilityState !== 'hidden';
    setFilesError(''); setFilesLoading(true);
    const promise = Promise.resolve().then(async () => {
      try {
        if (handle.queryPermission && await handle.queryPermission({mode:'read'}) !== 'granted') {
          if (current()) setFilesError(`${t('diary.errors.needFolderAccess')} ${t('diary.wizard.chooseFolder')}`);
          return;
        }
        if (!current() || localRefreshBlocked()) return;
        const snapshot = await scanLocal(handle, controller.signal);
        if (current() && !localRefreshBlocked()) setLocalFiles(snapshot);
      } catch (e) {
        if (current() && !controller.signal.aborted) setFilesError(diaryErrorText(t,e,appLocale()));
      } finally {
        if (localRefreshFlight.current?.controller === controller) {
          localRefreshFlight.current = null;
          if (localRefreshState.current.folder === handle && localRefreshState.current.active && localRefreshBlocked())
            setFilesError(`${t('diary.workspace.unsavedChanges')} · ${t('diary.workspace.refreshFiles')}`);
          setFilesLoading(false);
        }
      }
    });
    localRefreshFlight.current = {handle,epoch,controller,promise};
    return promise;
  };
  const previousLocalActivation = useRef({folder,active});
  useEffect(() => {
    const previous = previousLocalActivation.current;
    previousLocalActivation.current = {folder,active};
    if (folder && active && previous.folder === folder && !previous.active) void refreshLocalFolder();
    const resume = () => {
      if (document.visibilityState === 'hidden') invalidateLocalRefresh();
      else void refreshLocalFolder();
    };
    if (folder && active) {
      document.addEventListener('visibilitychange',resume);
      window.addEventListener('focus',resume);
    }
    return () => {
      invalidateLocalRefresh();
      document.removeEventListener('visibilitychange',resume);
      window.removeEventListener('focus',resume);
    };
  }, [folder,active]);

  // #456: every place that bumps `revision`/`fileRevision` to make the effects below refetch
  // represents a moment the Diary's server-side file listing may have changed (a capture landed
  // on disk, a storage reconnect, a manual refresh) — invalidate the shared `listFiles` cache
  // (`diary-workspace.ts`) at the same points, so the refetch those bumps trigger is never served
  // the pre-change cached listing.
  const bumpRevision = () => { invalidateFileListings(); setRevision(n => n + 1); };
  // #1510: the month list comes from one source read per revision. A month change re-runs the overview,
  // but it no longer repeats the whole source request; any save (revision bump) reads it again.
  const sourceRead = useRef<{ revision: number; promise: ReturnType<typeof fetchDiarySource> } | null>(null);
  const diarySourceFor = (rev: number) => {
    const hit = sourceRead.current;
    if (hit && hit.revision === rev) return hit.promise;
    const promise = fetchDiarySource();
    sourceRead.current = { revision: rev, promise };
    promise.catch(() => { if (sourceRead.current?.promise === promise) sourceRead.current = null; });
    return promise;
  };
  // #1168: set only by a Retry press; the next file listing consumes it, so automatic reads never carry it.
  const explicitRetry = useRef(false);
  const retryFileList = () => { if (folder) void refreshLocalFolder(); else { explicitRetry.current = true; bumpFileRevision(); } };
  const bumpFileRevision = () => { invalidateFileListings(); setFileRevision(n => n + 1); };
  const session = useRef(randomSessionId());
  const [recoveryOwner,setRecoveryOwner]=useState('');
  const [localRecoveryEnabled,setLocalRecoveryEnabled]=useState(false);
  const [savedRecoveries,setSavedRecoveries]=useState<LocalRecovery[]>([]);
  const [localRecoveryError,setLocalRecoveryError]=useState('');
  const recoverySession=useRef(randomSessionId());
  const storageIdentity=JSON.stringify([storage?.kind,storage?.baseUrl,storage?.bucket,storage?.username,storage?.corpusRoot]);
  const recoverySnapshot=useRef<RecoveryState>(null!);
  recoverySnapshot.current={draft,day,month,turns,pendingLocal,pendingSync,editor,editText,interrupted:busy,storageIdentity};
  useEffect(()=>{
    let stopped=false;
    void fetchProfile().then(async({user})=>{
      const enabled=localStorage.getItem(`cowork-diary-recovery:${user.id}`)==='on';
      const records=await listLocalRecovery(user.id);
      if(!stopped){setRecoveryOwner(user.id);setLocalRecoveryEnabled(enabled);setSavedRecoveries(records);}
    }).catch(()=>{if(!stopped)setLocalRecoveryError(t('diary.errors.recoveryUnavailable'));});
    return()=>{stopped=true;};
  },[]);
  const persistRecovery=async(patch:Partial<RecoveryState>={})=>{
    if(!localRecoveryEnabled || !recoveryOwner || !folder)return;
    await saveLocalRecovery({id:`${recoveryOwner}:${recoverySession.current}`,owner:recoveryOwner,updatedAt:Date.now(),folder,state:{...recoverySnapshot.current,...patch}});
  };
  useEffect(()=>{
    if(!localRecoveryEnabled || !folder || !recoveryOwner)return;
    const timer=window.setTimeout(()=>{void persistRecovery().then(()=>setLocalRecoveryError('')).catch(e=>setLocalRecoveryError(diaryErrorText(t,e,appLocale())));},200);
    return()=>window.clearTimeout(timer);
  },[localRecoveryEnabled,recoveryOwner,folder,draft,day,month,turns,pendingLocal,pendingSync,editor,editText,busy,storageIdentity]);
  const toggleLocalRecovery=async(enabled:boolean)=>{
    if(!recoveryOwner)return;
    try{
      localStorage.setItem(`cowork-diary-recovery:${recoveryOwner}`,enabled?'on':'off');
      setLocalRecoveryEnabled(enabled);
      if(!enabled){
        await forgetLocalRecovery(recoveryOwner,`${recoveryOwner}:${recoverySession.current}`);
        setSavedRecoveries(await listLocalRecovery(recoveryOwner));
      }
    }catch(e){setLocalRecoveryError(diaryErrorText(t,e,appLocale()));}
  };
  const restoreLocalRecovery=(record:LocalRecovery)=>{
    if((draft.trim() || (editor && editText!==(editor.content||''))) && !window.confirm(t('diary.confirm.replaceDraft')))return;
    const picker=directoryPicker();if(!picker){setError(t('diary.errors.needFolderAccess'));return;}
    const selection=picker({mode:'readwrite'});
    void run(async()=>{
      const selected=await selection;
      if(!selected.isSameEntry || !await selected.isSameEntry(record.folder))throw Error(t('diary.errors.chooseOriginalFolder'));
      if(Object.keys(record.state.pendingSync).length && record.state.storageIdentity!==storageIdentity)throw Error(t('diary.errors.onlineConnectionChanged'));
      const snapshot=await scanLocal(selected), state=restoredLocalState(record.state);
      recoverySession.current=randomSessionId();
      setFolder(selected);setLocalFiles(snapshot);setDraft(state.draft);setDay(state.day);setMonth(state.month);setTurns(state.turns);
      setPendingLocal(state.pendingLocal);setPendingSync(state.pendingSync);pendingSyncRef.current=state.pendingSync;
      setEditor(state.editor);setEditText(state.editText);setSync(false);setWizard(null);
      setStatus(t('diary.status.recoveredOnBrowser'));
      if(state.interrupted)setError(t('diary.errors.previousInterrupted'));
      localStorage.setItem(`cowork-diary-recovery:${recoveryOwner}`,'on');setLocalRecoveryEnabled(true);
      await saveLocalRecovery({id:`${recoveryOwner}:${recoverySession.current}`,owner:recoveryOwner,updatedAt:Date.now(),folder:selected,state});
      await forgetLocalRecovery(recoveryOwner,record.id);setSavedRecoveries(await listLocalRecovery(recoveryOwner));
    });
  };
  const today = localDay();
  const [recovering,setRecovering]=useState(false);
  const [recoveryNotice,setRecoveryNotice]=useState('');
  // #1422: exchanges of the viewed day whose save outcome the server could not vouch for and that the
  // person has not yet reviewed. The banner names them and offers Show / put back / Dismiss.
  const [uncertain,setUncertain]=useState<{id:string;day:string;message:string;startedAt:number}[]>([]);
  useEffect(()=>{
    if(folder){setRecovering(false);setRecoveryNotice('');setUncertain([]);return;}
    if(!active)return; // paused while hidden; re-runs (and refreshes immediately) on activation
    let stopped=false, polling=true;
    const target=day || localDay();
    const recover=async()=>{
      if(busyRef.current){polling=true;return;}
      if(!polling)return;
      try{
        const r=await apiFetch(`/api/diary/exchanges?day=${encodeURIComponent(target)}`);
        if(!r.ok)throw Error(t('diary.errors.recoveryUnavailableCheck'));
        const {exchanges}=await r.json();
        if(stopped || busyRef.current)return;
        const running=exchanges.some((e:{state:string})=>e.state==='running');setRecovering(running);polling=running;
        if(exchanges.length){
          const restored = recoverDiaryTurns(exchanges, failure => diaryErrorText(t, failure, appLocale()));
          setTurns(prev=>{const existing=prev[target]||[];return JSON.stringify(existing)===JSON.stringify(restored)?prev:{...prev,[target]:restored};});
        }
        setRecoveryNotice(running?t('diary.status.recoveringActive'):'');
        setUncertain(exchanges.filter((e:{state:string;kind?:string;acknowledgedAt?:number})=>e.state==='uncertain'&&e.kind!=='preparation'&&!e.acknowledgedAt)
          .map((e:{id:string;message:string;startedAt:number})=>({id:e.id,day:target,message:e.message,startedAt:e.startedAt})));
      }catch(e){if(!stopped){setUncertain([]);setRecoveryNotice(e instanceof Error?diaryErrorText(t,e,appLocale()):t('diary.errors.recoveryGeneric'));}}
    };
    void recover();const timer=setInterval(()=>void recover(),5000);
    return()=>{stopped=true;clearInterval(timer);};
  },[day,folder,revision,active]);
  // #1422: the uncertain-save banner's three actions. Dismissing records that the person looked (the
  // exchange stays in the day's history); it never claims the entry was or was not saved.
  const dismissUncertain = async (list = uncertain) => {
    try {
      for (const x of list) await diaryRequest('exchanges', { action: 'dismiss', day: x.day, id: x.id }, 'POST');
      setUncertain(prev => prev.filter(p => !list.some(x => x.id === p.id)));
      return true;
    } catch (e) { setError(`${t('diary.uncertain.dismissFailed')} ${diaryErrorText(t, e, appLocale())}`); return false; }
  };
  const reuseUncertain = async (x: (typeof uncertain)[number]) => {
    if (busyRef.current) return;
    if (draft.trim() && !window.confirm(t('diary.uncertain.replaceDraft'))) return;
    if (await dismissUncertain([x])) setDraft(x.message);
  };
  const showUncertain = (x: { id: string; day: string }) => {
    if (busyRef.current) return;
    setMonth(x.day.slice(0, 7)); setDay(x.day);
    // The day view renders on the next frames; then bring the exchange into view and focus it.
    requestAnimationFrame(() => requestAnimationFrame(() => {
      const el = document.querySelector<HTMLElement>(`[data-exchange-id="${CSS.escape(x.id)}"]`);
      el?.scrollIntoView({ block: 'center' }); el?.focus({ preventScroll: true });
    }));
  };
  const scope = day || (month ? `month:${month}` : 'home');
  const conversation = turns[scope] || [];
  const { scrollRef, onScroll, onWheel, onKeyDown: leaveOnKey, follow } = useChatScroll(scope, turns, !!day);
  useEffect(() => {
    // Sending from home changes the visible scope while preparation is active.
    if (!busyRef.current) { setExtraStatus(''); }
  }, [scope]);
  const savedLabel = storageMode === 'managed' ? t('diary.storage.appStorage') : storage?.kind === 'local' ? t('diary.storage.server') : storage?.kind === 'nextcloud' ? t('diary.storage.nextcloud') : storage?.kind === 's3' ? t('diary.storage.s3') : storage?.kind === 'webdav' ? t('diary.storage.webdav') : t('diary.storage.saved');
  const pendingCount = Object.keys(pendingSync).length + Object.keys(pendingLocal).length;

  const [noticeRetry, setNoticeRetry] = useState(false);
  const loadedOnce = useRef(false);
  if (overview.ready) loadedOnce.current = true;
  const emptyDiary = overview.ready && !months.length && !overview.memory.length && !overview.sources.length;

  useEffect(() => {
    if (!active) return; // paused while hidden; re-runs (and refreshes) on activation
    const request = ++storageRequest.current;
    setStorageError('');
    void fetchStorage().then(value => {
      if (request === storageRequest.current) setStorage(value);
    }).catch(() => {
      if (request === storageRequest.current) setStorageError(t('diary.errors.storageLoadFailed'));
    });
    return () => { storageRequest.current += 1; };
  }, [revision, storageAttempt, active]);
  useEffect(() => {
    if (!active) return; // paused while hidden; re-runs (and refreshes) on activation
    let stale = false;
    const load = async () => {
      setOverview(prev => ({...prev,ready:false,failed:false}));
      const memoryFolders = ['AI Memory','memory','Memory','context','Context'];
      const isMemory = (path: string) => /^(MEMORY|context|instructions)\.md$/i.test(path) || memoryFolders.some(f => path.startsWith(f+'/') && !path.slice(f.length+1).includes('/'));
      let memory: FileEntry[] = [], sources: FileEntry[] = [], recentDays: string[] = [];
      if (folder) {
        const parsed: Record<string,string> = {};
        for (const [path, text] of Object.entries(localFiles)) {
          for (const [date, content] of Object.entries(splitDays(text, dateInText(path)))) parsed[date] = (parsed[date] || '') + content;
        }
        setDays(parsed);
        recentDays = Object.keys(parsed);
        const rows = Object.keys(localFiles).map(path => ({path,name:path.split('/').pop()!,isDir:false}));
        memory = rows.filter(f => isMemory(f.path));
        sources = rows.filter(f => f.path.startsWith('Raw Sources/') && !f.path.slice(12).includes('/'));
        setMonths([...new Set(Object.keys(parsed).map(d => d.slice(0,7)))].sort().reverse());
      } else {
        // #1510: the source list and the root listing do not depend on each other, so they start together;
        // so do the memory/source folders and the month logs. Each distinct month is requested once, even
        // when the two recent months include the one being shown.
        const [source, root] = await Promise.all([diarySourceFor(revision), listFiles('')]);
        if (stale) return;
        setMonths([...new Set(source.months.map(m => m.id))].sort().reverse());
        const folders = root.files.filter(f => f.isDir && [...memoryFolders,'Raw Sources'].includes(f.name));
        const recentIds = source.months.map(m=>m.id).sort().reverse().slice(0,2);
        const selectedId = month || today.slice(0,7);
        const monthIds = [...new Set([...recentIds, selectedId])];
        const [listings, logs] = await Promise.all([
          Promise.all(folders.map(f => listFiles(f.path))),
          Promise.all(monthIds.map(id => fetchDiaryMonth(id))),
        ]);
        if (stale) return;
        const logById = new Map(monthIds.map((id, i) => [id, logs[i]]));
        const all = [...root.files,...listings.flatMap(row => row.files)].filter(f => !f.isDir);
        memory = all.filter(f => isMemory(f.path));
        sources = all.filter(f => f.path.startsWith('Raw Sources/'));
        recentDays = recentIds.flatMap(id => Object.keys(splitDays(logById.get(id)?.todayLog ?? '')));
        setDays(splitDays(logById.get(selectedId)?.todayLog ?? ''));
      }
      if (!stale) { setNoticeRetry(false); setOverview({ready:true,failed:false,memory,sources,recentDays:[...new Set(recentDays)].sort().reverse().slice(0,7)}); }
    };
    void load().catch(e => { if (!stale) { setError(diaryErrorText(t, e, appLocale())); setNoticeRetry(false); setOverview(prev => ({...prev,ready:false,failed:true})); } });
    return () => { stale = true; };
  }, [folder, localFiles, month, revision, today, active]);
  useEffect(() => {
    if (!active) return; // paused while hidden; re-runs (and refreshes) on activation
    let stale = false;
    setFiles([]); if (!folder) setFilesError(''); setFilesLoading(true);
    const storageRetry = explicitRetry.current; explicitRetry.current = false;
    if (folder) {
      const entries = new Map<string, FileEntry>();
      const prefix = filePath ? filePath + '/' : '';
      for (const path of Object.keys(localFiles)) if (path.startsWith(prefix)) {
        const rest = path.slice(prefix.length), name = rest.split('/')[0];
        entries.set(name, { name, path: prefix+name, isDir: rest.includes('/') });
      }
      setFiles([...entries.values()]); setFilesLoading(!!localRefreshFlight.current);
    } else void listFiles(filePath, undefined, storageRetry).then(r => { if (!stale) setFiles(r.files); }).catch(e => { if (!stale) setFilesError(diaryErrorText(t, e, appLocale())); }).finally(()=>{if(!stale)setFilesLoading(false);});
    return () => { stale = true; };
  }, [folder, localFiles, filePath, revision, fileRevision, active]);
  useEffect(() => {
    const warn = (e: BeforeUnloadEvent) => { if (busyRef.current || draft.trim() || pendingCount || (editor && editText !== editor.content)) { e.preventDefault(); e.returnValue = ''; } };
    window.addEventListener('beforeunload', warn);
    return () => window.removeEventListener('beforeunload', warn);
  }, [pendingCount, editor, editText, draft]);

  const run = async (fn: () => Promise<void>) => {
    if (busyRef.current) return;
    invalidateLocalRefresh();
    busyRef.current = true; setBusy(true); setError('');
    try { await fn(); } catch (e) { setError(diaryErrorText(t, e, appLocale())); }
    finally { busyRef.current = false; setBusy(false); }
  };
  const syncChanges = async (queue: Record<string,Pending>) => {
    const remaining = { ...queue };
    for (const [path, item] of Object.entries(queue)) {
      try {
        await persistRecovery({pendingSync:remaining,interrupted:true});
        await syncFileChange(path, item.before, item.content);
        delete remaining[path];
      } catch (e) {
        setPendingSync(remaining); pendingSyncRef.current = remaining;
        throw e;
      }
      setPendingSync({ ...remaining }); pendingSyncRef.current = { ...remaining };
    }
    setStatus(t('diary.status.savedAndSynced', { label: savedLabel }));
  };
  const commitLocal = async (changes: Record<string,Pending>) => {
    if (!folder) throw new Error(t('diary.errors.folderDisconnected'));
    const left = { ...changes };
    setPendingLocal(left);
    await persistRecovery({pendingLocal:left,interrupted:true});
    const queue = { ...pendingSyncRef.current };
    for (const [path, item] of Object.entries(changes)) {
      // A retry accepts a file already written successfully before interruption.
      const current = await scanLocal(folder);
      // Creating a new File System Access entry precedes createWritable. A failed
      // first write can leave that entry empty. An explicit retry may fill an
      // empty placeholder, but never replaces differing nonempty text.
      const expected = item.before === null && current[path] === '' ? '' : item.before;
      if (current[path] !== item.content) await saveLocal(folder, path, item.content, expected);
      setLocalFiles(prev => ({ ...prev, [path]: item.content }));
      delete left[path]; setPendingLocal({ ...left });
      if (sync) {
        queue[path] = { before: queue[path] ? queue[path].before : item.before, content: item.content };
        setPendingSync({ ...queue }); pendingSyncRef.current = { ...queue };
      }
    }
    setStatus(t('diary.status.savedLocally'));
    if (sync) { setPendingSync(queue); pendingSyncRef.current = queue; await syncChanges(queue); }
  };
  const submit = () => void run(async () => {
    const message = draft.trim();
    if (!message || extraBusy || recovering) return;
    if(folder && localRecoveryEnabled && localRecoveryError)throw Error(localRecoveryError);
    if (Object.keys(pendingLocal).length) throw new Error(t('diary.errors.retryPendingLocal'));
    const { entryDay, entryTime, month: entryMonth, history } = diaryExchangeTarget(day, turns);
    const displayHistory = turns[entryDay] || [];
    follow();
    // This is a submitted draft, so do not invoke navigate's discard prompt.
    if (month !== entryMonth) setDays({});
    setMonth(entryMonth); setDay(entryDay);
    setDraft('');
    setTurns(prev => ({ ...prev, [entryDay]: [...displayHistory, { role: 'user', content: message }, { role: 'assistant', content: '', startedAt: Date.now() }] }));
    const patchReply = (patch: Partial<Turn>) => setTurns(prev => {
      const current = prev[entryDay] || [];
      return {...prev, [entryDay]: [...current.slice(0,-1), {...current[current.length-1], ...patch}]};
    });
    let text = '', reasoning = '';
    const activity: string[] = [];
    const progress = (label: string) => {
      if (activity.at(-1) !== label) activity.push(label);
      patchReply({activity:[...activity]});
    };
    progress(t('diary.progress.preparing'));
    let answered = false, diaryStarted = false;
    const calls: ToolCallView[] = [];
    try {
      extraAbort.current = new AbortController();
      const useExtras = extrasEnabled && !!extraProject && !!((extraProject.files || []).length || (extraProject.assets || []).length || (extraProject.toolboxes || []).length);
      const preparationId = useExtras && !folder ? randomSessionId() : undefined;
      setExtraStatus(useExtras ? t('diary.progress.preparingContext') : '');
      const extraContext = await prepareDiaryExtras(useExtras, message, `${session.current.slice(0,36)}-${entryDay}-${entryDay}`, ev => {
        if (ev.type === 'status') { setExtraStatus(ev.text || t('diary.progress.preparingContext')); progress(ev.text || t('diary.progress.preparingContext')); }
        if (ev.type === 'reasoning') { reasoning += ev.text || ''; patchReply({reasoning}); }
        if (ev.type === 'tool' || ev.type === 'tool_pending' || ev.type === 'tool_result') {
          const index = ev.index ?? calls.length;
          calls[index] = ev.type === 'tool_result'
            ? finishedToolCall(calls[index], { name: ev.name, text: ev.text, applied: ev.applied === true, target: ev.target, declined: ev.declined === true, notRun: ev.notRun === true }, TOOL_RESULT_LIMIT) // keeps `applied` and the target (#658)
            : ev.type === 'tool_pending' ? pendingToolCall(ev)
            : {name:ev.name || 'tool',args:ev.args || '',status:undefined,approvalId:ev.id};
          patchReply({tools:[...calls]});
        }
      }, extraAbort.current.signal, preparationId ? {recoveryId:preparationId,entryDay} : undefined);
      extraAbort.current = null;
      if (useExtras) setExtraStatus(t('diary.progress.contextReady'));

      const snapshot = folder ? await scanLocal(folder) : undefined;
      if (snapshot) setLocalFiles(snapshot);
      let decision = '', completed = false, changes: Record<string,string> | undefined;
      if(snapshot)await persistRecovery({interrupted:true});
      diaryStarted = true;
      for await (const ev of streamChat({spaceId:'diary', files:snapshot, extrasEnabled:useExtras, extraContext,
        message, history, preparationId, exchangeId:snapshot ? undefined : randomSessionId(), sessionId:`${session.current.slice(0,36)}-${entryDay}`, entryDay, entryTime})) {
        if (ev.type === 'error') throw diaryStreamFailure(ev, t('diary.errors.requestFailed'));
        if (ev.type === 'status') progress(ev.text || t('diary.progress.working'));
        if (ev.type === 'reasoning') { reasoning += ev.text || ''; patchReply({reasoning}); }
        if (ev.type === 'delta' || ev.type === 'answer') {
          text = ev.type === 'answer' ? ev.text || '' : text + (ev.text || '');
          patchReply({content:text}); answered = true;
        }
        if (ev.type === 'diary') { decision = ev.decision || ''; changes = ev.files; }
        if (ev.type === 'done') completed = true;
      }
      if (!completed || !decision) throw new Error(t('diary.errors.savingNotConfirmed'));
      if (decision === 'error') throw new Error(t('diary.errors.writeFailed'));
      if (snapshot) {
        if (!changes) throw new Error(t('diary.errors.localSaveFilesMissing'));
        progress(t('diary.progress.writingLocal'));
        const pending = Object.fromEntries(Object.entries(changes).map(([path,content])=>[path,{before:snapshot[path] ?? null,content}]));
        if (Object.keys(pending).length) await commitLocal(pending);
      }
      const saved = decision === 'logged' || decision === 'ok';
      progress(saved ? t('diary.progress.entrySaved') : t('diary.progress.noEntrySaved'));
      setStatus(saved ? t('diary.status.savedTo', { day: dayLabel(entryDay) }) : t('diary.status.conversationOnly'));
      bumpRevision();
    } catch (e) {
      const cancelled = extraAbort.current?.signal.aborted;
      extraAbort.current = null;
      progress(cancelled ? t('diary.progress.contextCancelled') : t('diary.progress.needsAttention'));
      setExtraStatus(cancelled ? t('diary.status.contextCancelledNoSend') : '');
      patchReply({tools:calls.map(call => call?.status === 'pending' ? {...call,status:'denied',approvalId:undefined,args:t('diary.errors.contextEndedBeforeApproval')} : call)});
      // #1422: the server proved nothing was saved, so the message goes back in the composer to resend
      // (even when the companion had started to answer); the failed pair is kept as history, flagged.
      if ((e as { saved?: unknown } | null)?.saved === false) {
        setDraft(message);
        setTurns(previous => { const current = previous[entryDay] || []; return { ...previous, [entryDay]: current.map((turn, i) => i >= current.length - 2 ? { ...turn, failed: true } : turn) }; });
      } else if (!answered && !diaryStarted) { setDraft(message); setTurns(previous => ({ ...previous, [entryDay]: displayHistory })); }
      else if (diaryStarted) {
        // #1505: the save outcome is not confirmed (the stream ended, or the server could not vouch for the write).
        // The pair stays in view but is not replayed as history; the recovery poll confirms it from the server.
        setTurns(previous => { const current = previous[entryDay] || []; return { ...previous, [entryDay]: current.map((turn, i) => i >= current.length - 2 ? { ...turn, uncertain: true } : turn) }; });
      }
      if(diaryStarted && !folder)bumpRevision();
      if (cancelled) throw new Error(t('diary.status.contextCancelledNoSend'));
      throw e;
    }
  });
  const navigate = (nextMonth: string | null, nextDay: string | null = null) => {
    if (busy) return;
    if (draft.trim() && !window.confirm(t('diary.confirm.discardDraft'))) return;
    const leavingDay = day && !nextDay ? day : null;
    setDraft(''); setMonth(nextMonth); setDay(nextDay); setStatus(''); setError('');
    if (nextMonth !== month) setDays({});
    if (nextDay) setCalendarFocus(nextDay);
    // #1452/#1518: keyboard focus goes with the move: into the day just opened, or back onto that day's calendar cell.
    // The rAF waits for React to commit the new view.
    if (nextDay) requestAnimationFrame(() => document.querySelector<HTMLElement>('.diary-day > h1')?.focus());
    else if (leavingDay) requestAnimationFrame(() => (document.querySelector<HTMLElement>(`.diary-calendar [data-day="${leavingDay}"]`) ?? document.querySelector<HTMLElement>('.diary-calendar [tabindex="0"]'))?.focus());
  };
  // #1518: Escape leaves an open day for its calendar, the same move as the breadcrumb's month link. It is ignored
  // while typing in a field, and inside a dialog, so it never discards text or closes something else.
  const escapeDay = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key !== 'Escape' || event.defaultPrevented || !day || editor) return;
    if ((event.target as HTMLElement).closest('input, textarea, select, [contenteditable="true"], [role="dialog"]')) return;
    event.preventDefault();
    navigate(month);
  };
  const editorOperation = async (label: string, action: () => Promise<void>, restoreFocus = false) => {
    if (busyRef.current) return;
    const previousFocus=document.activeElement as HTMLElement|null;
    invalidateLocalRefresh();
    busyRef.current=true;setBusy(true);setEditorError('');setEditorStatus(label);
    try { await action(); }
    catch(e) { setEditorError(diaryErrorText(t,e,appLocale()));setEditorStatus(t('diary.editor.operationFailed')); }
    finally {busyRef.current=false;setBusy(false);if(restoreFocus)requestAnimationFrame(()=>{if(isFocusable(previousFocus) && (document.activeElement===document.body || document.activeElement===previousFocus))previousFocus.focus({preventScroll:true});});}
  };
  const canLeaveEditor = () => !editor || (editor.content!==null && editText===editor.content) || window.confirm(t('diary.confirm.discardEdits'));
  const currentFile = async (path: string): Promise<DiaryFile> => folder ? {path,content:(await scanLocal(folder))[path] ?? null,version:null} : readFile(path);
  const openFile = (path: string) => {
    if (busyRef.current || !canLeaveEditor()) return;
    void editorOperation(t('diary.editor.loadingFile'), async()=>{
      const file=await currentFile(path);
      setEditorNavigation(n=>n+1);setEditor(file);setEditText(file.content || '');setEditorStatus('');setStoredVersion(null);
      setFilePath(path.split('/').slice(0,-1).join('/'));
    });
  };
  const newEditor = () => {
    if (busyRef.current || !canLeaveEditor()) return;
    invalidateLocalRefresh();
    setEditorNavigation(n=>n+1);setEditor({path:(filePath?filePath+'/':'')+'notes.md',content:null,version:null});
    setEditText('');setEditorError('');setEditorStatus(t('diary.editor.newFile'));setStoredVersion(null);
  };
  const closeEditor = () => {
    if (busyRef.current || !canLeaveEditor()) return;
    invalidateLocalRefresh();
    setEditor(null);setEditorError('');setStoredVersion(null);
    requestAnimationFrame(()=>document.querySelector<HTMLButtonElement>('.diary-home-link')?.focus());
  };
  const saveEditor = () => void editorOperation(t('diary.editor.saving'), async () => {
    if (!editor || storedVersion) return;
    try {
      if (folder) {
        if(pendingLocal[editor.path])throw Error(t('diary.errors.earlierCaptureWaiting'));
        // Editor failures remain in editor state, separately from capture recovery.
        // Accept an already completed write on an explicit retry only.
        const current=await currentFile(editor.path);
        if(current.content!==editText)await saveLocal(folder,editor.path,editText,editor.content);
        setLocalFiles(prev=>({...prev,[editor.path]:editText}));
        setEditor({...editor,content:editText});setEditorStatus(t('diary.editor.savedLocally'));
        if(sync){
          const queue={...pendingSyncRef.current,[editor.path]:{before:pendingSyncRef.current[editor.path] ? pendingSyncRef.current[editor.path].before : editor.content,content:editText}};
          pendingSyncRef.current=queue;setPendingSync(queue);
          try{await syncChanges(queue);setEditorStatus(t('diary.editor.savedLocallyAndSynced'));}
          catch(e){setEditorStatus(t('diary.editor.savedLocallySyncAttention'));setEditorError(diaryErrorText(t,e,appLocale()));}
        }
      } else {setEditor(await writeFile({...editor,content:editText}));setEditorStatus(t('diary.editor.saved'));}
      bumpRevision();
    } catch(e) {
      if(e instanceof DiaryRequestError && e.status===409){
        try {setStoredVersion(await currentFile(editor.path));}
        catch { /* The original failure stays visible; manual comparison can retry. */ }
      }
      throw e;
    }
  }, true);
  const compareStored = () => void editorOperation(t('diary.editor.loadingStoredVersion'), async () => {
    if (!editor) return;
    setStoredVersion(await currentFile(editor.path));setEditorStatus(t('diary.editor.reviewStoredVersion'));
  }, true);
  const acceptStored = (discard: boolean) => {
    if(!storedVersion || busyRef.current)return;
    if(discard && !window.confirm(t('diary.confirm.discardLoadStored')))return;
    setEditor(storedVersion);if(discard)setEditText(storedVersion.content || '');
    setStoredVersion(null);setEditorError('');setEditorStatus(discard?t('diary.editor.storedVersionLoaded'):t('diary.editor.newSaveBaseAccepted'));
  };
  const connectLocal = () => {
    const picker = directoryPicker();
    if (!picker) { setError(t('diary.errors.cannotEditFolder')); return; }
    // Native picker must run directly within the user's click gesture.
    const selection = picker({ mode: 'readwrite' });
    void run(async () => {
      const handle = await selection;
      const snapshot = await scanLocal(handle);
      setFilesError(''); setFolder(handle); setLocalFiles(snapshot); setWizard(null); setFilePath(''); setMonth(null); setDay(null); setTurns({}); setStatus(t('diary.status.localFolderConnected'));
    });
  };
  const disconnect = () => {
    if (busy || Object.keys(pendingLocal).length) return;
    if (pendingCount && !window.confirm(t('diary.confirm.someFilesNotSynced'))) return;
    invalidateLocalRefresh();
    setFolder(null); setPendingSync({}); pendingSyncRef.current = {}; setLocalFiles({}); setTurns({}); setMonth(null); setDay(null); setFilePath(''); bumpRevision();
  };

  const blockedReason = wizard === 'local' ? directoryPickerBlockedReason() : null;
  const composer = <div className="diary-compose">
    <label htmlFor="diary-draft">{day ? t('diary.compose.addToDay', { day: dayLabel(day) }) : t('diary.compose.whatsOnYourMind')}</label>
    <div className="composer-inner chat-composer-inner pane"><ComposerTextarea id="diary-draft" rows={3} placeholder={day ? t('diary.compose.continueDay') : emptyDiary ? t('diary.compose.writeFirstEntry') : t('diary.compose.writeOrAsk')} value={draft} disabled={busy} onValue={value=>{invalidateLocalRefresh();setDraft(value);}} onSubmit={submit} /><ComposerActions diary project={extrasEnabled ? extraProject : null} disabled={busy || extraBusy} onChanged={refreshExtraProject} onModels={()=>setExtraModels(true)} onBusy={value=>{invalidateLocalRefresh();setExtraBusy(value);}} onStatus={setExtraStatus} header={<>
      <p><strong>{t('diary.compose.retrievalCaptureTitle')}</strong> · {t('diary.compose.alwaysOn')}</p>
      <label className="composer-tool-option"><input type="checkbox" checked={extrasEnabled} disabled={busy || extraBusy} onChange={()=>void toggleExtras()} /><span>{t('diary.compose.extraAttachments')}<small>{t('diary.compose.offByDefault')}</small></span></label>
      {extrasEnabled && <button type="button" onClick={()=>setExtraFiles(true)}>{t('diary.compose.manageAttachments', { count: extraProject?.files.length || 0 })}</button>}
    </>} />
    <ComposerModel label={extrasEnabled && extraProject ? t('diary.compose.extrasLabel', { model: extraProject.routing === 'auto' ? t('diary.compose.auto') : extraProject.model || t('diary.compose.localModel') }) : t('diary.compose.diaryCompanion')} disabled={!extrasEnabled || !extraProject || busy || extraBusy} onClick={()=>setExtraModels(true)} hint={extrasEnabled ? t('diary.compose.extrasHint') : t('diary.compose.extrasHintDisabled')} />
    {extrasEnabled && extraProject && <ReasoningControl project={extraProject} disabled={busy || extraBusy} onChanged={refreshExtraProject} />}
    <button className="send-btn glass is-primary is-press" aria-label={t('diary.compose.sendLabel')} disabled={busy || recovering || extraBusy || !draft.trim()} onClick={submit}><SendIcon /></button></div>
    {!folder && !day && (turns[today] || []).length > 0 && <button className="popup-tab" onClick={()=>{setMonth(today.slice(0,7));setDay(today);}}>{t('diary.compose.openTodaysConversation')}</button>}
    {!folder && uncertain.length > 0 && <div className="composer-action-status diary-uncertain" role="status">
      {/* #1506: the time is the earliest uncertain exchange's (a single one is the only one); "Put back" always
          applies to the first listed, the one "Show it" reveals, and leaves the others in the banner. */}
      <p>{t.plural('diary.uncertain.banner', uncertain.length, { time: new Date(Math.min(...uncertain.map(x => x.startedAt))).toLocaleTimeString(appLocale(), { hour: '2-digit', minute: '2-digit' }), day: dayLabel(uncertain[0].day) })}</p>
      <div className="diary-uncertain-actions">
        <button type="button" className="popup-tab" disabled={busy} onClick={() => showUncertain(uncertain[0])}>{t('diary.uncertain.show')}</button>
        <button type="button" className="popup-tab" disabled={busy} onClick={() => void reuseUncertain(uncertain[0])}>{t('diary.uncertain.reuse')}</button>
        <button type="button" className="popup-tab" disabled={busy} onClick={() => void dismissUncertain()}>{t('diary.uncertain.dismiss')}</button>
      </div>
    </div>}
    {recoveryNotice && <p className="composer-action-status" role="status">{recoveryNotice}</p>}
    {extraStatus && <p className="composer-action-status" role="status">{extraStatus}</p>}
    {busy && extraAbort.current && <button className="popup-tab" onClick={()=>extraAbort.current?.abort()}>{t('diary.compose.cancelContext')}</button>}
    <p className="composer-hint">{busy ? t('diary.compose.workingOnDiary') : day ? t('diary.compose.writingToDay', { day: dayLabel(day) }) : t('diary.compose.localTimeHint')}</p>
  </div>;
  // #2456: nothing has loaded yet and the Diary's routes failed: say so, with Try again, rather than a page of empty cards and a raw server error.
  // `noticeRetry` keeps the notice (and the focused button) on screen from Try again until that read finishes.
  if ((overview.failed || noticeRetry) && !loadedOnce.current && !folder && !editor) return <DiaryNotice kind="unreachable" onRetry={() => { setError(''); setNoticeRetry(true); bumpRevision(); }} />;
  return <main className="main diary-workspace" role={active ? undefined : 'none'}>
    <header className="chat-header diary-header"><div className="diary-breadcrumb"><button className="diary-home-link" disabled={busy} onClick={()=>editor?closeEditor():navigate(null)}>{t('diary.title')}</button>{month && <><span>/</span><button className="popup-tab" disabled={busy} onClick={()=>navigate(month)}>{monthLabel(month)}</button></>}{day && <span>/ {new Date(`${day}T12:00:00`).getDate()}</span>}</div><span className="diary-private">{t('diary.privateDiary')}</span></header>
    <div className="diary-layout" style={editor?{display:'none'}:undefined}><section className="diary-primary"><div className="diary-content-scroll" ref={scrollRef} onScroll={onScroll} onWheel={onWheel} onKeyDown={(event) => { leaveOnKey(event); escapeDay(event); }}>
      {inferenceUp === false && <p className="conn-banner">{t('diary.banners.inferenceDown')}</p>}
      {error && <p className="conn-banner" role="alert">{error}</p>}{!editor && editorError && <p className="conn-banner" role="alert">{editorError}</p>}
      {storageError && <div className="conn-banner" role="alert">{storageError} <button className="popup-tab" onClick={() => setStorageAttempt(n => n + 1)}>{t('diary.banners.retryStorage')}</button></div>}
      {localRecoveryError && <p className="conn-banner" role="alert">{localRecoveryError}</p>}
      {!!savedRecoveries.length && !folder && <section className="diary-pending"><div><strong>{t('diary.recovery.localSessionsTitle')}</strong><p>{t('diary.recovery.reconnectHint')}</p>{savedRecoveries.map(record=><div key={record.id}><span><bdi>{record.folder.name}</bdi> · {new Date(record.updatedAt).toLocaleString()}</span><button className="popup-tab" disabled={busy || !storage} onClick={()=>restoreLocalRecovery(record)}>{t('diary.recovery.reconnectAndRecover')}</button><button className="popup-tab" disabled={busy} onClick={()=>{if(window.confirm(t('diary.confirm.removeRecoveryCopy')))void forgetLocalRecovery(recoveryOwner,record.id).then(()=>listLocalRecovery(recoveryOwner)).then(setSavedRecoveries).catch(e=>setError(String(e)));}}>{t('diary.recovery.forget')}</button></div>)}</div></section>}
      {pendingCount > 0 && <div className="diary-pending" role="status"><span>{Object.keys(pendingLocal).length ? t('diary.pending.localSaveNeedsAttention') : t.plural('diary.pending.filesWaiting', Object.keys(pendingSync).length)}</span><button className="popup-tab" disabled={busy} onClick={()=>void run(async()=>{ if(Object.keys(pendingLocal).length) await commitLocal(pendingLocal); else await syncChanges(pendingSync); })}>{t('diary.pending.retry')}</button></div>}
      {!day && <DiaryLoadedSearch loaded={loadedDays} onOpen={(picked) => navigate(picked.slice(0, 7), picked)} />}
      {!day && <DiaryCalendar month={month || today.slice(0,7)} today={today} days={days} busy={busy} ready={overview.ready} failed={overview.failed} navigate={navigate} focusDay={calendarFocus} onFocusDay={setCalendarFocus} onRetry={bumpRevision} />}
      {/* #1423: until the entries have loaded, a day is not blank; when they failed to load, say so and offer a retry. */}
      {day && <section className="diary-day"><h1 tabIndex={-1}>{dayLabel(day)}</h1>{days[day]?.trim() ? <details className="diary-saved-record" key={`${day}-${!!conversation.length}`} open={!conversation.length}><summary>{t('diary.day.savedEntry')}</summary><MarkdownPreview text={days[day]} /></details> : !conversation.length && (overview.ready
        ? <p className="diary-intro">{t('diary.day.blankPage')}</p>
        : <p className="diary-intro" role="status">{overview.failed ? t('diary.calendar.loadFailed') : t('diary.calendar.loading')}{overview.failed && <> <button className="popup-tab" disabled={busy} onClick={bumpRevision}>{t('diary.calendar.retryLoad')}</button></>}</p>)}</section>}
      {!!conversation.length && <section className="diary-conversation" aria-live="polite" aria-busy={busy}>{conversation.map((t2,i)=><article className="diary-reply" data-role={t2.role} data-exchange-id={t2.exchangeId} tabIndex={t2.exchangeId ? -1 : undefined} key={i}><span className="msg-sender">{t2.role==='user'?t('diary.conversation.you'):t('diary.conversation.diaryCompanion')}</span>{t2.role === 'assistant' && t2.activity?.length && <details className="diary-activity" open={busy && i === conversation.length - 1}><summary>{busy && i === conversation.length - 1 ? <>{t2.activity.at(-1)}{t2.startedAt && <> · <LiveTimer startedAt={t2.startedAt} /></>}</> : t('diary.conversation.diaryActivity')}</summary><ol>{t2.activity.map((label,n)=><li key={n}>{label}</li>)}</ol></details>}{t2.reasoning && <ThinkingBlock text={t2.reasoning} live={busy && i === conversation.length - 1 && !t2.content} />}{!!t2.tools?.length && <ToolCalls calls={t2.tools.filter(Boolean)} />}<MarkdownPreview text={t2.content || (busy ? t('diary.conversation.workingOnDiary') : '')} /></article>)}</section>}
        {/* #1568: clear space after the last row, so the month and the list are not cut off against the composer. */}
        <div className="diary-scroll-end" aria-hidden="true" />
      </div>
      <div className="diary-composer-dock">{composer}</div>
      {status && <p className="diary-save-status" role="status">{status}</p>}

    </section><DiaryContextPanel filesLoading={filesLoading} filesError={filesError} retryFiles={retryFileList} recovery={folder && <section><label className="diary-sync-toggle"><input type="checkbox" checked={localRecoveryEnabled} disabled={busy || !recoveryOwner} onChange={e=>void toggleLocalRecovery(e.target.checked)} />{t('diary.recovery.saveOnBrowser')}</label><p className="diary-context-note">{t('diary.recovery.storesNote')}</p></section>} busy={busy} files={files} filePath={filePath} setFilePath={setFilePath} openFile={openFile}
      newFile={newEditor}
      chooseStorage={() => setWizard('choose')} pendingCount={pendingCount} pendingLocal={Object.keys(pendingLocal).length > 0}
      managed={storageMode === 'managed'} storageStatus={<DiaryStorageStatus active={active} onBusyChange={value=>{invalidateLocalRefresh();busyRef.current=value;setBusy(value);}} busy={busy} revision={revision} onMode={setStorageMode} storageKind={storage?.kind ?? null} onImported={()=>{bumpRevision();setWizard(null);}} />} folderName={folder?.name} savedLabel={savedLabel} corpusRoot={storage?.corpusRoot} sync={sync} setSync={setSync} disconnect={disconnect} /></div>
    {extraModels && extraProject && <ModelPopup projects={[extraProject]} activeProject={extraProject} onClose={()=>setExtraModels(false)} onProjectsChanged={refreshExtraProject} />}
    {extraFiles && <DiaryModal title={t('diary.attachments.title')} onClose={()=>setExtraFiles(false)}><p>{t('diary.attachments.storedSeparately')}</p>{(extraProject?.files || []).map(file=><div className="model-row" key={file.name}><span><bdi>{file.name}</bdi><small> · {file.attachment?.state || file.document?.state || t('diary.attachments.ready')}</small></span><button className="popup-tab" disabled={busy || extraBusy} onClick={()=>void (async()=>{if(!extraProject || !window.confirm(t('diary.confirm.deleteAttachment', { name: file.name })))return;setExtraBusy(true);try{await deleteProjectFile(extraProject.id,file.name);await refreshExtraProject();}catch(err){setExtraStatus(String(err));}finally{setExtraBusy(false);}})()}>{t('diary.attachments.delete')}</button></div>)}</DiaryModal>}

    {wizard && <DiaryModal title={t('diary.wizard.title')} onClose={()=>{if(!busy)setWizard(null);}}>{error&&<p className="conn-banner" role="alert">{error}</p>}{wizard==='choose'?<div className="diary-storage-options"><button className="month-card surface" disabled={busy} onClick={()=>setWizard('local')}><strong>{t('diary.wizard.browserFolder')}</strong><span>{t('diary.wizard.browserFolderHint')}</span></button><button className="month-card surface" disabled={busy || !!folder} onClick={()=>setWizard('online')}><strong>{storageMode === 'managed' ? t('diary.wizard.backupConnection') : t('diary.wizard.existingConnection')}</strong><span>{storageMode === 'managed' ? t('diary.wizard.backupConnectionHint') : t('diary.wizard.existingConnectionHint')}</span></button>{folder&&<p>{t('diary.wizard.returnToSavedStorage')}</p>}</div>:wizard==='local'?<div className="diary-wizard-step"><p>{t('diary.wizard.selectFolder')}</p><p>{t('diary.wizard.smbHint')}</p><label className="diary-sync-toggle"><input type="checkbox" checked={sync} onChange={e=>setSync(e.target.checked)} />{t('diary.wizard.alsoSyncTo', { label: savedLabel })}</label><p className="diary-context-note">{t('diary.wizard.diaryTextSentNote')}</p>{blockedReason==='insecure-context'&&<p role="alert">{t('diary.wizard.insecureContext')}</p>}{blockedReason==='unsupported'&&<p role="alert">{t('diary.wizard.unsupportedBrowser')}</p>}<button className="modal-btn primary" disabled={busy || !directoryPicker()} onClick={connectLocal}>{t('diary.wizard.chooseFolder')}</button><button className="modal-btn secondary" disabled={busy} onClick={()=>setWizard('choose')}>{t('diary.wizard.back')}</button></div>:<StoragePicker onlineOnly backupOnly={storageMode === 'managed'} onSaved={value=>{storageRequest.current+=1;setStorageError('');setStorage(value);setWizard(null);setFilePath('');bumpRevision();setTurns({});}} />}</DiaryModal>}
    {editor && <DiaryMarkdownWorkspace navigationKey={editorNavigation} file={editor} text={editText} busy={busy} error={editorError} status={editorStatus} stored={storedVersion} managed={storageMode === 'managed'} local={!!folder} syncPending={!!pendingSync[editor.path]}
      files={files} folderPath={filePath} filesLoading={filesLoading} filesError={filesError}
      onText={value=>{invalidateLocalRefresh();setEditText(value);}} onPath={path=>{invalidateLocalRefresh();setEditor({...editor,path});}} onFolder={setFilePath} onOpen={openFile} onNew={newEditor}
      listTemplates={async()=>{
        // The Templates folder at the Diary's root, Obsidian's convention. Its absence is the
        // normal case and means no templates, not an error.
        const isTemplate=(path:string)=>/^Templates\/[^/]+\.md$/i.test(path);
        if(folder){const snapshot=await scanLocal(folder);return Object.entries(snapshot).filter(([path,content])=>isTemplate(path)&&typeof content==='string').slice(0,20).map(([path,content])=>({path,content:String(content)}));}
        const listing=await listFiles('Templates').catch(()=>null);
        const paths=(listing?.files||[]).filter(f=>!f.isDir && isTemplate(f.path)).slice(0,20).map(f=>f.path);
        const read=await Promise.all(paths.map(path=>readFile(path).then(f=>({path,content:f.content ?? ''})).catch(()=>null)));
        return read.filter((t3):t3 is {path:string;content:string}=>!!t3 && !!t3.content);
      }}
      onSearch={async(path,query,signal,kind,filters)=>{
        if(!folder)return searchMarkdownFolder({path,query,kind,signal,filters,list:dir=>listFiles(dir,signal),read:file=>readFile(file,signal)});
        const snapshot=await scanLocal(folder);
        return searchMarkdownFolder({path,query,kind,signal,filters,list:async(dir)=>{
          const prefix=dir?dir+'/':'',entries=new Map<string,FileEntry>();
          for(const key of Object.keys(snapshot))if(key.startsWith(prefix)){const rest=key.slice(prefix.length),name=rest.split('/')[0];entries.set(name,{path:prefix+name,name,isDir:rest.includes('/')});}
          return {files:[...entries.values()]};
        },read:async(file)=>({path:file,content:snapshot[file] ?? null,version:null})});
      }}
      onRefresh={()=>folder?void refreshLocalFolder():bumpFileRevision()} onRetryFiles={retryFileList} onSave={saveEditor} onCompare={compareStored} onRebase={()=>acceptStored(false)} onReload={()=>acceptStored(true)} onClose={closeEditor} />}

  </main>;
}
