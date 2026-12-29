// Where the navigation learns of her tasks. Until data/novie-tasks.ts is there it says that there are none, so nothing anywhere leads to them.
/** Whether her door has tasks at all. */
export const useTasksOn = (): boolean => false;
/** How many wait for his answer. Null: not known, so no number is shown. */
export const useTaskCount = (): number | null => null;
