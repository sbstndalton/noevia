import { useSyncExternalStore } from 'react';
import { usePhonePreview } from './layout-mode';

// One responsive system (§6 rule 5): the same breakpoints as Tailwind's md (768) and lg (1024).
const MOBILE = '(max-width: 767px)';
const TABLET = '(min-width: 768px) and (max-width: 1023px)';

function useMedia(query: string): boolean {
  return useSyncExternalStore(
    (onChange) => {
      const mql = window.matchMedia(query);
      mql.addEventListener('change', onChange);
      return () => mql.removeEventListener('change', onChange);
    },
    () => window.matchMedia(query).matches,
    () => false,
  );
}

// A computer showing the phone layout (Settings > Appearance > Screen layout) counts as a phone, whatever its window width.
export const useIsMobile = () => { const preview = usePhonePreview(); return useMedia(MOBILE) || preview; };
export const useIsTablet = () => { const preview = usePhonePreview(); return useMedia(TABLET) && !preview; };
