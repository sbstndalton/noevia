import { useCallback, useEffect, useRef, useState } from 'react';
import {
  NOTICE_KIND_NOVIE_WROTE,
  base64UrlToBytes,
  clearPhoneNoticeBrowser,
  currentBrowserSubscription,
  defaultDeviceLabel,
  deleteNoticeDevice,
  derivePhoneNoticeState,
  detectPushEnv,
  extractSubscriptionPayload,
  fetchNotices,
  registerNoticeDevice,
  sendTestNotice,
  subscriptionMatchesKey,
  swUrl,
  type NoticeDevice,
  type NoticesPayload,
} from '../../shared/phone-notice';
import { Button } from '../components/ui/button';
import { Switch } from '../components/ui/switch';
import { useT } from '../i18n';
import { formatDateTime, formatDay } from '../i18n/format';
import '../i18n/settings';
import { Row, Section } from './settings-ui';

type Feedback =
  | { tone: 'status'; key: 'settings.phoneNotice.testSent' | 'settings.phoneNotice.removed' }
  | { tone: 'alert'; key: 'settings.phoneNotice.tooMany' | 'settings.phoneNotice.turnOnFailed' | 'settings.phoneNotice.turnOffFailed' | 'settings.phoneNotice.removeFailed' | 'settings.phoneNotice.testWait' | 'settings.phoneNotice.testFailed' };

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

/** Phone notice switch ("Novie wrote") and registered devices under Settings > General > Notifications.
 *  Renders nothing when the server returns 404 or does not offer `novie-wrote` for this account. */
export function PhoneNoticeSection() {
  const t = useT();
  const [load, setLoad] = useState<'loading' | 'off' | 'error' | 'ok'>('loading');
  const [data, setData] = useState<NoticesPayload | null>(null);
  const [subMatches, setSubMatches] = useState(false);
  const [serverRefusedPush, setServerRefusedPush] = useState(false);
  const [switchingTo, setSwitchingTo] = useState<boolean | null>(null);
  const [busyDeviceId, setBusyDeviceId] = useState<string | null>(null);
  const [testing, setTesting] = useState(false);
  const [feedback, setFeedback] = useState<Feedback | null>(null);
  const [env, setEnv] = useState(() => detectPushEnv());
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  /** Re-reads BOTH the server state and the browser's live subscription; never trusts a click. */
  const refresh = useCallback(async () => {
    const [result, sub] = await Promise.all([fetchNotices(), currentBrowserSubscription()]);
    if (!mounted.current) return;
    setEnv(detectPushEnv());
    if (result.status === 'off') {
      setData(null);
      setSubMatches(false);
      setLoad('off');
      return;
    }
    if (result.status === 'error') {
      setData(null);
      setSubMatches(false);
      setLoad('error');
      return;
    }
    setData(result.data);
    setSubMatches(subscriptionMatchesKey(sub, result.data.key));
    setLoad('ok');
  }, []);

  useEffect(() => { void refresh(); }, [refresh]);

  useEffect(() => {
    const sw = typeof navigator !== 'undefined' ? navigator.serviceWorker : undefined;
    if (!sw || typeof sw.addEventListener !== 'function') return;
    const onMessage = (event: MessageEvent) => {
      if (event.data && event.data.type === 'noevia:push-subscription-changed') {
        void refresh();
      }
    };
    sw.addEventListener('message', onMessage);
    return () => sw.removeEventListener('message', onMessage);
  }, [refresh]);

  const view = derivePhoneNoticeState({
    load,
    data,
    env,
    serverRefusedPush,
    switchingTo,
    browserSubscribedKeyMatches: subMatches,
  });

  if (view.kind === 'loading' || view.kind === 'hidden') return null;

  const turnOn = async () => {
    if (!data || switchingTo !== null) return;
    setFeedback(null);
    setSwitchingTo(true);
    let createdSub: PushSubscription | null = null;
    try {
      // Browser permission prompt happens only here, directly after the user's tap.
      const permission = Notification.permission === 'granted' ? 'granted' : await Notification.requestPermission();
      if (!mounted.current) return;
      if (permission !== 'granted') {
        setEnv(detectPushEnv());
        return;
      }
      const reg = await navigator.serviceWorker.register(swUrl(t.locale), { scope: '/' });
      const ready = navigator.serviceWorker.ready ? await navigator.serviceWorker.ready : reg;
      const existing = await ready.pushManager.getSubscription();
      const serverKeyBytes = base64UrlToBytes(data.key);
      let sub = existing && subscriptionMatchesKey(existing, data.key) ? existing : null;
      if (!sub) {
        if (existing) {
          try { await existing.unsubscribe(); } catch { /* ignore */ }
        }
        const keyBuffer = new ArrayBuffer(serverKeyBytes.byteLength);
        new Uint8Array(keyBuffer).set(serverKeyBytes);
        sub = await ready.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: keyBuffer });
        createdSub = sub;
      }
      const payload = extractSubscriptionPayload(sub, defaultDeviceLabel());
      if (!payload) {
        if (createdSub) await clearPhoneNoticeBrowser();
        if (mounted.current) setFeedback({ tone: 'alert', key: 'settings.phoneNotice.turnOnFailed' });
        return;
      }
      const saved = await registerNoticeDevice(payload);
      if (!mounted.current) return;
      if (!saved.ok) {
        if (createdSub || saved.code === 'not_a_push_service') await clearPhoneNoticeBrowser();
        if (saved.code === 'not_a_push_service') {
          setServerRefusedPush(true);
        } else if (saved.code === 'too_many') {
          setFeedback({ tone: 'alert', key: 'settings.phoneNotice.tooMany' });
        } else {
          setFeedback({ tone: 'alert', key: 'settings.phoneNotice.turnOnFailed' });
        }
      }
    } catch {
      if (createdSub) await clearPhoneNoticeBrowser();
      if (mounted.current) setFeedback({ tone: 'alert', key: 'settings.phoneNotice.turnOnFailed' });
    } finally {
      await refresh();
      if (mounted.current) setSwitchingTo(null);
    }
  };

  const turnOff = async () => {
    if (switchingTo !== null) return;
    setFeedback(null);
    setSwitchingTo(false);
    try {
      const mine = data?.devices.find((d) => d.this);
      if (mine) {
        const res = await deleteNoticeDevice(mine.id);
        if (!res.ok && res.status !== 404) {
          if (mounted.current) setFeedback({ tone: 'alert', key: 'settings.phoneNotice.turnOffFailed' });
          return;
        }
      }
      await clearPhoneNoticeBrowser();
    } catch {
      if (mounted.current) setFeedback({ tone: 'alert', key: 'settings.phoneNotice.turnOffFailed' });
    } finally {
      await refresh();
      if (mounted.current) setSwitchingTo(null);
    }
  };

  const onToggle = (next: boolean) => {
    if (next) void turnOn();
    else void turnOff();
  };

  const removeDevice = async (device: NoticeDevice) => {
    if (busyDeviceId) return;
    setFeedback(null);
    setBusyDeviceId(device.id);
    try {
      const res = await deleteNoticeDevice(device.id);
      if (!mounted.current) return;
      if (!res.ok && res.status !== 404) {
        setFeedback({ tone: 'alert', key: 'settings.phoneNotice.removeFailed' });
        return;
      }
      if (device.this) await clearPhoneNoticeBrowser();
      setFeedback({ tone: 'status', key: 'settings.phoneNotice.removed' });
    } finally {
      await refresh();
      if (mounted.current) setBusyDeviceId(null);
    }
  };

  const sendTest = async (device: NoticeDevice) => {
    if (testing) return;
    setFeedback(null);
    setTesting(true);
    try {
      const res = await sendTestNotice(device.id);
      if (!mounted.current) return;
      if (res.ok) setFeedback({ tone: 'status', key: 'settings.phoneNotice.testSent' });
      else if (res.code === 'rate_limited') setFeedback({ tone: 'alert', key: 'settings.phoneNotice.testWait' });
      else setFeedback({ tone: 'alert', key: 'settings.phoneNotice.testFailed' });
    } finally {
      if (mounted.current) setTesting(false);
    }
  };

  const canShowDevices = data !== null && data.kinds.includes(NOTICE_KIND_NOVIE_WROTE);
  const stateHint = (() => {
    if (view.kind === 'switching') return t(view.target ? 'settings.phoneNotice.stateSwitchingOn' : 'settings.phoneNotice.stateSwitchingOff');
    if (view.kind === 'failing') {
      const since = formatSince(view.since, t.locale);
      return since ? t('settings.phoneNotice.stateFailing', { since }) : t('settings.phoneNotice.stateFailingNoDate');
    }
    if (view.kind === 'on') return t('settings.phoneNotice.stateOn');
    return t('settings.phoneNotice.stateOff');
  })();

  return (
    <div data-phone-notice-section="" data-phone-notice-state={view.kind} className="flex flex-col gap-3">
      <Section title={t('settings.phoneNotice.title')} hint={view.kind === 'off' || view.kind === 'on' || view.kind === 'failing' || view.kind === 'switching' ? t('settings.phoneNotice.privacy') : undefined}>
        {view.kind === 'error' ? (
          <Row label={t('settings.phoneNotice.stateError')}>
            <Button variant="outline" size="sm" className="pointer-coarse:min-h-touch" data-phone-notice-retry="" onClick={() => void refresh()}>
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
              data-phone-notice-switch=""
              checked={view.kind === 'on' || view.kind === 'failing' || (view.kind === 'switching' && view.target)}
              disabled={view.kind === 'switching'}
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
                          disabled={testing || busyDeviceId !== null}
                          onClick={() => void sendTest(device)}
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
                        disabled={busyDeviceId !== null || switchingTo !== null}
                        onClick={() => void removeDevice(device)}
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
