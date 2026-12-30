import { apiFetch } from '../../shared/api';
import { takeContinue } from '../../shared/continue-hold';
import { fetchContinueOrigin } from '../../shared/features/api';

// What #/continue does once somebody is signed in: read where to, ask for a ticket, post it there. One try, never a second by itself.

/** Every name this shares with the server, and both times. The address itself is never here: only the server says it, and only to the account it is for. */
export const CONTINUE = {
  ticket: '/api/continue/ticket',
  start: '/_door/start',
  exchange: '/_door/exchange',
  /** How long the browser keeps what belongs to `n`. */
  lifeMs: 5 * 60_000,
  /** No ticket is asked for in the last moments of it. */
  marginMs: 10_000,
  /** The longest "Opening…" waits for one answer, and for the browser to leave. */
  waitMs: 15_000,
};

/** `value` when it is a bare https origin, else ''. No path, no name or password, no port that is not written the usual way. */
export function continueOrigin(value: unknown): string {
  if (typeof value !== 'string') return '';
  try { const url = new URL(value); return url.protocol === 'https:' && url.origin === value ? value : ''; } catch { return ''; }
}
export const startAddress = (origin: string) => origin + CONTINUE.start;

/** `closed`: the server names no address. `unread`: the server did not say where to. `none`: nothing to go on with (no `n`, or it was used). */
export type Outcome = { kind: 'closed' } | { kind: 'unread' } | { kind: 'none' | 'late' | 'failed'; origin: string } | { kind: 'ticket'; origin: string; ticket: string };

function within<T>(work: Promise<T>): Promise<T> {
  let timer: ReturnType<typeof setTimeout>;
  return Promise.race([work, new Promise<never>((_, no) => { timer = setTimeout(() => no(new Error('no answer')), CONTINUE.waitMs); })]).finally(() => clearTimeout(timer));
}

export async function askTicket(): Promise<Outcome> {
  let origin: string;
  try { origin = continueOrigin(await within(fetchContinueOrigin())); } catch { return { kind: 'unread' }; }
  if (!origin) return { kind: 'closed' };
  const held = takeContinue();
  if (!held) return { kind: 'none', origin };
  if (Date.now() - held.since >= CONTINUE.lifeMs - CONTINUE.marginMs) return { kind: 'late', origin };
  try {
    const answer = await within(apiFetch(CONTINUE.ticket, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ nonce_hash: held.value }) })
      .then((r) => (r.status === 200 ? r.json() as Promise<{ ticket?: unknown } | null> : null)));
    const ticket = answer?.ticket;
    // The computer may have slept while the answer was on its way.
    if (Date.now() - held.since >= CONTINUE.lifeMs) return { kind: 'late', origin };
    return typeof ticket === 'string' && ticket ? { kind: 'ticket', origin, ticket } : { kind: 'failed', origin };
  } catch { return { kind: 'failed', origin }; }
}

/** Posts the ticket as a page of its own, so the ticket is in no address. `stuck` is called when the browser refuses, or is still here after a while.
 *  Returns what takes everything back. */
export function postTicket(doc: Document, origin: string, ticket: string, stuck: () => void): () => void {
  // Noevia sends no referrer to other addresses, and a browser then posts `Origin: null`, which the other side must refuse. For this one step it may name
  // Noevia's bare address.
  const policy = doc.createElement('meta');
  policy.name = 'referrer';
  policy.content = 'strict-origin';
  doc.head.append(policy);
  const form = doc.createElement('form');
  form.method = 'POST';
  form.action = origin + CONTINUE.exchange;
  form.enctype = 'application/x-www-form-urlencoded';
  form.hidden = true;
  const field = doc.createElement('input');
  field.type = 'hidden';
  field.name = 'ticket';
  field.value = ticket;
  form.append(field);
  doc.body.append(form);
  const refused = (e: Event) => { if (/^form-action/.test((e as SecurityPolicyViolationEvent).effectiveDirective ?? '')) stuck(); };
  doc.addEventListener('securitypolicyviolation', refused);
  const timer = setTimeout(stuck, CONTINUE.waitMs);
  form.submit();
  return () => {
    clearTimeout(timer);
    doc.removeEventListener('securitypolicyviolation', refused);
    form.remove();
    policy.remove();
  };
}
