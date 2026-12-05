// PROJECTS strings in American English: only the words that are spelled differently. Everything else comes from en-GB.
import type { ProjectsKey } from './en-GB';
export const EN_US_PROJECTS: Partial<Record<ProjectsKey, string>> = {
  "projects.task.status.cancelled": "Canceled",
  "projects.task.cancelFailed": "The task could not be canceled. Try again.",
};
