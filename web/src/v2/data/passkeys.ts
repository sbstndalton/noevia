import { fetchSession, passkeyLoginOptions, passkeyLoginVerify, passkeyRegistrationOptions, passkeyRegistrationVerify, type AuthUser } from '../../shared/api';
import { passkeyErrorMessage, type PasskeyPurpose, type PasskeyStep } from '../lib/get-in-model';

// The two passkey ceremonies, on the same endpoints classic uses. Every failure leaves here as an Error whose message
// is already plain words; callers show `.message` as it is. The browser library loads on first use, as in classic.

/** Everything a ceremony talks to, so a test can run it without a browser or a server. */
export interface PasskeyDeps {
  loginOptions: (username: string) => Promise<{ options: unknown; challengeToken: string }>;
  loginVerify: (challengeToken: string, response: unknown) => Promise<unknown>;
  registerOptions: () => Promise<{ options: unknown; challengeToken: string }>;
  registerVerify: (challengeToken: string, response: unknown, name: string) => Promise<unknown>;
  fetchSession: () => Promise<{ user: AuthUser }>;
  startAuthentication: (options: unknown) => Promise<unknown>;
  startRegistration: (options: unknown) => Promise<unknown>;
}

const browserLibrary = () => import('@simplewebauthn/browser');

export const realPasskeyDeps: PasskeyDeps = {
  loginOptions: passkeyLoginOptions,
  loginVerify: passkeyLoginVerify,
  registerOptions: passkeyRegistrationOptions,
  registerVerify: passkeyRegistrationVerify,
  fetchSession,
  startAuthentication: async (options) => (await browserLibrary()).startAuthentication({ optionsJSON: options as never }),
  startRegistration: async (options) => (await browserLibrary()).startRegistration({ optionsJSON: options as never }),
};

async function at<T>(step: PasskeyStep, purpose: PasskeyPurpose, run: () => Promise<T>): Promise<T> {
  try { return await run(); } catch (e) { throw new Error(passkeyErrorMessage(e, step, purpose)); }
}

/** Sign in with a passkey for `username`. Returns the signed-in account. */
export async function signInWithPasskey(username: string, deps: PasskeyDeps = realPasskeyDeps): Promise<AuthUser> {
  const challenge = await at('options', 'sign-in', () => deps.loginOptions(username));
  const response = await at('prompt', 'sign-in', () => deps.startAuthentication(challenge.options));
  await at('verify', 'sign-in', () => deps.loginVerify(challenge.challengeToken, response));
  const session = await at('verify', 'sign-in', () => deps.fetchSession());
  return session.user;
}

/** Add a passkey to the signed-in account under `name`. */
export async function addPasskey(name: string, deps: PasskeyDeps = realPasskeyDeps): Promise<void> {
  const challenge = await at('options', 'add', () => deps.registerOptions());
  const response = await at('prompt', 'add', () => deps.startRegistration(challenge.options));
  await at('register', 'add', () => deps.registerVerify(challenge.challengeToken, response, name));
}
