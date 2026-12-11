// How often the engine readings are asked for. Its own module so the AI page's engine Status block polls at the same pace as Engine > Live without loading
// the Live section's chunk (it stays lazy: tests/client/v2-engine-live-lazy.test.cjs).

/** How often each reading is asked for while the section is open and the tab is visible (a hidden tab asks nothing). */
export interface LiveIntervals { stats: number; machines: number; slow: number; /** The device readings (10 s unless a test says otherwise). */ devices?: number; /** The model placement behind the layer strip (10 s unless a test says otherwise). */ placement?: number; /** How often the "updated n s ago" words move on (5 s unless a test says otherwise). */ age?: number }
export const LIVE_INTERVALS: LiveIntervals = { stats: 2000, machines: 15_000, slow: 60_000, devices: 10_000, placement: 10_000, age: 5000 };
