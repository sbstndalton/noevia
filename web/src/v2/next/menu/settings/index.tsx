// Settings in the next front end: today's SettingsPage whole, with quick rows for Models, What opens her, and Sign out (asked first via SignOutAsk).
import { useState } from 'react';
import { useSession } from '../../../data/session';
import { useT } from '../../../i18n';
import '../../../i18n/nextMenu';
import type { useLayout } from '../../../shell/layout';
import type { useMods } from '../../../shell/mods';
import { SettingsPage } from '../../../shell/SettingsPage';
import { SignOutAsk } from '../../../shell/SignOutAsk';
import type { useTheme } from '../../../shell/theme';

export function NextSettingsPage({
  themeState,
  layoutState,
  modsState,
  onResetUi,
  onOpenModels,
  onOpenKeys,
  onSignOut,
  modal = false,
}: {
  themeState: ReturnType<typeof useTheme>;
  layoutState: ReturnType<typeof useLayout>;
  modsState?: ReturnType<typeof useMods>;
  onResetUi: () => void;
  onOpenModels?: () => void;
  onOpenKeys?: () => void;
  onSignOut?: () => void | Promise<void>;
  modal?: boolean;
}) {
  const t = useT();
  const session = useSession();
  const [askingSignOut, setAskingSignOut] = useState(false);

  const signOut = () => {
    if (onSignOut) { void onSignOut(); return; }
    void session.signOut();
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col" data-nx-menu-page="settings">
      <div className="flex min-h-0 flex-1 flex-col">
        <SettingsPage themeState={themeState} layoutState={layoutState} modsState={modsState} onResetUi={onResetUi} modal={modal} />
      </div>

      <div className="nx-page">
        <div className="nx-group" data-nx-settings-links="">
          {onOpenModels
            ? (
              <button type="button" className="nx-row" onClick={onOpenModels}>
                <span className="nx-mark" aria-hidden="true" />
                <span className="nx-row-title">{t('nextMenu.settings.models')}</span>
              </button>
            )
            : (
              <a className="nx-row" href="#/engine">
                <span className="nx-mark" aria-hidden="true" />
                <span className="nx-row-title">{t('nextMenu.settings.models')}</span>
              </a>
            )}
          {onOpenKeys && (
            <button type="button" className="nx-row" onClick={onOpenKeys}>
              <span className="nx-mark" aria-hidden="true" />
              <span className="nx-row-title">{t('nextMenu.settings.opensHer')}</span>
            </button>
          )}
          <button type="button" className="nx-row" data-nx-sign-out="" onClick={() => setAskingSignOut(true)}>
            <span className="nx-mark" aria-hidden="true" />
            <span className="nx-row-title">{t('nextMenu.settings.signOut')}</span>
          </button>
        </div>
      </div>

      {askingSignOut && (
        <SignOutAsk
          userId={session.user.id}
          onAnswer={(go) => {
            setAskingSignOut(false);
            if (go) signOut();
          }}
        />
      )}
    </div>
  );
}
