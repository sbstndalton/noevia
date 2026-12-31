// Framework-free store of task lights for the dots engine.
// Subscribers (React or non-React) observe changes via subscribeTaskLights / getTaskLights.
import type { TaskItem } from './dots/engine';

export interface TaskLightsSnapshot {
  tasks: readonly TaskItem[];
  known: boolean;
  done: readonly string[];
}

export const EMPTY_TASK_LIGHTS: TaskLightsSnapshot = { tasks: [], known: false, done: [] };

let current: TaskLightsSnapshot = EMPTY_TASK_LIGHTS;
const listeners = new Set<() => void>();

export function setTaskLights(tasks: readonly TaskItem[], known: boolean, done: readonly string[] = []): void {
  current = { tasks, known, done };
  for (const tell of listeners) tell();
}

export const getTaskLights = (): TaskLightsSnapshot => current;

export function subscribeTaskLights(tell: () => void): () => void {
  listeners.add(tell);
  return () => { listeners.delete(tell); };
}

export function resetTaskLights(): void {
  current = EMPTY_TASK_LIGHTS;
  for (const tell of listeners) tell();
}
