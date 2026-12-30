// What was drawn since the page opened, for "Count the dots" in Settings. It stands apart from the engine, so that Settings can read it without loading that.
export interface Counted { frames: number; min: number; max: number; outside: number; faintest: number; now: number; inRows: number }
export const fresh = (): Counted => ({ frames: 0, min: Infinity, max: 0, outside: 0, faintest: 1, now: 0, inRows: 0 });
export const counted: Counted = fresh();
