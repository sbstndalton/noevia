import { StrictMode } from 'react';
import { ErrorBoundary } from './shell/ErrorBoundary';
import { createRoot } from 'react-dom/client';
import './fonts.css';
import './tokens.css';
import './markdown.css';
import { SignIn } from './shell/SignIn';
import { StartupMark } from './shell/StartupMark';
import { SessionGate } from './data/session';
import { Later, lazyNamed } from './shell/lazy';
import { entryAction, setEntryNotice } from './lib/entry-routes';
import { takeDeviceCodeOffAddress } from './lib/device-route';
import { openContinue, watchContinue } from './lib/continue-route';
import { MAIL_RETURN_EVENT, parseMailReturn, takeMailReturn } from './lib/mail-return';
import { checkStaleShell } from '../shared/stale-shell-guard';
import { startLogo } from './lib/logo-style';
import { startGlass } from './shell/glass';
import { startLanguage } from './i18n';
import { isNext } from './front';
import { fetchAppAhead, fetchForAccount } from './data/first-load';
import { isDiaryVaultOriginContext } from './data/diary-handover';

// The sign-in page is all that is fetched up front. The signed-in app, the first-run and passkey steps and the /device page are each their own chunk,
// fetched only when that screen is the one shown.
const SignedInApp = lazyNamed(() => import('./shell/SignedIn'), 'SignedInApp');
const SetupWizard = lazyNamed(() => import('./shell/SetupWizard'), 'SetupWizard');
const PasskeyOffer = lazyNamed(() => import('./shell/SetupWizard'), 'PasskeyOffer');
const ContinuePage = lazyNamed(() => import('./shell/ContinuePage'), 'ContinuePage');
const DeviceApprovalPage = lazyNamed(() => import('./shell/DeviceApprovalPage'), 'DeviceApprovalPage');
const DiaryVaultShell = lazyNamed(() => import('./shell/DiaryVaultShell'), 'DiaryVaultShell');

const diaryVaultOrigin = isDiaryVaultOriginContext(window.location, document.cookie);
let continuePage = false;
if (!diaryVaultOrigin) {
// Back from Google (Settings, Mail): the result leaves the address before anything below reads or keeps it, and before the app's own listeners do.
takeMailReturn(window);
window.addEventListener('hashchange', () => { if (parseMailReturn(window.location.hash)) { takeMailReturn(window); window.dispatchEvent(new Event(MAIL_RETURN_EVENT)); } });
// #/continue passes a signed-in person on. What its address carries comes off first, before the lines below read the address.
// After the mail result, here and when the address changes: the two never match the same address, but this one loads the page anew, and by then the result has to be off it.
continuePage = openContinue(window);
watchContinue(window, continuePage);
}
// An address classic used (a chat, a project, a Settings page, an invitation) lands on the matching v2 screen. It is rewritten before anything renders, so a
// signed-out visitor signs in and then lands where the link pointed. Only ?invite= and ?recovery= survive. See lib/entry-routes.ts for the whole table.
let entry: ReturnType<typeof entryAction> = { kind: 'keep' };
if (!diaryVaultOrigin) {
entry = entryAction({ pathname: window.location.pathname, search: window.location.search, hash: window.location.hash }, { next: isNext() });
}
if (entry.kind === 'replace') {
  try { window.history.replaceState(null, '', entry.url); } catch { /* an address that cannot be rewritten still opens this page */ }
  if (entry.notice) setEntryNotice(entry.notice);
}
// The address the page was opened with, before the session code takes a one-time ?invite= or ?recovery= off it: a reload for a newer build comes back to it.
const openedWith = window.location.href;
// A phone's home-screen app, or a tab left open over a deploy, reloads once when it runs an older build than the server serves (#311).
// Not at #/continue: what it holds would be lost, and the page is left at once anyway.
if (!diaryVaultOrigin && !continuePage) void checkStaleShell({ href: openedWith });
// The chosen logo in the page's colours, before anything is drawn. public/v2-boot.js has set the page's colours and the icons' folder already.
startLogo();
startGlass();
// The interface language (saved choice, browser, English): its translations start arriving now, and <html lang> follows it.
startLanguage();

// /device is where a signed-in person approves a native app's sign-in (A6). It replaces the app, still behind the sign-in. The code is read once, here.
const devicePage = entry.kind === 'device';
const deviceCode = entry.kind === 'device' ? takeDeviceCodeOffAddress(window, entry.code) : '';
// After the first picture, so that it does not wait for the app's code.
let ownPage = devicePage || continuePage;
if (!diaryVaultOrigin) {
const ownPage = devicePage || continuePage;
if (!ownPage) requestAnimationFrame(() => window.setTimeout(fetchAppAhead));
}
ownPage = devicePage || continuePage;

// Noevia UI v2: a separate entry (ui-v2.html) served beside the legacy client. Phase 2 signs in
// with the same session as the legacy UI and reads and writes the same chats (see data/).
createRoot(document.getElementById('root')!).render(
  diaryVaultOrigin ? (
    <StrictMode>
      <ErrorBoundary>
        <Later fallback={<StartupMark />}><DiaryVaultShell /></Later>
      </ErrorBoundary>
    </StrictMode>
  ) : (
    <StrictMode>
      <ErrorBoundary>
      <SessionGate onSignedIn={ownPage ? undefined : fetchForAccount} signIn={(p) => <SignIn {...p} toContinue={continuePage} />} guided={(p) => (p.mode === 'passkey' && p.user
        ? <Later><PasskeyOffer user={p.user} onFinished={p.onFinished} /></Later>
        : p.mode !== 'passkey' && <Later><SetupWizard key={p.user?.id ?? 'first-run'} {...p} mode={p.mode} initialUser={p.user} /></Later>)}>
        <Later fallback={continuePage ? <StartupMark /> : undefined}>{continuePage ? <ContinuePage /> : devicePage ? <DeviceApprovalPage initialCode={deviceCode} /> : <SignedInApp />}</Later>
      </SessionGate>
      </ErrorBoundary>
    </StrictMode>
  ),
);
