// The one value a visit to #/continue brings along (v2/lib/continue-route.ts takes it off the address). It lives in this page's memory and nowhere else: a reload,
// another tab and the browser's storage never have it. Signing out and a session that ends drop it (account-device-state.ts).
let held: { value: string; since: number } | null = null;

export function holdContinue(value: string, now = Date.now()): void { held = value ? { value, since: now } : null; }
/** Read once: whoever takes it is the only one to have it. */
export function takeContinue(): { value: string; since: number } | null { const was = held; held = null; return was; }
export function dropContinue(): void { held = null; }
