// sbstndalton/noevia#2960: Stop in the tab that runs a turn reaches the server like a closed tab (the request is dropped), and since
// #2936/#2952 a turn waits on its open approval card after its client goes away. So a card still open when Stop is pressed would stay
// listed (GET /api/tool-approvals?chat=) for up to five minutes, and another tab of the chat could show a card whose approval runs
// nothing. Stop therefore declines the cards this tab's turn is waiting on, before the request is aborted.
import type { Message } from './types';

/** Approval ids this tab has already answered (#792). Ids are unique per request and the set lives
 *  only as long as the page, so it stays small; a reload settles every pending card anyway. */
export const decidedApprovals = new Set<string>();

/** The write cards the running reply (the chat's last assistant message) still waits on and this tab has not answered. */
export function waitingApprovalIds(messages: readonly Message[], answered: ReadonlySet<string> = decidedApprovals): string[] {
  let reply: Message | undefined;
  for (let i = messages.length - 1; i >= 0; i--) if (messages[i].role === 'assistant') { reply = messages[i]; break; }
  const ids: string[] = [];
  for (const call of reply?.toolCalls ?? []) {
    if (call.status === 'pending' && call.approvalId && !answered.has(call.approvalId) && !ids.includes(call.approvalId)) ids.push(call.approvalId);
  }
  return ids;
}

/** Stop was pressed: decline every card the reply is waiting on. A failed post changes nothing (the server's own timeout
 *  still ends the question), so it is not shown to anyone. */
export function declineOnStop(messages: readonly Message[], deny: (approvalId: string) => Promise<unknown>): void {
  for (const id of waitingApprovalIds(messages)) {
    decidedApprovals.add(id);
    Promise.resolve().then(() => deny(id)).catch(() => undefined);
  }
}
