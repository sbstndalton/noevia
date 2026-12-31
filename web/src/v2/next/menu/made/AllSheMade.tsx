// Everything Novie gave him, the newest first: from the talk, from older ones and from his tasks. Each opens and is saved as under her message (surfaces/NovieMade.tsx). The list is read at her door
// each time and lives in this page only while it is open: nothing of it is kept in the browser. What isn't for this list her door leaves out, and says nothing of it; neither does the page.
import { useEffect, useRef, useState, useSyncExternalStore } from 'react';
import { novieTabOf, type NovieTab } from '../../../data/novie-tab';
import { LOOKS, type GivenPage, type Made } from '../../../data/novie-made';
import { useTasksOf } from '../../../data/novie-tasks';
import { NovieMadeOpen, NovieMadeTile } from '../../../surfaces/NovieMade';
import { goPath } from '../../../shell/routes';
import { TASKS_SUB } from '../../../shell/nav-list';
import { useT } from '../../../i18n';
import { formatDateTime } from '../../../i18n/format';
import '../../../i18n/novie';
import '../../../i18n/shell';
import '../../../i18n/nextMenu';
import '../../../surfaces/novie-chat.css';
import { EmptyHonest } from '../EmptyHonest';

type Seen = { how: 'loading' | 'lost' | 'none' } | { how: 'here'; page: GivenPage; more: 'loading' | 'lost' | null };

/** What is new stands above what he has before him already. When nothing of that is on the new page, the list begins again there. What stays below isn't asked for again: a file whose turn she has
 *  marked private since keeps its name there until he opens this page anew. */
export function joined(old: GivenPage, now: GivenPage): GivenPage {
  const last = now.list.at(-1)?.made, at = old.list.findIndex((x) => x.made === last), rest = at < 0 ? [] : old.list.slice(at + 1);
  return rest.length ? { list: [...now.list, ...rest], older: old.older, complete: now.complete && old.complete } : now;
}

export function AllSheMade({ userId, tab }: { userId: string; /** Only a test gives one. */ tab?: Pick<NovieTab, 'made' | 'tasks'> }) {
  const t = useT(), { made: store, tasks } = tab ?? novieTabOf(userId), hasTasks = useTasksOf(tasks).on, [seen, setSeen] = useState<Seen>({ how: 'loading' }), list = useRef<HTMLUListElement>(null), going = useRef<AbortController | null>(null), now = useRef(seen), goes = useRef(false);
  const { peeks, missed } = useSyncExternalStore(store.subscribe, store.snapshot, store.snapshot);
  now.current = seen;
  // The button he pressed is gone with the list that began again: the focus goes to the new one.
  useEffect(() => { if (goes.current && list.current) { goes.current = false; list.current.focus({ preventScroll: true }); } }, [seen]);
  const begin = async (quiet: boolean) => {
    going.current?.abort();
    const mine = going.current = new AbortController();
    if (!quiet) setSeen({ how: 'loading' });
    const got = await store.all(null, mine.signal), was = now.current;
    if (mine.signal.aborted) return;
    if (typeof got === 'object') setSeen({ how: 'here', page: was.how === 'here' ? joined(was.page, got) : got, more: null });
    // What stands there is still true: she gave it to him.
    else if (was.how === 'here') setSeen({ ...was, more: null });
    else setSeen({ how: got === 'none' ? 'none' : 'lost' });
  };
  const further = async (page: GivenPage) => {
    going.current?.abort();
    const mine = going.current = new AbortController();
    setSeen({ how: 'here', page, more: 'loading' });
    const got = await store.all(page.older, mine.signal);
    if (mine.signal.aborted) return;
    if (got === 'gone') { now.current = { how: 'loading' }; goes.current = true; void begin(false); return; }
    if (typeof got !== 'object') { setSeen({ how: 'here', page, more: 'lost' }); return; }
    const there = new Set(page.list.map((x) => x.made));
    setSeen({ how: 'here', page: { list: [...page.list, ...got.list.filter((x) => !there.has(x.made))], older: got.older, complete: page.complete && got.complete }, more: null });
    // The button is gone: the focus stays with the list, not nowhere.
    if (!got.older) list.current?.focus({ preventScroll: true });
  };
  useEffect(() => {
    void begin(false);
    const back = () => { const here = document.visibilityState === 'visible'; store.restPeeks(!here); if (here) void begin(true); };
    document.addEventListener('visibilitychange', back);
    store.restPeeks(document.visibilityState !== 'visible');
    // The small pictures are for this visit: they go when he does.
    return () => { document.removeEventListener('visibilitychange', back); going.current?.abort(); store.peekAll(false); };
  }, [store]);
  const page = seen.how === 'here' ? seen.page : null;
  const byId = page ? new Map(page.list.map((g) => [g.made, g])) : null;
  const extra = (it: Made) => {
    const given = byId?.get(it.made);
    if (!given) return undefined;
    return {
      about: <time dateTime={given.at}>{formatDateTime(new Date(given.at))}</time>,
      acts: hasTasks && given.task ? (
        <a
          href={`#/agents/${TASKS_SUB}/${given.task}`}
          className="nx-chip"
          data-next-made-task=""
          onClick={(e) => {
            if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) return;
            e.preventDefault();
            store.shut();
            goPath('agents', TASKS_SUB, given.task!);
          }}
        >
          {t('nextMenu.made.inTask')}
        </a>
      ) : undefined,
    };
  };
  return (
    <section aria-label={t('novie.made.list')} data-next-made-hers={seen.how}>
      <NovieMadeOpen store={store} extra={extra} />
      <div role="status">
        {seen.how === 'loading' && <p className="nx-empty">{t('nextMenu.made.loading')}</p>}
        {page?.complete && !page.list.length && (
          <EmptyHonest
            kind="empty"
            surface="made"
            message={t('nextMenu.made.nothing')}
            messageProps={{ 'data-next-made-nothing': '' }}
          />
        )}
      </div>
      {seen.how === 'lost' && <Unknown again={() => void begin(false)} />}
      {seen.how === 'none' && (
        <EmptyHonest
          kind="empty"
          surface="made"
          message={t('nextMenu.made.inTalks')}
          action={<a href="#/agents" className="nx-btn" data-next-made-open-chat="">{t('rail.hers.talk')}</a>}
        />
      )}
      {page?.list.some((x) => !x.gone && LOOKS[x.type] === 'picture') && (
        <div className="nx-actions"><button type="button" className="nx-chip" data-next-made-pictures={peeks ? 'on' : 'off'} onClick={() => store.peekAll(!peeks)}>{t(peeks ? 'nextMenu.made.hidePictures' : 'nextMenu.made.showPictures')}</button></div>
      )}
      <div role="status">{peeks && missed && <p className="nx-empty" data-next-made-missed="">{t('nextMenu.made.picturesMissed')}</p>}</div>
      {!!page?.list.length && (
        <ul ref={list} tabIndex={-1} className="nxm-grid nxm-made" data-sky-glass="" aria-label={t('novie.made.list')}>
          {page.list.map((it) => (
            <NovieMadeTile
              key={it.made}
              it={it}
              gone={it.gone}
              store={store}
              goneFooter={(
                <p className="nt-made-says nxm-where">
                  <time dateTime={it.at}>{formatDateTime(new Date(it.at))}</time>
                  {hasTasks && it.task && (
                    <a
                      href={`#/agents/${TASKS_SUB}/${it.task}`}
                      data-next-made-task=""
                      onClick={(e) => {
                        if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) return;
                        e.preventDefault();
                        goPath('agents', TASKS_SUB, it.task!);
                      }}
                    >
                      {t('nextMenu.made.inTask')}
                    </a>
                  )}
                </p>
              )}
            />
          ))}
        </ul>
      )}
      {page?.older && <div className="nx-actions"><button type="button" className="nx-btn" data-next-made-more="" aria-disabled={seen.how === 'here' && seen.more === 'loading' || undefined} onClick={() => { if (seen.how === 'here' && seen.more !== 'loading') void further(page); }}>{t('nextMenu.made.more')}</button></div>}
      {seen.how === 'here' && seen.more === 'lost' && <p role="alert" className="nx-empty">{t('nextMenu.made.unknown')}</p>}
      {/* Said at the end of what is there, and without a number: nobody has one. */}
      {page && !page.older && !page.complete && <p className="nx-empty" data-next-made-older="">{t('nextMenu.made.older')}</p>}
    </section>
  );
}

function Unknown({ again }: { again: () => void }) {
  const t = useT();
  return (
    <EmptyHonest
      kind="unreachable"
      surface="made"
      role="alert"
      rootProps={{ 'data-next-made-lost': '' }}
      message={t('nextMenu.made.unknown')}
      action={<button type="button" className="nx-btn" data-next-made-again="" onClick={again}>{t('nextMenu.made.retry')}</button>}
    />
  );
}
