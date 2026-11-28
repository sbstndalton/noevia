import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import './tokens.css';
import { AppShell } from './shell/AppShell';

// Noevia UI v2 (Phase 1): a separate entry (ui-v2.html) so the legacy client keeps running
// untouched while the new shell is reviewed. Static preview data only; no API calls.
createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <AppShell />
  </StrictMode>,
);
