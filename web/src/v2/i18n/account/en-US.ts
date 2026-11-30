// ACCOUNT strings in American English: only the words that are spelled differently. Everything else comes from en-GB.
import type { AccountKey } from './en-GB';
export const EN_US_ACCOUNT: Partial<Record<AccountKey, string>> = {
  "account.admin.experimentsHint": "Try different behavior for everyone on this server. Each one says what it changes. Switch it off to go back to how Noevia normally works.",
  "account.backups.driveCancelled": "Google Drive sign-in canceled.",
};
