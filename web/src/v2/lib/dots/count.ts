// What was drawn since the page opened, for "Count the dots" in Settings. It stands apart from the engine, so that Settings can read it without loading that.
/** `min` and `max`: dots of the picture in one drawing. `extra`: the one of her question, in the newest drawing. */
export interface Counted { frames: number; min: number; max: number; extra: number; outside: number; faintest: number }
export const fresh = (): Counted => ({ frames: 0, min: Infinity, max: 0, extra: 0, outside: 0, faintest: 1 });
export const counted: Counted = fresh();
