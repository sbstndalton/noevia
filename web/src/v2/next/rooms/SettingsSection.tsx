// Reusable headless Settings section wrapper for the /next place side bar (SIDE.md, point 2).
// Renders only the active Settings section at `#/settings/<slug>` without Settings' own sidebar or phone group list.
import type { ComponentProps } from 'react';
import { SettingsPage } from '../../shell/SettingsPage';

export type NextSettingsSectionProps = Omit<ComponentProps<typeof SettingsPage>, 'headless' | 'modal'>;

export function NextSettingsSection(props: NextSettingsSectionProps) {
  return <SettingsPage {...props} headless modal={false} />;
}
