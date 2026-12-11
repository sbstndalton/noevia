// The "loop adapter" a model can advertise (Looped Depth): the server adds `loopAdapter` to a row of the models list it already sends
// (GET /api/models/installed), and a chat request asks for a depth with `loop_depth`. These two names are defined here and nowhere else.
//   row.loopAdapter = { available: boolean, maxDepth: number, defaultDepth: number }
//   request body    = { ..., loop_depth: 1 | 2 | 3 }   (1 = off)

export interface LoopAdapter { available: boolean; maxDepth: number; defaultDepth: number }

/** The chat request field that carries the chosen depth. */
export const LOOP_DEPTH_FIELD = "loop_depth";

const MAX_SUPPORTED_DEPTH = 6;

/** A model row's `loopAdapter` as the page uses it: only an exact `available: true` with a whole-number depth of 2 or more counts; anything else
 *  (absent, an older server, a malformed value) is null, so the page shows nothing for it. */
export function readLoopAdapter(raw: unknown): LoopAdapter | null {
  if (!raw || typeof raw !== "object") return null;
  const r = raw as Record<string, unknown>;
  if (r.available !== true) return null;
  const max = r.maxDepth;
  if (typeof max !== "number" || !Number.isInteger(max) || max < 2) return null;
  const def = r.defaultDepth;
  const defaultDepth = typeof def === "number" && Number.isInteger(def) && def >= 1 && def <= max ? def : 1;
  return { available: true, maxDepth: Math.min(max, MAX_SUPPORTED_DEPTH), defaultDepth };
}

/** The request field as the chat body carries it. Always built here, so the name is spelled once. */
export interface LoopDepthRequest { loop_depth?: number }

/** `{ loop_depth: n }` for a depth to send (1 = off, 2 or more = loop that many times); nothing when there is no depth to ask for. */
export function loopDepthRequest(depth: number | undefined): LoopDepthRequest {
  return typeof depth === "number" && Number.isInteger(depth) && depth >= 1 ? { loop_depth: depth } : {};
}
