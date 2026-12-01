import { useAgentsAvailable } from '../data/agents-availability';
import { useAreas } from '../data/areas';
import { useSession } from '../data/session';
import { useShowUnfinished } from '../lib/unfinished';
import type { NavFacts } from '../lib/unfinished-model';

/** What the rail, the mobile tabs and the route fallback need to decide which surfaces to offer. */
export function useNavFacts(): NavFacts {
  const unfinished = useShowUnfinished();
  const agentsAvailable = useAgentsAvailable();
  const areas = useAreas();
  const { user } = useSession();
  return { unfinished, agentsAvailable, isAdmin: user.role === 'admin', diaryEnabled: user.diaryEnabled !== false, spacesAvailable: areas.spaces, assistantsAvailable: areas.assistants };
}
