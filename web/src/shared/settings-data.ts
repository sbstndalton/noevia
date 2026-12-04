import type { UsageSummary } from './types';
import type { Provider } from './types';
import type { AuthUser, PasskeyInfo, SessionInfo } from './api';

const record = (value: unknown): value is Record<string, unknown> => value !== null && typeof value === 'object';
const count = (value: unknown): value is number => typeof value === 'number' && Number.isFinite(value) && value >= 0;
const totals = (value: unknown) => record(value) && ['input', 'output', 'replies'].every(key => count(value[key]));

/** Treat an invalid successful response as a load failure, not empty real data. */
export function parseUsage(value: unknown): UsageSummary {
  if (!record(value) || !['allTime', 'last7', 'last30'].every(key => totals(value[key])) ||
      !['activeDays', 'currentStreak', 'longestStreak', 'retentionDays'].every(key => count(value[key])) ||
      typeof value.timeZone !== 'string' || !Array.isArray(value.days) || !Array.isArray(value.models) ||
      !value.days.every(day => record(day) && totals(day) && typeof day.day === 'string' && /^\d{4}-\d{2}-\d{2}$/.test(day.day) && Number.isFinite(Date.parse(day.day))) ||
      !value.models.every(model => record(model) && totals(model) && typeof model.name === 'string')) {
    throw new Error('The server returned an invalid usage response.');
  }
  if(value.costs!==undefined){
    const costs=value.costs;
    if(!record(costs)||typeof costs.currency!=='string'||!/^[A-Z]{3}$/.test(costs.currency)||typeof costs.configured!=='boolean'||
      !['allTime','last7','last30'].every(key=>{const row=costs[key];return record(row)&&(row.amount===null||count(row.amount))&&count(row.pricedSubtotal)&&count(row.pricedTokens)&&count(row.unattributedTokens)&&Array.isArray(row.unpricedModels)&&row.unpricedModels.every(name=>typeof name==='string');}))throw Error('The server returned invalid cost estimates.');
  }
  if(value.aggregate!==undefined&&(!record(value.aggregate)||!['accounts','unreadableAccounts','checkedAt'].every(key=>count((value.aggregate as Record<string,unknown>)[key]))))throw Error('The server returned invalid aggregate usage.');
  return value as unknown as UsageSummary;
}

export function parseUsers(value: unknown): { users: AuthUser[] } {
  if (!record(value) || !Array.isArray(value.users) || !value.users.every(user =>
    record(user) && ['id', 'username', 'displayName'].every(key => typeof user[key] === 'string') &&
    (user.role === 'admin' || user.role === 'member'))) {
    throw new Error('The server returned an invalid users response.');
  }
  return value as { users: AuthUser[] };
}

export function parseProfile(value: unknown): { user: AuthUser; passkeys: PasskeyInfo[]; sessions?: SessionInfo[] } {
  if (!record(value) || !record(value.user) || !Array.isArray(value.passkeys) ||
      !value.passkeys.every(k => record(k) && ['id', 'name', 'deviceType'].every(key => typeof k[key] === 'string')) ||
      (value.sessions !== undefined && (!Array.isArray(value.sessions) || !value.sessions.every(s => record(s) && typeof s.id === 'string' && count(s.lastSeenAt))))) {
    throw new Error('The server returned an invalid profile response.');
  }
  parseUsers({ users: [value.user] });
  return value as ReturnType<typeof parseProfile>;
}

export function parseProviders(value: unknown): { providers: Provider[] } {
  if (!record(value) || !Array.isArray(value.providers) || !value.providers.every(p =>
    record(p) && ['id', 'label'].every(key => typeof p[key] === 'string') &&
    (p.baseUrl === undefined || typeof p.baseUrl === 'string') &&
    (p.apiKeyMasked === undefined || p.apiKeyMasked === null || typeof p.apiKeyMasked === 'string'))) {
    throw new Error('The server returned an invalid connections response.');
  }
  return value as { providers: Provider[] };
}
