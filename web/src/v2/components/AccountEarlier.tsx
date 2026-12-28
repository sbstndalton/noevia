import { useLayoutEffect } from 'react';
import { OTHER_ACCOUNT, showSeal, type Earlier } from '../../shared/cli-earlier';
import '../i18n/chat';
import { useT } from '../i18n';
import { formatCount } from '../i18n/format';
import { Button } from './ui/button';
import { Popover, PopoverContent, PopoverTrigger } from './ui/popover';

const n = (v: number) => formatCount(v, undefined, 0);

/** At the message box, before anything is sent: how much of this chat the picked sign-in will read. A press says what stays here and why, above the line: the box below stays free. */
export function AccountEarlier({ chatId, earlier, name, onNewChat }: { chatId: string; earlier: Earlier; name: string; onNewChat: () => void }) {
  const t = useT();
  const { state, sent, total, tooOld, unproven, from, others: ofOthers, old, seal } = earlier;
  // The message may take answers of other models along only while this line says so.
  useLayoutEffect(() => showSeal(chatId, seal), [chatId, seal, name]);
  const others = from.filter((f) => f !== name).map((f) => (f === OTHER_ACCOUNT ? t('chat.earlier.otherAccount') : f));
  const nothing = state !== 'ok' || sent === 0;
  const refused = state === 'diary' || state === 'unchecked';
  const line = refused ? t(`chat.earlier.${state}`, { name })
    : nothing ? t('chat.earlier.none', { name })
      : sent === total ? t('chat.earlier.all', { name })
        : t('chat.earlier.some', { name, sent: n(sent), total: n(total) });
  const details = refused ? [] : [
    tooOld > 0 ? t('chat.earlier.tooOld', { count: n(tooOld) }) : null,
    unproven > 0 && ofOthers === undefined ? t('chat.earlier.unproven', { count: n(unproven) }) : null,
    others.length > 0 ? t('chat.earlier.from', { others: others.join(', '), name }) : null,
    old && unproven > 0 ? t('chat.earlier.oldWhy') : null,
  ].filter((d): d is string => d !== null);
  // Where answers of other models may go along, how many of those that go are theirs and what stays is said without a press.
  const more = refused || ofOthers === undefined ? '' : [
    ofOthers > 0 ? t.plural('chat.earlier.others', ofOthers, { count: n(ofOthers) }) : null,
    unproven > 0 ? (old ? t('chat.earlier.old') : t.plural('chat.earlier.stay', unproven, { count: n(unproven) })) : null,
  ].filter((d): d is string => d !== null).join(' ');
  return (
    <div data-account-earlier={nothing ? (refused ? state : 'none') : 'some'} className="mb-2 flex flex-wrap items-center gap-x-3 gap-y-1 px-1 text-xs text-fg-muted">
      {details.length > 0 ? (
        <Popover>
          <PopoverTrigger asChild>
            <button type="button" className="min-h-8 phone:min-h-touch min-w-0 rounded-md px-1.5 text-left underline decoration-dotted underline-offset-4 outline-none hover:text-fg focus-visible:ring-2 focus-visible:ring-ring">{line}</button>
          </PopoverTrigger>
          <PopoverContent side="top" align="start" className="w-auto max-w-(--radix-popover-content-available-width) px-3 py-2 text-xs text-fg-muted">
            <ul className="flex max-w-sm flex-col gap-1">{details.map((d) => <li key={d}>{d}</li>)}</ul>
          </PopoverContent>
        </Popover>
      ) : <p role="status" className="min-w-0 px-1.5">{line}{more && <span data-earlier-others=""> {more}</span>}</p>}
      {details.length > 0 && more && <p role="status" data-earlier-others="" className="order-last w-full px-1.5">{more}</p>}
      {nothing && <Button type="button" size="sm" variant="ghost" className="-ml-1.5" onClick={onNewChat}>{t('chat.earlier.newChat', { name })}</Button>}
    </div>
  );
}
