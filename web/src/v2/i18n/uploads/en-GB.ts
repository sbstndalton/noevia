// UPLOADS strings, British English: the source of every other language and the fallback for a key one lacks.
export const EN_GB_UPLOADS = {
  "uploads.sending": "Sending",
  "uploads.busy": "Waiting for another file to finish",
  "uploads.received": "Received, now reading it",
  "uploads.queued": "Waiting to be read",
  "uploads.saved": "Saved",
  "uploads.working": "Working",
  "uploads.keptUnread": "Kept, but could not be read",
  "uploads.savedAs": "Saved as {savedAs}, because a file called {original} is already here",
  "uploads.willRead": "It will be read when the reading service is back",
  "uploads.addFailedTry": "This file could not be added. Try again.",
  "uploads.adding": "Adding files",
  "uploads.progress": "{name} progress",
  "uploads.tooBig": "{name} is {size}, over the {limit} limit for this kind of file.",
};
export type UploadsKey = keyof typeof EN_GB_UPLOADS;
