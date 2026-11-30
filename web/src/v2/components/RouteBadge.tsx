import type { RouteTarget } from '../../shared/types';
import { REASON_KEY } from '../../shared/route-target';
import '../i18n/chat';
import { useT } from '../i18n';

/** B2 / #778: where a reply was served (on this device or in the cloud) and why, as one small word with the reason in its label.
 *  The reason code the server sends for an unavailable privacy check is kept in a data attribute for support, never shown (#1537). */
export function RouteBadge({ target }: { target: RouteTarget }) {
  const t = useT();
  const route = target.route === 'cloud' ? t('chat.routing.cloud') : t('chat.routing.local');
  const detail = target.reason === 'check-unavailable' && target.detail && /^[a-z][a-z0-9-]{0,39}$/.test(target.detail) ? target.detail : undefined;
  const label = target.reason === 'check-unavailable' ? t(REASON_KEY[target.reason]) : t('chat.routing.badgeLabel', { route, reason: t(REASON_KEY[target.reason]) });
  return (
    <small data-testid="route-badge" data-route={target.route} data-reason={target.reason} data-detail={detail} title={label} aria-label={label}
      className="w-fit rounded-full border border-border px-2 py-0.5 text-xs text-fg-muted">{route}</small>
  );
}
