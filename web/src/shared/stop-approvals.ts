// sbstndalton/noevia#2960, ported from the classic client (noevia#3458): Stop in the tab that runs a reply reaches the server like a
// closed tab, and a reply waits on its open approval card after its client goes away. A card still open when Stop is pressed would stay
// listed for up to five minutes. So Stop starts a deny post for each card the streaming reply waits on, before it aborts the request.
// A card whose answer (Approve, Allow for this chat, Deny) is already on its way is not declined: the server may have taken that answer.
import type { Message } from './types';

/** Approval ids this tab declined on Stop. Ids are unique per request and the set lives only as long as the page.
 *  This tab no longer sends an answer for an id in here and no longer lists it as an open question. */
export const declinedOnStop = new Set<string>();

/** Approval ids whose answer this tab has posted and not yet heard back on. Stop leaves these alone, because the server may
 *  already have taken that answer (an approved write may already have run). */
export const answerInFlight = new Set<string>();

/** The approval ids the given reply still waits on: pending calls with an id this tab has not declined and is not answering right now. */
export function waitingApprovalIds(reply: Pick<Message, 'toolCalls'> | undefined): string[] {
  const ids: string[] = [];
  for (const call of reply?.toolCalls ?? []) {
    if (call.status === 'pending' && call.approvalId && !declinedOnStop.has(call.approvalId) && !answerInFlight.has(call.approvalId) && !ids.includes(call.approvalId)) ids.push(call.approvalId);
  }
  return ids;
}

/** Stop was pressed: start a deny post for every card the reply waits on and return their ids. Only the one reply given is looked at, never other
 *  chats or earlier replies. A failed post changes nothing (the server's own timeout still ends the question), so it is not shown. */
export function declineOnStop(reply: Pick<Message, 'toolCalls'> | undefined, deny: (approvalId: string) => Promise<unknown>): string[] {
  const ids = waitingApprovalIds(reply);
  for (const id of ids) {
    declinedOnStop.add(id);
    // The post starts now, before the caller aborts; its outcome is not waited for and a failure is swallowed.
    try { void Promise.resolve(deny(id)).catch(() => undefined); } catch { /* a post that cannot even start changes nothing either */ }
  }
  return ids;
}
