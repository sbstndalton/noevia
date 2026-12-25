import { useContext, useEffect, useRef, useState, type FormEvent, type ReactNode } from 'react';
import { Check, ChevronLeft, ChevronRight, MoreHorizontal } from 'lucide-react';
import { ChoiceSheet } from '../components/ChoiceSheet';
import { Question } from '../components/Question';
import { StaysHome } from '../components/StaysHome';
import { showEnd, showStart, useSeen } from '../components/use-seen';
import { showDirectionControls } from '../../shared/visible-controls';
import { Button } from '../components/ui/button';
import { Input } from '../components/ui/input';
import {
  MAX_NAME, isRefusal, loadFolders, makeFolder, nameFrom, nameOk, previewImport, previewRefresh, refreshFolder, renameFolder, seenMissed, takeOut, useCodeFolders,
  type BringingIn, type Can, type CodeFolder, type GoesTo, type ImportPreview, type LeftOut, type Mine, type RefreshPreview, type Unsure,
} from '../data/code-import';
import { keepFolder } from '../data/code-folder';
import { folderFiles } from '../../shared/code/api';
import { SessionContext } from '../data/session';
import { useWorkspace } from '../data/workspace';
import { codePaused } from '../lib/code-tab-model';
import { goPath } from '../shell/routes';
import '../i18n/common';
import '../i18n/folders';
import '../i18n/projects';
import { useT, type Translate } from '../i18n';
import { useDownload } from './FilesDownload';
import { formatDay, formatSize } from '../i18n/format';
import './code-import.css';

type Ref = { id: string; name: string };
type View = { at: 'list' } | { at: 'project'; project: Ref } | { at: 'folder' | 'newer' | 'name' | 'out'; id: string } | { at: 'empty' };
const LIST: View = { at: 'list' };

const SAID = ['local_only', 'empty', 'too_large', 'too_many', 'too_many_folders', 'disk_full', 'name', 'name_taken', 'busy', 'gone', 'both_changed', 'unaccepted', 'unavailable', 'signed_out', 'no_answer', 'lost'] as const;
const WHY = ['protected', 'origin', 'tool', 'link', 'git', 'too_large', 'too_many', 'name', 'duplicate', 'unreadable'] as const;
/** What was shown is no longer so, or needs a yes nobody was asked for: he sees it as it is now, before anything is brought in. */
const LOOK_AGAIN = ['preview_changed', 'cloud_needs_yes'];
function words(t: Translate, code: string): string {
  if (code === 'paused') return codePaused();
  if (code === 'protected') return t('folders.closedWhy');
  if (code === 'already_imported') return t('folders.have');
  const known = SAID.find((x) => x === code);
  return known ? t(`folders.no.${known}`) : t('folders.no.failed');
}

const Failed = ({ children }: { children: ReactNode }) => <p role="alert" className="ci-failed">{children}</p>;

/** A line with a number at its end, and under it the names where they may be told. */
function Counted({ name, count, names = [] }: { name: string; count: number; names?: string[] }) {
  const t = useT();
  const [all, setAll] = useState(false);
  const shown = all ? names : names.slice(0, 3);
  const rest = count - shown.length;
  return (
    <li>
      <span>{name}</span><span className="ci-count">{count}</span>
      {names.length > 0 && <p dir="auto">{shown.join(', ')}{rest > 0 && ` ${t('folders.namesMore', { count: rest })}`}</p>}
      {!all && names.length > 3 && <button type="button" onClick={() => setAll(true)}>{t('folders.showNames')}</button>}
    </li>
  );
}
function Out({ left }: { left: LeftOut[] }) {
  const t = useT();
  if (left.length === 0) return null;
  return (
    <div data-left-out="" className="ci-out">
      <p>{t.plural('folders.out', left.reduce((n, l) => n + l.count, 0))}</p>
      <ul>{left.map((l) => { const why = WHY.find((x) => x === l.reason) ?? 'unknown'; return <Counted key={l.reason} name={t(`folders.why.${why}`)} count={l.count} names={l.names} />; })}</ul>
    </div>
  );
}

const service = (goes: GoesTo) => goes.assistants.join(', ');
/** Where a task takes what it reads. An assistant outside is named here, before his yes. */
function Goes({ goes }: { goes: GoesTo }) {
  const t = useT();
  if (goes.kind === 'local') return <p data-goes="local" className="ci-quiet">{t('folders.staysHere')}</p>;
  return (
    <div data-goes="cloud" className="ci-goes">
      <p>{service(goes) ? t('folders.goesOut', { service: service(goes) }) : t('folders.goesOutUnnamed')}</p>
      <p>{t('folders.allGoes')}</p>
    </div>
  );
}
/** What fills the sheet, and what he does with it. The words scroll; the button stands under them, always in view. With an assistant outside it is a permission like any
 *  other (Question.tsx): amber, Decline on the left, and no Allow until the words were before him, their beginning and their end. `question` names exactly what is shown. */
function Decide({ goes, question, label, busy, onYes, onNo, children }: { goes: GoesTo | null; question: string; label: string; busy: boolean; onYes: () => void; onNo: () => void; children: ReactNode }) {
  const t = useT();
  const start = useRef<HTMLSpanElement>(null);
  const end = useRef<HTMLSpanElement>(null);
  const out = goes?.kind === 'cloud';
  const seen = useSeen(out ? question : '', end, false, start);
  const named = goes && service(goes) ? showDirectionControls(service(goes)) : '';
  return (
    <div className="ci-text">
      <div className="ci-scroll" tabIndex={-1}><span ref={start} data-request-start="" aria-hidden="true" className="ci-start" />{children}<span ref={end} data-request-end="" aria-hidden="true" className="ci-end" /></div>
      {goes && <div data-foot="" className="ci-foot">
        {out
          ? <Question id={question} title={named ? t('folders.mayRead', { service: named }) : t('folders.mayReadUnnamed')} busy={busy} unread={seen === 'seen' ? undefined : { label: seen === 'below' ? t('common.goesOnBelow') : seen === 'above' ? t('common.beginsAbove') : '', onRead: () => (seen === 'above' ? showStart(start.current, end.current) : showEnd(end.current, start.current)) }}
              decline={{ label: t('projects.approval.decline'), onAnswer: onNo }} approve={{ label: t('folders.allow'), onAnswer: onYes }} />
          : <Button data-bring-in="" className="ci-yes" disabled={busy} onClick={onYes}>{busy ? t('folders.bringing') : label}</Button>}
      </div>}
    </div>
  );
}

/** With more of them than this there is a search, and the rest on request. */
const FEW = 12;
/** Files nobody knows the writer of: he can say of each that it is his. What that means stands before the first tick; none is ticked for him, and there is no way to take all. */
function Unknown({ files, ticked, held, onTick }: { files: Unsure[]; ticked: (u: Unsure) => boolean; held: boolean; onTick: (u: Unsure) => void }) {
  const t = useT();
  const [find, setFind] = useState('');
  const [all, setAll] = useState(false);
  if (files.length === 0) return null;
  const wanted = find.trim().toLocaleLowerCase();
  const found = wanted ? files.filter((u) => u.name.toLocaleLowerCase().includes(wanted)) : files;
  const shown = all || wanted ? found : found.slice(0, FEW);
  return (
    <div role="group" aria-label={t('folders.mine')} data-unsure="" className="ci-mine">
      <p>{t('folders.mine')}</p>
      <p>{t('folders.mineMeans')}</p>
      <p>{t('folders.mineWhy')}</p>
      {files.length > FEW && <Input type="search" value={find} onChange={(e) => setFind(e.target.value)} placeholder={t('folders.mineFind')} aria-label={t('folders.mineFind')} />}
      {shown.map((u) => (
        <label key={`${u.name} ${u.fingerprint}`} data-mine={u.name}><input type="checkbox" checked={ticked(u)} disabled={held} onChange={() => onTick(u)} /><span dir="auto">{showDirectionControls(u.name)}</span><span>{formatSize(u.size, t.locale)}</span></label>
      ))}
      {wanted && found.length === 0 && <p role="status">{t('folders.mineNone')}</p>}
      {shown.length < found.length && <button type="button" data-mine-all="" onClick={() => setAll(true)}>{t('folders.mineAll', { count: files.length })}</button>}
    </div>
  );
}

/** How long his ticks may follow one another before they are asked about. Tests shorten it. */
export const SETTLE = { ms: 250 };
/** Asks for a preview when it opens, and again when it is told to; an answer that comes after another question is dropped. */
function usePreview<P extends object>(key: string, read: () => Promise<P | { refused: string; count: number | null }>) {
  const [state, setState] = useState<{ shown: P | null; refused: string; changed: boolean; asking: boolean }>({ shown: null, refused: '', changed: false, asking: false });
  const turn = useRef(0);
  const reader = useRef(read);
  reader.current = read;
  const look = useRef(async (changed: boolean) => {
    const mine = ++turn.current;
    setState({ shown: null, refused: '', changed, asking: false });
    const p = await reader.current();
    if (mine === turn.current) setState(isRefusal(p) ? { shown: null, refused: p.refused, changed: false, asking: false } : { shown: p, refused: '', changed, asking: false });
  }).current;
  // His choice changed: what is there stays until the new one comes. One at a time, for the server does one at a time, and the last choice is the one that counts.
  const under = useRef({ way: false, more: false });
  const again = useRef(async () => {
    setState((was) => ({ ...was, asking: true, changed: false }));
    if (under.current.way) { under.current.more = true; return; }
    under.current.way = true;
    const mine = ++turn.current;
    let p: Awaited<ReturnType<typeof read>>;
    do { under.current.more = false; await new Promise((r) => setTimeout(r, SETTLE.ms)); p = await reader.current(); } while (under.current.more && mine === turn.current);
    under.current.way = false;
    if (mine === turn.current) setState(isRefusal(p) ? { shown: null, refused: p.refused, changed: false, asking: false } : { shown: p, refused: '', changed: false, asking: false });
  }).current;
  useEffect(() => { void look(false); return () => { turn.current += 1; }; }, [key, look]);
  return { ...state, look, again };
}

function ProjectView({ project, have, coming, missed, onHave, onBring, onNo }: {
  project: Ref; have?: CodeFolder; coming: BringingIn | null; missed: string; onHave: (f: CodeFolder) => void; onBring: (from: { projectId: string; name: string; token: string; cloudOk: boolean; mine: readonly Mine[] }) => Promise<string>; onNo: () => void;
}) {
  const t = useT();
  // What he said is his. A preview says what it counts in; until it comes, his last tick stands.
  const mine = useRef<Mine[]>([]);
  const { shown, refused, changed, asking, look, again } = usePreview<ImportPreview>(project.id, async () => {
    const p = await previewImport(project.id, mine.current);
    // Brought in on another device: the list then says where it is.
    if (!isRefusal(p) && p.code === 'already_imported') await loadFolders();
    return p;
  });
  const live = useRef(true);
  useEffect(() => { live.current = true; return () => { live.current = false; }; }, []);
  const [name, setName] = useState<string | null>(null);
  const [wrong, setWrong] = useState('');
  if (coming?.projectId === project.id) return (
    <div role="status" className="ci-text">
      <p>{t('folders.bringing')}</p>
      {coming.done !== null && coming.of !== null && <p className="ci-quiet">{t('folders.progress', { done: coming.done, of: coming.of })}</p>}
      <p className="ci-quiet">{t('folders.goesOn')}</p>
    </div>
  );
  if (have) return <div className="ci-text"><p>{t('folders.have')}</p>{have.closed ? <p className="ci-quiet">{t('folders.closedWhy')}</p> : <Button className="ci-yes" onClick={() => onHave(have)}>{t('folders.workIn')}</Button>}</div>;
  if (refused) return <div className="ci-text"><Failed>{words(t, refused)}</Failed><Button variant="secondary" className="ci-yes" onClick={() => void look(false)}>{t('common.tryAgain')}</Button></div>;
  if (!shown) return <p role="status" className="ci-quiet ci-text">{t('folders.reading')}</p>;
  const same = (a: Mine, b: Mine) => a.name === b.name && a.fingerprint === b.fingerprint;
  const ticked = (u: Unsure) => (asking ? mine.current.some((m) => same(m, u)) : u.taken);
  const tick = (u: Unsure) => {
    const now = asking ? mine.current : shown.unsure.filter((x) => x.taken);
    mine.current = (now.some((m) => same(m, u)) ? now.filter((m) => !same(m, u)) : [...now, u]).map(({ name: n, fingerprint }) => ({ name: n, fingerprint }));
    again();
  };
  const taken = shown.unsure.some((u) => u.taken);
  const first = nameFrom(shown.name || project.name);
  // The name is only asked for when the project's own can't be used, or is taken.
  const said = wrong || (LOOK_AGAIN.includes(missed) ? '' : missed);
  const asks = name !== null || first !== (shown.name || project.name) || said === 'name_taken' || said === 'name';
  const now = name ?? first;
  const bring = async () => {
    if (!nameOk(now.trim())) { setName(now); setWrong('name'); return; }
    setWrong('');
    const code = await onBring({ projectId: project.id, name: now.trim(), token: shown.token, cloudOk: shown.goesTo.kind === 'cloud', mine: mine.current }); // the list of the preview he sees, or the server refuses
    // He has closed the sheet or gone back: the list tells him.
    if (!code || !live.current) return;
    seenMissed();
    if (LOOK_AGAIN.includes(code)) void look(true); else setWrong(code);
  };
  return (
    <Decide goes={shown.allowed ? shown.goesTo : null} question={shown.token} label={t('folders.bringIn')} busy={!!coming || asking} onYes={() => void bring()} onNo={onNo}>
      {changed && <p role="status">{t('folders.changedSince')}</p>}
      {(shown.files > 0 || shown.allowed) && <p data-comes-in="" className="ci-big">{t.plural(shown.allowed ? 'folders.comeIn' : 'folders.files', shown.files)} · {formatSize(shown.bytes, t.locale)}</p>}
      <Out left={shown.leftOut} />
      <Unknown files={shown.unsure} ticked={ticked} held={!!coming} onTick={tick} />
      {shown.allowed ? (
        <>
          <Goes goes={shown.goesTo} />
          {asks && <NameField value={now} onChange={setName} />}
          {said && <Failed>{words(t, said)}</Failed>}
        </>
      ) : <p data-refused={shown.code ?? ''}>{shown.code === 'local_only' && taken ? t('folders.mineOutside') : shown.code === 'empty' && shown.unsure.length > 0 ? t('folders.mineOnly') : words(t, shown.code ?? 'failed')}</p>}
    </Decide>
  );
}

const NameField = ({ value, onChange }: { value: string; onChange: (v: string) => void }) => {
  const t = useT();
  return <label className="ci-name"><span>{t('folders.name')}</span><Input value={value} maxLength={MAX_NAME * 2} autoComplete="off" onChange={(e) => onChange(e.target.value)} /></label>;
};

/** Newer files of the project, into a folder that is there. */
function NewerView({ folder, onDone }: { folder: CodeFolder; /** Also after a no. */ onDone: () => void }) {
  const t = useT();
  const { shown, refused, changed, look } = usePreview<RefreshPreview>(folder.id, () => previewRefresh(folder.id));
  const [busy, setBusy] = useState(false);
  const [wrong, setWrong] = useState('');
  if (refused) return <div className="ci-text"><Failed>{words(t, refused)}</Failed><Button variant="secondary" className="ci-yes" onClick={() => void look(false)}>{t('common.tryAgain')}</Button></div>;
  if (!shown) return <p role="status" className="ci-quiet ci-text">{t('folders.reading')}</p>;
  const come = shown.added + shown.changed;
  const bring = async () => {
    setBusy(true); setWrong('');
    const r = await refreshFolder(folder.id, shown.token, shown.goesTo.kind === 'cloud');
    setBusy(false);
    if (!r) onDone(); else if (LOOK_AGAIN.includes(r.refused)) void look(true); else setWrong(r.refused);
  };
  return (
    <Decide goes={shown.allowed && come > 0 ? shown.goesTo : null} question={shown.token} label={t('folders.bringIn')} busy={busy} onYes={() => void bring()} onNo={onDone}>
      {changed && <p role="status">{t('folders.changedSince')}</p>}
      {come + shown.removed + shown.both.length > 0 && (
        <ul data-newer="" className="ci-counts">
          {shown.added > 0 && <Counted name={t('folders.added')} count={shown.added} />}
          {shown.changed > 0 && <Counted name={t('folders.changed')} count={shown.changed} />}
          {shown.both.length > 0 && <Counted name={t('folders.both')} count={shown.both.length} names={shown.both} />}
          {shown.removed > 0 && <Counted name={t('folders.removed')} count={shown.removed} />}
        </ul>
      )}
      <Out left={shown.leftOut} />
      {!shown.allowed && (shown.code || come > 0) ? <p data-refused={shown.code ?? ''}>{words(t, shown.code ?? 'failed')}</p>
        : come === 0 ? <p>{t('folders.nothingNewer')}</p>
          : <><Goes goes={shown.goesTo} />{wrong && <Failed>{words(t, wrong)}</Failed>}</>}
    </Decide>
  );
}

/** A name, for a folder that is there or for a new empty one. */
function NameView({ start, label, onSave }: { start: string; label: string; onSave: (name: string) => Promise<string> }) {
  const t = useT();
  const [name, setName] = useState(start);
  const [busy, setBusy] = useState(false);
  const [wrong, setWrong] = useState('');
  const save = async (e: FormEvent) => {
    e.preventDefault();
    if (busy) return;
    if (!nameOk(name.trim())) { setWrong('name'); return; }
    setBusy(true); setWrong('');
    const code = await onSave(name.trim());
    setBusy(false); setWrong(code);
  };
  return <form className="ci-text" onSubmit={(e) => void save(e)}><NameField value={name} onChange={setName} />{wrong && <Failed>{words(t, wrong)}</Failed>}<Button type="submit" className="ci-yes" disabled={busy || !name.trim()}>{label}</Button></form>;
}

function OutView({ folder, onDone }: { folder: CodeFolder; onDone: () => void }) {
  const t = useT();
  const [busy, setBusy] = useState(false);
  const [wrong, setWrong] = useState('');
  // The number he reads is the one that is sent; after a refusal it is the one the server gave with it.
  const [told, setTold] = useState<number | null>(null);
  const lost = told ?? folder.unaccepted;
  const go = async () => {
    setBusy(true); setWrong('');
    const r = await takeOut(folder.id, lost);
    setBusy(false);
    if (!r) { onDone(); return; }
    if (r.refused === 'unaccepted') setTold(r.count);
    setWrong(r.refused);
  };
  return (
    <div className="ci-text">
      <p>{t('folders.outBody')}</p>
      {lost > 0 && <p data-lost={lost}>{t.plural('folders.outWork', lost)}</p>}
      {folder.project && <p className="ci-quiet">{t('folders.outProject', { project: folder.project.name })}</p>}
      {wrong && <Failed>{words(t, wrong)}</Failed>}
      <Button variant="destructive" data-take-out="" className="ci-yes" disabled={busy} onClick={() => void go()}>{t('folders.takeOut')}</Button>
    </div>
  );
}

function FolderView({ folder, can, onView }: { folder: CodeFolder; can: Can; onView: (v: View) => void }) {
  const t = useT();
  const row = (at: 'newer' | 'name' | 'out', label: string, note = '') => (
    <button type="button" data-to={at} className="ci-pick" onClick={() => onView({ at, id: folder.id })}><span>{label}</span>{note && <span className="ci-note">{note}</span>}<ChevronRight aria-hidden strokeWidth={1.75} /></button>
  );
  const facts = [folder.kind === 'import' ? `${t.plural('folders.files', folder.files)} · ${formatSize(folder.bytes, t.locale)}` : '', folder.importedAt && folder.kind === 'import' ? t('folders.since', { day: formatDay(folder.importedAt, t.locale) }) : ''].filter(Boolean);
  const renames = can.rename && !folder.closed;
  // The folder as it is now: also while a task works in it, for that works on a copy.
  const zip = useDownload(folderFiles(folder.id), folder.name, `${folder.files} ${folder.bytes} ${folder.unaccepted}`, folder.download);
  return (
    <>
      <div className="ci-text">
        {facts.length > 0 && <p className="ci-quiet">{facts.join('. ')}</p>}
        {folder.closed && <p>{t('folders.closedWhy')}</p>}
        {folder.staysHome && <p className="ci-home"><StaysHome />{t('folders.staysHome')}</p>}
        {folder.running && (can.refresh || can.remove) && <p>{t('folders.untilEnd')}</p>}
        {folder.download && <div data-folder-files="" className="ci-files">{zip.problem && <Failed>{zip.problem}</Failed>}{zip.note}{zip.button}</div>}
      </div>
      <div className="ci-rows">
        {can.refresh && folder.project && !folder.running && !folder.closed && row('newer', t('folders.refresh'), folder.newer ? String(folder.newer) : '')}
        {renames && row('name', t('folders.rename'))}
        {can.remove && !folder.running && row('out', t('folders.takeOut'))}
      </div>
    </>
  );
}

export interface CodeImport {
  /** The server offers it and there is something to choose from or to make. */
  offered: boolean;
  /** One thing fills the sheet: the list of the server's folders does not belong under it. */
  deep: boolean;
  /** The sheet's own title while something fills it, else null. */
  title: string | null;
  /** What stands at the top of the sheet; null where it isn't offered. */
  view: ReactNode;
  /** A folder's name by its id; empty for one that is not his own. */
  nameOf: (id: string) => string;
  /** What is being brought in, in words, or empty. */
  busy: string;
}

/** His chat projects and his own folders, for the sheet that says what a task works in. It draws the inside of a ChoiceSheet; the sheet, its button and the server's folders are
 *  the caller's. `start`: the sheet opens at this project instead of the list. */
export function useCodeImport({ open, chosen = '', held = false, onChoose, start, onNo = () => undefined }: { open: boolean; chosen?: string; held?: boolean; onChoose: (folder: Pick<CodeFolder, 'id' | 'name'>) => void; start?: Ref; /** He said no, with `start`: there is no list to go back to. */ onNo?: () => void }): CodeImport {
  const t = useT();
  const { offer, coming, missed } = useCodeFolders();
  const { projects } = useWorkspace();
  const home: View = start ? { at: 'project', project: start } : LIST;
  const [view, setView] = useState<View>(home);
  const [was, setWas] = useState(open);
  const [all, setAll] = useState(false);
  // It opens at its start each time. While it closes, what was in it stays until it is gone.
  if (was !== open) { setWas(open); if (open) { setView(home); setAll(false); } }
  useEffect(() => { if (open) void loadFolders(); }, [open]);
  const body = useRef<HTMLDivElement>(null);
  const place = `${view.at} ${'id' in view ? view.id : ''}`;
  const before = useRef(place);
  // Another view has other buttons: the focus goes to its start instead of nowhere.
  useEffect(() => { if (open && before.current !== place) body.current?.focus({ preventScroll: true }); before.current = place; }, [open, place]);
  const now = useRef({ chosen, onChoose });
  now.current = { chosen, onChoose };
  const live = useRef(true);
  useEffect(() => { live.current = true; return () => { live.current = false; }; }, []);

  const folders = offer?.folders.filter((f) => f.kind !== 'server') ?? [];
  const can = offer?.can;
  const offered = !!can && (can.import || can.empty || folders.length > 0);
  const nameOf = (id: string) => folders.find((f) => f.id === id)?.name ?? '';
  const busy = coming ? t('folders.bringingName', { name: coming.name }) : '';
  if (!offered || !can) return { offered: false, deep: false, title: null, view: null, nameOf, busy: '' };

  /** Made, and chosen with that, unless he has chosen another folder or left the page meanwhile. */
  const make = async (from: Parameters<typeof makeFolder>[0]): Promise<string> => {
    const at = now.current.chosen;
    const r = await makeFolder(from);
    if (isRefusal(r)) return r.refused;
    if (live.current && now.current.chosen === at) now.current.onChoose(r);
    return '';
  };
  const folder = 'id' in view ? folders.find((f) => f.id === view.id) : undefined;
  const list = () => setView(LIST);

  let title: string | null = null;
  let inside: ReactNode;
  let back: (() => void) | null = list;
  if (view.at === 'project') {
    title = t('folders.bringTitle', { project: view.project.name });
    if (start) back = null;
    inside = <ProjectView key={view.project.id} project={view.project} have={folders.find((f) => f.project?.id === view.project.id)} coming={coming} missed={missed?.projectId === view.project.id ? missed.code : ''} onHave={onChoose} onBring={make} onNo={start ? onNo : list} />;
  } else if (view.at === 'empty') {
    title = t('folders.newEmpty');
    inside = <NameView start="" label={t('folders.make')} onSave={(name) => make({ name })} />;
  } else if (view.at !== 'list' && folder) {
    const up = () => setView({ at: 'folder', id: folder.id });
    title = view.at === 'folder' ? folder.name : t(view.at === 'newer' ? 'folders.refresh' : view.at === 'name' ? 'folders.rename' : 'folders.outTitle', { name: folder.name });
    if (view.at !== 'folder') back = up;
    inside = view.at === 'folder' ? <FolderView folder={folder} can={can} onView={setView} />
      : view.at === 'newer' ? <NewerView folder={folder} onDone={up} />
        : view.at === 'name' ? <NameView start={folder.name} label={t('common.save')} onSave={async (name) => { const r = await renameFolder(folder.id, name); if (!r) up(); return r?.refused ?? ''; }} />
          : <OutView folder={folder} onDone={list} />;
  }
  if (title === null) {
    // Also when the folder he was looking at is gone.
    const inCode = folders.filter((f) => f.project);
    const rest = can.import ? projects.filter((p) => !p.archived && !inCode.some((f) => f.project?.id === p.id)) : [];
    const own = folders.filter((f) => !f.project);
    const few = all || rest.length <= 6 ? rest : rest.slice(0, 5);
    const pick = (f: CodeFolder) => <FolderRow key={f.id} folder={f} can={can} on={f.id === chosen} held={held} onPick={() => onChoose(f)} onMore={() => setView({ at: 'folder', id: f.id })} />;
    inside = (
      <>
        {missed && <div className="ci-text"><Failed>{t('folders.missed', { name: missed.name })} {words(t, LOOK_AGAIN.includes(missed.code) ? 'failed' : missed.code)}</Failed></div>}
        {inCode.length + rest.length > 0 && (
          <div role="group" aria-label={t('folders.projects')} className="ci-rows"><p aria-hidden="true">{t('folders.projects')}</p>
            {inCode.map(pick)}
            {few.map((p) => <button key={p.id} type="button" data-project={p.id} className="ci-pick" disabled={held} onClick={() => { seenMissed(); setView({ at: 'project', project: { id: p.id, name: p.name } }); }}>
              <span dir="auto">{p.name}</span><span className="ci-note">{t(coming?.projectId === p.id ? 'folders.bringing' : 'folders.bringIn')}</span><ChevronRight aria-hidden strokeWidth={1.75} /></button>)}
            {few.length < rest.length && <button type="button" className="choice-more" onClick={() => setAll(true)}><span>{t('projects.code.showAllTasks', { count: rest.length })}</span></button>}
          </div>
        )}
        {(own.length > 0 || can.empty) && (
          <div role="group" aria-label={t('folders.own')} className="ci-rows"><p aria-hidden="true">{t('folders.own')}</p>
            {own.map(pick)}
            {can.empty && <button type="button" data-new-empty="" className="ci-pick" disabled={held || !!coming} onClick={() => setView({ at: 'empty' })}><span>{t('folders.newEmpty')}</span><ChevronRight aria-hidden strokeWidth={1.75} /></button>}
          </div>
        )}
      </>
    );
  }
  return {
    offered, deep: title !== null, title, nameOf, busy,
    view: (
      <div ref={body} tabIndex={-1} role={title ? 'group' : undefined} aria-label={title ?? undefined} data-code-import={title ? view.at : 'list'} className="code-import">
        {title && <div className="ci-head">{back && <button type="button" data-back="" aria-label={t('common.back')} onClick={back}><ChevronLeft aria-hidden strokeWidth={1.75} /></button>}<h2 dir="auto">{title}</h2></div>}
        {inside}
      </div>
    ),
  };
}

/** A folder of his: the name chooses it, the dots open what can be done with it. */
function FolderRow({ folder: f, can, on, held, onPick, onMore }: { folder: CodeFolder; can: Can; on: boolean; held: boolean; onPick: () => void; onMore: () => void }) {
  const t = useT();
  const note = f.closed ? t('folders.closed') : f.running ? t('folders.working') : f.newer ? t.plural('folders.newer', f.newer) : '';
  return (
    <div className="ci-row">
      <button type="button" data-own-folder={f.id} className="ci-pick" aria-pressed={on} disabled={held || f.closed} onClick={onPick}>
        <span dir="auto">{f.name}{f.staysHome && <StaysHome />}{f.project && f.project.name !== f.name && <small>{t('folders.from', { project: f.project.name })}</small>}</span>
        {note && <span className="ci-note">{note}</span>}
        {on && <Check aria-hidden strokeWidth={1.75} />}
      </button>
      {(can.refresh || can.rename || can.remove || f.closed || f.staysHome || f.download) && <button type="button" data-more={f.id} className="ci-more" aria-label={t('folders.more', { name: f.name })} onClick={onMore}><MoreHorizontal aria-hidden strokeWidth={1.75} /></button>}
    </div>
  );
}

/** On a project's page: "Work on this in Code". A project that is in Code already is chosen at once; else the sheet says first what would go in. Nothing where the server doesn't offer it.
 *  Its folder is then the one the next task works in, on Code's page. */
export function WorkInCode({ project }: { project: Ref }) {
  const t = useT();
  const user = useContext(SessionContext)?.user.id ?? '';
  const [open, setOpen] = useState(false);
  const { offer } = useCodeFolders();
  const have = offer?.folders.find((f) => f.project?.id === project.id);
  const ready = (f: Pick<CodeFolder, 'id'>) => { setOpen(false); keepFolder(user, f.id); goPath('code', 'new'); };
  const seen = useRef(open);
  seen.current = open;
  // Closed while it was being brought in: it is there the next time he presses, and nobody is taken to another page.
  const sheet = useCodeImport({ open, onChoose: (f) => { if (seen.current) ready(f); }, start: project, onNo: () => setOpen(false) });
  if (!sheet.offered || (!have && !offer?.can.import)) return null;
  return (
    <ChoiceSheet title={sheet.title ?? t('folders.workOnThis')} open={open} onOpen={(o) => { if (o && have && !have.closed) ready(have); else setOpen(o); }}
      trigger={<button type="button" data-work-in-code="" className="ci-work"><span>{sheet.busy || t('folders.workOnThis')}</span><ChevronRight aria-hidden strokeWidth={1.75} /></button>}>
      {sheet.view}
    </ChoiceSheet>
  );
}
