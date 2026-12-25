// What the app needs before it can be used, asked for together. One after the other (the session, the app's code, the settings, the switches) each waits a
// whole trip to the server; on a phone's network that was most of the time until the first page could be used.
// Nothing here decides or shows anything: the app asks again in the same words and gets the answer that is already on its way.
import { PREFERENCES_OWNER_KEY, loadPreferences } from '../../shared/user-preferences';
import { fetchFeatureFlags } from '../../shared/features/api';
import { safeLocal } from '../../shared/safe-storage';

// What does not come is asked for again by the screen that needs it, which also says so.
const quiet = (p: Promise<unknown>): void => { p.catch(() => undefined); };

/** Somebody was signed in here when the page was last open: the app's code comes along with the session check. For anybody else the sign-in page fetches nothing of it. */
export function fetchAppAhead(): void {
  if (safeLocal.get(PREFERENCES_OWNER_KEY)) quiet(import('../shell/SignedIn'));
}

/** The session is this account's. Called after the device's own copies were claimed for it, so nothing is kept under another name. */
export function fetchForAccount(): void {
  quiet(loadPreferences());
  quiet(fetchFeatureFlags());
}
