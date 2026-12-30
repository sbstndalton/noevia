// Files Novie made and gave him (surfaces/NovieMade.tsx; server: rs/bins/noevia-server/src/novie_tab/made.rs). Nothing is fetched before he presses, and what was
// fetched lives in this object only while it is open: no storage, no address of its own, gone with a lock and a sign-out.
import { cleanFileName } from './novie-files';
import { drawable, MOST as WALLED } from '../lib/wall';

/** What her door says is in a file, by what is in it. The page never goes by the name. */
export type MadeType = 'image/png' | 'image/jpeg' | 'image/gif' | 'image/webp' | 'application/pdf' | 'image/svg+xml' | 'text/html' | 'text/markdown' | 'text/plain' | 'application/octet-stream';
export interface Made { made: string; name: string; type: MadeType; size: number }
/** `picture`, `words` and `walled` can be looked at here; the rest is only for saving. */
export const LOOKS: Record<MadeType, 'picture' | 'words' | 'walled' | null> = {
  'image/png': 'picture', 'image/jpeg': 'picture', 'image/gif': 'picture', 'image/webp': 'picture', 'text/markdown': 'words', 'text/plain': 'words', 'text/html': 'walled', 'image/svg+xml': 'walled',
  'application/pdf': null, 'application/octet-stream': null,
};
/** Under one message, and the largest one. */
const UNDER = 10;
const LARGEST = 5 * 1024 * 1024;

/** Only what the page can use, with a name that hides and turns nothing. An older door names none, and then there is no field. */
export function madeOf(raw: unknown, most = UNDER): { made?: Made[] } {
  const made: Made[] = [];
  for (const x of Array.isArray(raw) ? raw as Partial<Made>[] : []) {
    if (typeof x?.made !== 'string' || !/^[\w-]{1,64}$/.test(x.made) || typeof x.name !== 'string' || !Number.isSafeInteger(x.size) || x.size! < 0 || made.length === most || made.some((m) => m.made === x.made)) continue;
    made.push({ made: x.made, name: cleanFileName(x.name), type: typeof x.type === 'string' && Object.hasOwn(LOOKS, x.type) ? x.type : 'application/octet-stream', size: x.size! });
  }
  return made.length ? { made } : {};
}

/** `gone`: her door no longer has it. `lost`: it didn't arrive, and can be asked for again. */
export type MadeFault = 'gone' | 'lost';
/** The bytes, and what the server found in them. */
interface Got { bytes: Uint8Array<ArrayBuffer>; type: string }
export interface MadeState {
  open: { it: Made; how: 'fetching' | 'here' | MadeFault; got: Got | null } | null;
  /** What became of the last press on a card. */
  cards: Record<string, 'fetching' | MadeFault>;
  /** Small pictures in "What she made", by file; null until he presses for them. */
  peeks: Record<string, string> | null;
  /** Some of those he pressed for didn't arrive or can't be drawn. */
  missed: boolean;
}

/** What is drawn for a file that is here. The door's word and the server's own look at the bytes must agree; otherwise it is only for saving. */
export type Drawn = { as: 'picture'; src: string } | { as: 'words'; text: string; /** All of it, when only the beginning is shown. */ whole: string | null } | { as: 'page' | 'drawing'; code: string } | { as: 'empty' | 'large' | 'cannot' };
export function drawnFrom(it: Made, { bytes, type }: Got): Drawn {
  const look = LOOKS[it.type];
  if (!bytes.length) return { as: 'empty' };
  if (look === 'picture') return LOOKS[type as MadeType] === 'picture' ? { as: 'picture', src: `data:${type};base64,${base64(bytes)}` } : { as: 'cannot' };
  if (look === null || !/^text\/plain\b/.test(type)) return { as: 'cannot' };
  const text = new TextDecoder().decode(bytes);
  if (look === 'words') return text.length > WALLED ? { as: 'words', text: text.slice(0, WALLED), whole: text } : { as: 'words', text, whole: null };
  if (text.length > WALLED) return { as: 'large' };
  const as = drawable(text, it.type === 'text/html' ? 'html' : 'svg');
  return as ? { as, code: text } : { as: 'empty' };
}
function base64(bytes: Uint8Array): string {
  let all = '';
  for (let at = 0; at < bytes.length; at += 0x8000) all += String.fromCharCode(...bytes.subarray(at, at + 0x8000));
  return btoa(all);
}

/** One in the list of everything she gave him. `gone`: only its name is left. `task`: it was given in that task of his. */
export interface Given extends Made { at: string; gone: boolean; task: string | null }
/** A page of that list, the newest first. `complete` is false when there are more that nobody listed. */
export interface GivenPage { list: Given[]; older: string | null; complete: boolean }
export function givenPage(raw: unknown): GivenPage | null {
  const { list, older, complete } = (raw ?? {}) as { list?: unknown; older?: unknown; complete?: unknown };
  if (!Array.isArray(list)) return null;
  const all = (list as Partial<Given>[]).flatMap((x) => {
    const it = madeOf([x], 1).made?.[0];
    return it && typeof x.at === 'string' && !Number.isNaN(Date.parse(x.at)) ? [{ ...it, at: x.at, gone: x.gone === true, task: typeof x.task === 'string' ? x.task : null }] : [];
  });
  return { list: all, older: typeof older === 'string' ? older : null, complete: complete === true && all.length === list.length };
}

export interface MadeDeps {
  fetch: (path: string, init?: RequestInit) => Promise<Response>;
  /** Her door wants a touch first. */
  locked: () => void;
  save: (bytes: Uint8Array<ArrayBuffer>, name: string) => void;
  /** A small copy of a picture, as a `data:` address; null when the browser can't read it. */
  small?: (bytes: Uint8Array<ArrayBuffer>, type: string) => Promise<string | null>;
}
const EMPTY: MadeState = { open: null, cards: {}, peeks: null, missed: false };
/** So many small pictures are kept at most, and after so many failures in a row nothing more is asked for until he presses again. */
const PEEKS = 200;
const FAILS = 3;
class NotThere extends Error { constructor(readonly why: MadeFault) { super(why); } }

export class NovieMadeStore {
  private state = EMPTY;
  private readonly listeners = new Set<() => void>();
  private looking: AbortController | null = null;
  private readonly saving = new Map<string, AbortController>();
  /** Small pictures: whose tiles are on the screen, which of them isn't tried again, and the one on its way. */
  private readonly near = new Map<string, Made>();
  private readonly tried = new Set<string>();
  private peeking: { made: string; stop: AbortController } | null = null;
  private fails = 0;
  private resting = false;

  constructor(private readonly deps: MadeDeps) {}

  subscribe = (fn: () => void): (() => void) => { this.listeners.add(fn); return () => { this.listeners.delete(fn); }; };
  snapshot = (): MadeState => this.state;
  private set(state: MadeState): void { this.state = state; for (const fn of [...this.listeners]) fn(); }
  private card(it: Made, how: MadeState['cards'][string] | null): void {
    const { [it.made]: _, ...cards } = this.state.cards;
    this.set({ ...this.state, cards: how ? { ...cards, [it.made]: how } : cards });
  }

  /** He pressed it: large, over the talk. Types that can't be previewed open the window without fetching so Save fetches only on demand. */
  async look(it: Made): Promise<void> {
    this.looking?.abort();
    if (LOOKS[it.type] === null) {
      this.looking = null;
      const cards = this.state.cards[it.made] === 'lost' ? (({ [it.made]: _, ...rest }) => rest)(this.state.cards) : this.state.cards;
      this.set({ ...this.state, cards, open: { it, how: 'here', got: null } });
      return;
    }
    const mine = this.looking = new AbortController();
    this.dropPeek();
    this.card(it, null);
    this.set({ ...this.state, open: { it, how: 'fetching', got: null } });
    try {
      const got = await this.fetched(it, mine.signal);
      if (!mine.signal.aborted) this.set({ ...this.state, open: { it, how: 'here', got } });
    } catch (e) {
      if (mine.signal.aborted) return;
      const why = e instanceof NotThere ? e.why : 'lost';
      this.set({ ...this.state, open: { it, how: why, got: null } });
      if (why === 'gone') this.card(it, why);
    }
    void this.nextPeek();
  }
  shut(): void { this.looking?.abort(); this.looking = null; this.set({ ...this.state, open: null }); void this.nextPeek(); }

  async save(it: Made): Promise<void> {
    const { open } = this.state;
    if (open?.it.made === it.made && open.got) { this.deps.save(open.got.bytes, it.name); return; }
    if (this.saving.has(it.made)) return;
    const mine = new AbortController();
    this.saving.set(it.made, mine);
    this.dropPeek();
    this.card(it, 'fetching');
    try {
      const { bytes } = await this.fetched(it, mine.signal);
      if (mine.signal.aborted) return;
      this.card(it, null);
      this.deps.save(bytes, it.name);
    } catch (e) {
      if (!mine.signal.aborted) this.card(it, e instanceof NotThere ? e.why : 'lost');
    } finally { if (this.saving.get(it.made) === mine) this.saving.delete(it.made); void this.nextPeek(); }
  }

  /** "Show pictures" in "What she made", for as long as he is on that page. One file at a time, only while its tile is on the screen, and never while a file he pressed himself is on its way: her door
   *  never has more to do for it than for his own presses. Only the small copy stays, and only here. */
  peekAll(on: boolean): void { this.dropPeek(); this.tried.clear(); this.fails = 0; this.set({ ...this.state, peeks: on ? {} : null, missed: false }); void this.nextPeek(); }
  peek(it: Made): void { this.near.set(it.made, it); void this.nextPeek(); }
  unpeek(it: Made): void { this.near.delete(it.made); if (this.peeking?.made === it.made) { this.dropPeek(); void this.nextPeek(); } }
  /** The page is out of sight: what is on its way is dropped, and it goes on when he is back. */
  restPeeks(on: boolean): void { this.resting = on; if (on) this.dropPeek(); else void this.nextPeek(); }
  private dropPeek(): void { this.peeking?.stop.abort(); this.peeking = null; }
  private async nextPeek(): Promise<void> {
    const { peeks, open, cards } = this.state, { small } = this.deps;
    if (!peeks || !small || this.peeking || this.resting || this.saving.size || open?.how === 'fetching' || this.fails >= FAILS) return;
    const it = [...this.near.values()].find((x) => LOOKS[x.type] === 'picture' && !Object.hasOwn(peeks, x.made) && !this.tried.has(x.made) && cards[x.made] !== 'gone');
    if (!it) return;
    const mine = this.peeking = { made: it.made, stop: new AbortController() };
    let src: string | null = null, why: MadeFault | null = null;
    try {
      const { bytes, type } = await this.fetched(it, mine.stop.signal);
      // As when it is opened: her door's word and the server's own look at the bytes must agree.
      if (this.peeking === mine && LOOKS[type as MadeType] === 'picture') src = await small(bytes, type);
    } catch (e) { why = e instanceof NotThere ? e.why : 'lost'; }
    if (this.peeking !== mine || !this.state.peeks) return;
    this.peeking = null;
    this.fails = why === 'lost' ? this.fails + 1 : 0;
    if (src) {
      const all = { ...this.state.peeks, [it.made]: src }, ids = Object.keys(all), old = ids.length > PEEKS ? ids.find((id) => !this.near.has(id)) : undefined;
      if (old) delete all[old];
      this.set({ ...this.state, peeks: all });
    } else {
      this.tried.add(it.made);
      if (why === 'gone') this.card(it, why); else this.set({ ...this.state, missed: true });
    }
    void this.nextPeek();
  }

  /** One page of everything she gave him; `before` is the `older` of the page before. It is read anew each time and kept only by the page that asks. `none`: her side has no such list. `gone`: that
   *  place in the list is no more. */
  async all(before: string | null, signal: AbortSignal): Promise<GivenPage | 'none' | 'gone' | 'lost'> {
    try {
      const res = await this.deps.fetch(`/api/novie-tab/made-all?limit=30${before ? `&before=${encodeURIComponent(before)}` : ''}`, { cache: 'no-store', signal }), said: unknown = await res.json();
      if (res.ok) return givenPage(said) ?? 'lost';
      const { code } = (said ?? {}) as { code?: unknown };
      if (code === 'locked' && !signal.aborted) this.deps.locked();
      return code === 'bad_request' ? 'none' : code === 'not_found' && before ? 'gone' : 'lost';
    } catch { return 'lost'; }
  }

  /** A lock, a sign-out: nothing of a file stays, and what is on its way is dropped. */
  clear(): void {
    this.looking?.abort(); this.looking = null;
    for (const s of this.saving.values()) s.abort();
    this.saving.clear();
    this.dropPeek(); this.near.clear(); this.tried.clear(); this.fails = 0;
    this.set(EMPTY);
  }

  private async fetched(it: Made, signal: AbortSignal): Promise<Got> {
    // The name goes in a header, not in the address: that can end up in a log.
    const res = await this.deps.fetch(`/api/novie-tab/made?made=${encodeURIComponent(it.made)}`, { cache: 'no-store', signal, headers: { 'x-novie-file': new URLSearchParams({ name: it.name }).toString() } });
    if (!res.ok) {
      const said = await res.json().catch(() => null) as { code?: unknown } | null;
      if (said?.code === 'locked' && !signal.aborted) this.deps.locked();
      throw new NotThere(said?.code === 'not_found' ? 'gone' : 'lost');
    }
    const bytes = new Uint8Array(await res.arrayBuffer());
    // Her door says the exact size: another one is not her file, or not all of it.
    if (bytes.length !== it.size || bytes.length > LARGEST) throw new NotThere('lost');
    return { bytes, type: res.headers.get('content-type') ?? '' };
  }
}
