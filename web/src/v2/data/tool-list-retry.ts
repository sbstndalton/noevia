/** How many times the tool list is re-read while the server answers 503 "being prepared" with Retry-After. */
export const TOOL_LIST_MAX_RETRIES = 5;

/** The wait before the next read, given the retries made so far; null once the cap is reached (show the error instead). */
export function toolListRetryDelay(retriesSoFar: number, retryAfterMs: number): number | null {
  if (retriesSoFar >= TOOL_LIST_MAX_RETRIES) return null;
  return Math.max(1000, retryAfterMs);
}
