import { createContext, useContext } from 'react';

/** True while Settings (page or dialog) covers the underlying surface, so NovieChat stops presence pings. */
export const SurfaceOccludedContext = createContext(false);

export function useSurfaceOccluded(): boolean {
  return useContext(SurfaceOccludedContext);
}
