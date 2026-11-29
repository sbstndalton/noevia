import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import './tokens.css';
import './markdown.css';
import { AppShell } from './shell/AppShell';
import { SignIn } from './shell/SignIn';
import { SessionGate } from './data/session';
import { WorkspaceProvider } from './data/workspace';
import { ActiveTasksProvider } from './data/active-tasks';
import { UnfinishedProvider } from './lib/unfinished';
import { AgentsAvailabilityProvider } from './data/agents-availability';

// Noevia UI v2: a separate entry (ui-v2.html) served beside the legacy client. Phase 2 signs in
// with the same session as the legacy UI and reads and writes the same chats (see data/).
createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <SessionGate signIn={(p) => <SignIn {...p} />}>
      <UnfinishedProvider>
        <WorkspaceProvider>
          <ActiveTasksProvider>
            <AgentsAvailabilityProvider>
              <AppShell />
            </AgentsAvailabilityProvider>
          </ActiveTasksProvider>
        </WorkspaceProvider>
      </UnfinishedProvider>
    </SessionGate>
  </StrictMode>,
);
