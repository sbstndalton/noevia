import { drafterTargetOf, helperKindOf } from '../../shared/model-kind';
import type { Machine, MachinesView } from '../../shared/machines-api';
import type { ProviderDriver, ProviderStatusEntry, ProviderStatusModel } from '../../shared/providers-api';
import type { Provider } from '../../shared/types';
import type { Translate, V2Key } from '../i18n';
import { engineHostName, machineDisplayName, machineRoleKind, mergeDuplicateMachines } from './machines-view';

export type ProviderStatusKind =
  | 'checking'
  | 'unknown'
  | 'disabled'
  | 'not-found'
  | 'not-authenticated'
  | 'not-approved'
  | 'invalid-url'
  | 'needs-attention'
  | 'unavailable'
  | 'authenticated'
  | 'available';

export interface ProviderStatusSummary {
  kind: ProviderStatusKind;
  /** Coloured dot is shown ONLY for warning or error states. */
  dot: 'warning' | 'error' | null;
  headlineKey: V2Key;
  detailKey: V2Key | null;
  detailText: string | null;
}

const NOT_FOUND_RE = /\bnot found\b|enoent|unreachable|econnrefused|\b404\b/i;
const NOT_AUTH_RE = /\b401\b|\b403\b|unauthenticated|unauthorized|invalid.*key|api key/i;
const CLOUD_DRIVERS = new Set(['chatgpt', 'anthropic', 'openai', 'gemini', 'openrouter']);

/** True for a cloud driver id (the drivers a `cloud` device pin requires, plan 2026-12-03 §1.5). */
export function isCloudDriverId(id: string | undefined | null): boolean {
  return !!id && CLOUD_DRIVERS.has(id);
}

/**
 * Derive provider status headline & dot using T3 Code's precedence:
 * Checking -> Disabled -> Not found -> Not authenticated -> Needs attention -> Unavailable -> Authenticated -> Available.
 * Coloured dot is emitted only for warning/error states.
 */
export function getProviderStatusSummary(
  provider: Provider,
  status: ProviderStatusEntry | undefined,
  checking: boolean,
  statusUnavailable = false,
): ProviderStatusSummary {
  if (!status && checking) {
    return {
      kind: 'checking',
      dot: null,
      headlineKey: 'ai.providers.status.checking',
      detailKey: 'ai.providers.status.checkingDetail',
      detailText: null,
    };
  }
  if (!status && statusUnavailable) {
    return {
      kind: 'unknown',
      dot: null,
      headlineKey: 'ai.providers.status.unknown',
      detailKey: 'ai.providers.status.unknownDetail',
      detailText: null,
    };
  }
  const errText = status?.error?.trim() || null;
  if (status?.status === 'disabled' || status?.reason === 'disabled') {
    return {
      kind: 'disabled',
      dot: null,
      headlineKey: 'ai.providers.status.disabled',
      detailKey: 'ai.providers.status.disabledDetail',
      detailText: errText,
    };
  }
  if (status && status.status !== 'ready' && status.reason) {
    const dot: 'warning' | 'error' = status.status === 'warning' ? 'warning' : 'error';
    switch (status.reason) {
      case 'not_found':
        return {
          kind: 'not-found',
          dot,
          headlineKey: 'ai.providers.status.notFound',
          detailKey: 'ai.providers.status.notFoundDetail',
          detailText: errText,
        };
      case 'unauthenticated':
        return {
          kind: 'not-authenticated',
          dot,
          headlineKey: 'ai.providers.status.notAuthenticated',
          detailKey: 'ai.providers.status.notAuthenticatedDetail',
          detailText: errText,
        };
      case 'not_approved':
        return {
          kind: 'not-approved',
          dot,
          headlineKey: 'ai.providers.status.notApproved',
          detailKey: 'ai.providers.status.notApprovedDetail',
          detailText: errText,
        };
      case 'invalid_url':
        return {
          kind: 'invalid-url',
          dot,
          headlineKey: 'ai.providers.status.invalidUrl',
          detailKey: 'ai.providers.status.invalidUrlDetail',
          detailText: errText,
        };
      case 'unavailable':
      default:
        return {
          kind: 'unavailable',
          dot,
          headlineKey: 'ai.providers.status.unavailable',
          detailKey: 'ai.providers.status.unavailableDetail',
          detailText: errText,
        };
    }
  }
  // Regex fallback only when `reason` is absent (older server).
  if (status?.status === 'error' && errText && NOT_FOUND_RE.test(errText)) {
    return {
      kind: 'not-found',
      dot: 'error',
      headlineKey: 'ai.providers.status.notFound',
      detailKey: null,
      detailText: errText,
    };
  }
  if (
    ((status?.status === 'error' || status?.status === 'warning') && errText && NOT_AUTH_RE.test(errText))
    || (provider.kind === 'chatgpt-oauth' && (provider.connection === 'reconnect' || provider.connection === 'disconnected') && status?.status !== 'ready')
  ) {
    return {
      kind: 'not-authenticated',
      dot: status?.status === 'warning' ? 'warning' : 'error',
      headlineKey: 'ai.providers.status.notAuthenticated',
      detailKey: null,
      detailText: errText,
    };
  }
  if (status?.status === 'warning') {
    return {
      kind: 'needs-attention',
      dot: 'warning',
      headlineKey: 'ai.providers.status.needsAttention',
      detailKey: 'ai.providers.status.needsAttentionDetail',
      detailText: errText,
    };
  }
  if (!status || status.status === 'error') {
    return {
      kind: 'unavailable',
      dot: 'error',
      headlineKey: 'ai.providers.status.unavailable',
      detailKey: 'ai.providers.status.unavailableDetail',
      detailText: errText,
    };
  }
  if (
    provider.kind === 'chatgpt-oauth'
    || provider.connection === 'connected'
    || Boolean(provider.apiKeyMasked)
  ) {
    return {
      kind: 'authenticated',
      dot: null,
      headlineKey: 'ai.providers.status.authenticated',
      detailKey: null,
      detailText: null,
    };
  }
  return {
    kind: 'available',
    dot: null,
    headlineKey: 'ai.providers.status.available',
    detailKey: null,
    detailText: null,
  };
}

export function formatProviderVersion(version?: string | null): string | null {
  const v = typeof version === 'string' ? version.trim() : '';
  if (!v) return null;
  return /^\d+\.\d+/.test(v) ? `v${v}` : v;
}

export function formatCheckedRelative(checkedAt: number | null, now: number, t: Translate): string {
  if (checkedAt === null || !Number.isFinite(checkedAt) || checkedAt <= 0) {
    return t('ai.providers.checkedUnavailable');
  }
  const diffSec = Math.max(0, Math.floor((now - checkedAt) / 1000));
  if (diffSec < 60) return t('ai.providers.checkedJustNow');
  const rtf = new Intl.RelativeTimeFormat(t.locale || 'en-GB', { numeric: 'always' });
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return t('ai.providers.checkedRelative', { time: rtf.format(-diffMin, 'minute') });
  const diffHr = Math.floor(diffMin / 60);
  if (diffHr < 24) return t('ai.providers.checkedRelative', { time: rtf.format(-diffHr, 'hour') });
  const diffDays = Math.floor(diffHr / 24);
  return t('ai.providers.checkedRelative', { time: rtf.format(-diffDays, 'day') });
}

export function inferDriverId(provider: Provider): string {
  if (provider.driver && provider.driver.trim()) return provider.driver.trim();
  if (provider.kind === 'chatgpt-oauth') return 'chatgpt';
  if (provider.isDefault) return 'noevia-engine';
  return 'openai-compatible';
}

export function resolveDriverMeta(
  provider: Provider,
  drivers: readonly ProviderDriver[],
): { id: string; label: string; icon: string } {
  const id = inferDriverId(provider);
  const matched = drivers.find((d) => d.id === id);
  return {
    id,
    label: matched?.label ?? id,
    icon: matched?.icon ?? 'plug',
  };
}

export function resolveScopeHosts(machines: MachinesView | null): {
  webHost: string | null;
  engineHost: string | null;
} {
  if (!machines || machines.machines.length === 0) {
    return { webHost: null, engineHost: null };
  }
  const merged = mergeDuplicateMachines(machines);
  const server = merged.machines.find((m) => machineRoleKind(m) === 'server');
  const webHost = server ? machineDisplayName(server, merged.services, '') || null : null;
  const engineHost = engineHostName(machines);
  return { webHost, engineHost };
}

export function resolveProviderMachineName(
  provider: Provider,
  driverId: string,
  machines: MachinesView | null,
): string | null {
  const { webHost, engineHost } = resolveScopeHosts(machines);
  const rawId = typeof provider.machineId === 'string' ? provider.machineId.trim() : '';
  if (machines && rawId) {
    const merged = mergeDuplicateMachines(machines);
    const resolvedId = merged.idMap[rawId] ?? rawId;
    const found = merged.machines.find((m) => m.id === resolvedId);
    if (found) {
      const name = machineDisplayName(found, merged.services, '');
      if (name) return name;
    }
    if (rawId === 'web' && webHost) return webHost;
    if (rawId === 'engine' && engineHost) return engineHost;
    if (rawId !== 'web' && rawId !== 'engine' && rawId !== 'local') return rawId;
  }
  if (CLOUD_DRIVERS.has(driverId) || provider.external) return webHost;
  if (driverId === 'noevia-engine' || provider.isDefault) return engineHost;
  return rawId || null;
}

export function modelKindBadgeText(model: ProviderStatusModel, t: Translate): string {
  const rawKind = (model.kind || '').toLowerCase();
  if (rawKind === 'chat') return t('ai.providers.modelKindChat');
  if (rawKind === 'vision') return t('ai.providers.modelKindVision');
  switch (helperKindOf({ name: model.id, kind: model.kind })) {
    case 'drafter': {
      const target = drafterTargetOf({ name: model.id });
      return target ? t('engine.helper.speedsUp', { target }) : t('engine.helper.drafter');
    }
    case 'embedding': return t('engine.helper.embedding');
    case 'reranker': return t('engine.helper.reranker');
    case 'decision':
    case 'system': return t('engine.helper.decision');
    case 'projector': return t('engine.helper.projector');
    case 'control': return t('engine.helper.control');
    default: return t('engine.helper.generic');
  }
}

/** True for the env-configured default engine row, which cannot be disabled via PUT /api/providers/{id}. */
export function isDefaultEnvProvider(provider: Provider): boolean {
  return Boolean(provider.isDefault) || (provider.id === 'default' && inferDriverId(provider) === 'noevia-engine');
}

/** True when the provider row is managed by an external sign-in (e.g. ChatGPT OAuth) and cannot be edited or toggled via PUT /api/providers/{id}. */
export function isExternalManagedProvider(provider: Provider): boolean {
  return provider.kind === 'chatgpt-oauth' || Boolean(provider.external) || provider.id === 'chatgpt-oauth';
}

export function isProviderEnabled(provider: Provider, status?: ProviderStatusEntry): boolean {
  if (typeof provider.enabled === 'boolean') return provider.enabled;
  return status?.status !== 'disabled';
}

export function formatDiscoveredAddress(address: string, port: number): string {
  const trimmed = address.trim().replace(/\/+$/, '');
  const withScheme = /^https?:\/\//i.test(trimmed) ? trimmed : `http://${trimmed}`;
  try {
    const parsed = new URL(withScheme);
    return `${parsed.protocol}//${parsed.hostname}:${port}`;
  } catch {
    return `${withScheme}:${port}`;
  }
}

export function buildDiscoveredBaseUrl(address: string, port: number): string {
  return `${formatDiscoveredAddress(address, port)}/v1`;
}

export function buildMachineBaseUrl(machine: Machine, port: number): string {
  const raw = (machine.address || machine.host || '').trim();
  if (!raw) return '';
  return buildDiscoveredBaseUrl(raw, port);
}
