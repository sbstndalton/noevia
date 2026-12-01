import { useFeatureFlagState } from '../../shared/features/useFeatureFlags';
import type { FeatureName } from '../../shared/features/api';

/** A server feature switch (GET /api/features, shared with classic and cached once for every reader). `on` is true only once the server
 *  has answered and says yes: until then, and when the read fails, the feature is off and sends no request of its own. */
export function useFeature(name: FeatureName): { on: boolean; known: boolean } {
  const { flags, settled } = useFeatureFlagState();
  return { on: settled && flags[name] === true, known: settled };
}
