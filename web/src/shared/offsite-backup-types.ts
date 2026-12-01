/** What the server says about Google Drive. Tokens never leave the server. */
export interface GoogleState {
  configured: boolean;
  state: 'not-configured' | 'disconnected' | 'pending' | 'connected' | 'error';
  message?: string;
  userCode?: string; verificationUrl?: string; expiresAt?: number;
  email?: string | null;
  copy?: { state: 'ok' | 'waiting' | 'refused' | 'failed' | 'stale' | 'unknown'; at: number | null; message: string; messageId?: string; messageParams?: Record<string, string | number> } | null;
}
