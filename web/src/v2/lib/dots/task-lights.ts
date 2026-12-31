// Shared store of task lights for the next face's dots.
// Filled by whoever reads tasks from the server; read by NovieDots and by Sky when no tasks prop is given.
import { useSyncExternalStore } from 'react';
import type { TaskItem } from './engine';

export interface TaskLightsSnapshot {
  tasks: readonly TaskItem[];
  known: boolean;
  done: readonly string[];
}

const EMPTY: TaskLightsSnapshot = { tasks: [], known: false, done: [] };
let current: TaskLightsSnapshot = EMPTY;
const listeners = new Set<() => void>();

export function setTaskLights(tasks: readonly TaskItem[], known: boolean, done: readonly string[] = []): void {
  current = { tasks, known, done };
  for (const tell of listeners) tell();
}

export const getTaskLights = (): TaskLightsSnapshot => current;

const subscribe = (tell: () => void) => {
  listeners.add(tell);
  return () => { listeners.delete(tell); };
};

export const useTaskLights = (): TaskLightsSnapshot => useSyncExternalStore(subscribe, getTaskLights, () => EMPTY);
