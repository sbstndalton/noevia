// ENGINE strings in American English: only the words that are spelled differently. Everything else comes from en-GB.
import type { EngineKey } from './en-GB';
export const EN_US_ENGINE: Partial<Record<EngineKey, string>> = {
  "engine.job.cancelled": "Canceled",
  "engine.dl.cancelling": "Canceling…",
};
