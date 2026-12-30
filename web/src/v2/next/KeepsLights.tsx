import { novieTabOf } from '../data/novie-tab';
import { useFillTaskLights } from './tasks/lights';

/** Keeps the lights of her tasks (lib/dots/task-lights.ts) for every page of the next front end, whichever he is at. It draws nothing and opens nothing: her tasks are known here once one of
 *  her pages has been open in this tab, and until then there are no lights. */
export function KeepsLights({ userId }: { userId: string }) {
  useFillTaskLights(novieTabOf(userId).tasks);
  return null;
}
