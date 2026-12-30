import { useEffect, useSyncExternalStore } from 'react';
import { endPhoneNoticeSwitchedOff } from '../../shared/phone-notice-browser';
import {
  NOTICE_KIND_NOVIE_WROTE,
  isOurWorkerMessage,
  phoneNoticeController,
  type NoticeDevice,
} from '../../shared/phone-notice';
import { Button } from '../components/ui/button';
import { Switch } from '../components/ui/switch';
import { useFeature } from '../data/features';
import { useT } from '../i18n';
import { formatDateTime, formatDay } from '../i18n/format';
import '../i18n/settings';
import { Row, Section } from './settings-ui';

function formatSince(value: string | null | undefined, locale: string): string | null {
  if (!value) return null;
  const parsed = new Date(value);
  if (Number.isNaN(parsed.getTime())) return null;
  return formatDateTime(parsed, locale);
}

function formatAdded(value: string, locale: string): string {
  const parsed = new Date(value);
  if (Number.isNaN(parsed.getTime())) return value;
  return formatDay(parsed, locale);
}

const subscribe = (fn: () => void) => phoneNoticeController.subscribe(fn);
const getSnapshot = () => phoneNoticeController.getSnapshot();

/** Whether this server has notices, by its own features. Without that nothing is asked; only what an earlier time has left in this browser goes. */
function useNotices(): boolean {
  const { on, known, failed } = useFeature('notices');
  useEffect(() => { if (known && !on && !failed) endPhoneNoticeSwitchedOff(); }, [known, on, failed]);
  return on;
}

/** True only when the server offers `novie-wrote` for this account (drives Settings search words). */
export function usePhoneNoticeOffered(): boolean {
  const on = useNotices(), snap = useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
  useEffect(() => {
    if (on && snap.view.kind === 'loading') void phoneNoticeController.look();
  }, [on, snap.view.kind]);
  return on && snap.offered;
}

/** Phone notice switch ("Novie wrote") and registered devices under Settings > General > Notifications.
 *  Thin view over `phoneNoticeController`: renders nothing when off or missing `novie-wrote`. */
export function PhoneNoticeSection() {
  const t = useT();
  const on = useNotices(), snap = useSyncExternalStore(subscribe, getSnapshot, getSnapshot);

  useEffect(() => {
    if (!on) return undefined;
    void phoneNoticeController.look();
    const onVisibility = () => {
      if (typeof document !== 'undefined' && document.visibilityState === 'visible') {
        void phoneNoticeController.look();
      }
    };
    const onMessage = (event: MessageEvent) => {
      if (isOurWorkerMessage(event) && event.data && event.data.type === 'noevia:push-subscription-changed') {
        void phoneNoticeController.look();
      }
    };
    if (typeof document !== 'undefined') document.addEventListener('visibilitychange', onVisibility);
    const sw = typeof navigator !== 'undefined' ? navigator.serviceWorker : undefined;
    if (sw && typeof sw.addEventListener === 'function') sw.addEventListener('message', onMessage);

    let permStatus: PermissionStatus | null = null;
    const onPermChange = onVisibility;
    let live = true;
    const perms = typeof navigator !== 'undefined' ? (navigator as Navigator & { permissions?: Permissions }).permissions : undefined;
    if (perms && typeof perms.query === 'function') {
      perms.query({ name: 'notifications' as PermissionName }).then((status) => {
        if (!live) return;
        permStatus = status;
        if (typeof status.addEventListener === 'function') status.addEventListener('change', onPermChange);
      }).catch(() => { /* unsupported query */ });
    }

    return () => {
      live = false;
      if (typeof document !== 'undefined') document.removeEventListener('visibilitychange', onVisibility);
      if (sw && typeof sw.removeEventListener === 'function') sw.removeEventListener('message', onMessage);
      if (permStatus && typeof permStatus.removeEventListener === 'function') permStatus.removeEventListener('change', onPermChange);
    };
  }, [on]);

  const { view, data, busyDeviceId, testing, feedback } = snap;
  if (!on || view.kind === 'loading' || view.kind === 'hidden') return null;

  const isSwitching = view.kind === 'switching';
  const checked = view.kind === 'on' || view.kind === 'held' || view.kind === 'failing' || (view.kind === 'switching' && view.target);
  const canShowDevices = data !== null && data.kinds.includes(NOTICE_KIND_NOVIE_WROTE);

  const onToggle = (next: boolean) => {
    if (isSwitching) return;
    if (next) void phoneNoticeController.turnOn();
    else void phoneNoticeController.turnOff();
  };

  const stateHint = (() => {
    if (view.kind === 'switching') return t(view.target ? 'settings.phoneNotice.stateSwitchingOn' : 'settings.phoneNotice.stateSwitchingOff');
    if (view.kind === 'failing') {
      const since = formatSince(view.since, t.locale);
      return since ? t('settings.phoneNotice.stateFailing', { since }) : t('settings.phoneNotice.stateFailingNoDate');
    }
    if (view.kind === 'held') return t('settings.phoneNotice.stateHeld');
    if (view.kind === 'on') return t('settings.phoneNotice.stateOn');
    return t('settings.phoneNotice.stateOff');
  })();

  const removeDevice = (device: NoticeDevice) => {
    void phoneNoticeController.remove(device);
  };

  const sendTest = (device: NoticeDevice) => {
    void phoneNoticeController.sendTest(device);
  };

  return (
    <div data-phone-notice-section="" data-phone-notice-state={view.kind} className="flex flex-col gap-3">
      <Section title={t('settings.phoneNotice.title')} hint={view.kind === 'off' || view.kind === 'on' || view.kind === 'held' || view.kind === 'failing' || view.kind === 'switching' ? t('settings.phoneNotice.privacy') : undefined}>
        {view.kind === 'pending-clear' ? (
          <Row label={t('settings.phoneNotice.pendingClearFailed')}>
            <Button variant="outline" size="sm" className="pointer-coarse:min-h-touch" data-phone-notice-retry="" onClick={() => void phoneNoticeController.look()}>
              {t('settings.phoneNotice.retry')}
            </Button>
          </Row>
        ) : view.kind === 'error' ? (
          <Row label={t('settings.phoneNotice.stateError')}>
            <Button variant="outline" size="sm" className="pointer-coarse:min-h-touch" data-phone-notice-retry="" onClick={() => void phoneNoticeController.look()}>
              {t('settings.phoneNotice.retry')}
            </Button>
          </Row>
        ) : view.kind === 'ios-tab' ? (
          <div data-phone-notice-note="ios-tab" className="rounded-lg bg-surface p-3 text-sm text-fg-muted">
            {t('settings.phoneNotice.iosTab')}
          </div>
        ) : view.kind === 'unsupported' ? (
          <div data-phone-notice-note={view.serverRefused ? 'server-refused' : 'unsupported'} className="rounded-lg bg-surface p-3 text-sm text-fg-muted">
            {t(view.serverRefused ? 'settings.phoneNotice.serverRefused' : 'settings.phoneNotice.unsupported')}
          </div>
        ) : view.kind === 'denied' ? (
          <div data-phone-notice-note="denied" className="rounded-lg bg-surface p-3 text-sm text-fg-muted">
            {t('settings.phoneNotice.denied')}
          </div>
        ) : (
          <Row label={t('settings.phoneNotice.toggle')} hint={stateHint}>
            <Switch
              aria-label={t('settings.phoneNotice.toggle')}
              aria-disabled={isSwitching || undefined}
              data-phone-notice-switch=""
              checked={checked}
              onCheckedChange={onToggle}
            />
          </Row>
        )}

        {feedback && (
          <p
            role={feedback.tone === 'alert' ? 'alert' : 'status'}
            data-phone-notice-feedback={feedback.key}
            className={feedback.tone === 'alert' ? 'text-xs text-danger' : 'text-xs text-fg-muted'}
          >
            {t(feedback.key)}
          </p>
        )}
      </Section>

      {canShowDevices && (
        <Section title={t('settings.phoneNotice.devicesTitle')}>
          {data.devices.length === 0 ? (
            <p data-phone-notice-empty="" className="text-xs text-fg-subtle">{t('settings.phoneNotice.devicesEmpty')}</p>
          ) : (
            <div data-phone-notice-devices="" className="flex flex-col gap-2">
              {data.devices.map((device) => {
                const failingSince = device.state === 'failing' ? formatSince(device.since, t.locale) : null;
                const canTestHere = device.this && (view.kind === 'on' || view.kind === 'failing');
                const meta = [
                  device.this ? t('settings.phoneNotice.thisDevice') : null,
                  t('settings.phoneNotice.added', { date: formatAdded(device.added, t.locale) }),
                  device.state === 'failing'
                    ? (failingSince ? t('settings.phoneNotice.deviceFailing', { since: failingSince }) : t('settings.phoneNotice.deviceFailingNoDate'))
                    : null,
                ].filter(Boolean).join(' · ');
                return (
                  <Row key={device.id} label={device.name} hint={meta}>
                    <div className="flex flex-wrap items-center gap-2">
                      {canTestHere && (
                        <Button
                          variant="outline"
                          size="sm"
                          className="pointer-coarse:min-h-touch"
                          data-phone-notice-test=""
                          disabled={testing || busyDeviceId !== null || isSwitching}
                          onClick={() => sendTest(device)}
                        >
                          {t('settings.phoneNotice.test')}
                        </Button>
                      )}
                      <Button
                        variant="outline"
                        size="sm"
                        className="pointer-coarse:min-h-touch"
                        data-phone-notice-remove={device.id}
                        aria-label={t('settings.phoneNotice.removeAria', { name: device.name })}
                        disabled={busyDeviceId !== null || isSwitching}
                        onClick={() => removeDevice(device)}
                      >
                        {t('settings.phoneNotice.remove')}
                      </Button>
                    </div>
                  </Row>
                );
              })}
            </div>
          )}
        </Section>
      )}
    </div>
  );
}
