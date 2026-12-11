import { useCallback, useEffect, useRef, useState } from 'react';
import { Button } from '../components/ui/button';
import { Switch } from '../components/ui/switch';
import { fetchMemorySettings, MEMORY_FLAGS, saveMemoryFlag, type MemoryFlag, type MemorySettings } from '../data/memory-settings';
import { useFeature } from '../data/features';
import { plainError } from '../lib/errors';
import { Row, Section } from './settings-ui';
import '../i18n/common';
import '../i18n/account';
import { useT } from '../i18n';

// Settings > Memory > Brain memory: the signed-in person's own switches (GET and PUT /api/memory/settings). It only stores the
// choice. Behind the `memorySettings` server flag (off unless the server says so). Every switch is one PUT; the answer is what is shown.

/** Two switches are never the person's to turn on: Diary notes are sealed (nothing from the Diary reaches the Brain) and cloud models never get
 *  the Brain or Diary notes. They are shown locked off, whatever the record holds, and never sent. The server enforces both regardless. */
const LOCKED: readonly MemoryFlag[] = ['diary', 'cloudOk'];

export function BrainMemorySection() {
  const { on } = useFeature('memorySettings');
  return on ? <BrainMemory /> : null;
}

function BrainMemory() {
  const t = useT();
  const [settings, setSettings] = useState<MemorySettings | null>(null);
  const [loadError, setLoadError] = useState(false);
  const [busy, setBusy] = useState(false);
  const busyNow = useRef(false);
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(null);

  const load = useCallback(() => {
    setLoadError(false);
    fetchMemorySettings().then(setSettings).catch(() => setLoadError(true));
  }, []);
  useEffect(load, [load]);

  const flip = async (flag: MemoryFlag, value: boolean) => {
    if (busyNow.current) return;
    busyNow.current = true;
    setBusy(true);
    setMessage(null);
    try {
      setSettings(await saveMemoryFlag(flag, value));
      setMessage({ ok: true, text: t('account.brain.saved') });
    } catch (e) {
      setMessage({ ok: false, text: plainError(e, t('account.brain.saveFailed')) });
    } finally {
      busyNow.current = false;
      setBusy(false);
    }
  };

  return (
    <Section title={t('account.brain.title')} hint={t('account.brain.hint')}>
      {loadError && (
        <div className="flex flex-wrap items-center gap-2">
          <p role="alert" className="text-xs text-danger">{t('account.brain.loadFailed')}</p>
          <Button size="sm" variant="secondary" onClick={load}>{t('common.tryAgain')}</Button>
        </div>
      )}
      {!settings && !loadError && <p role="status" className="text-xs text-fg-subtle">{t('account.brain.loading')}</p>}
      {settings?.unreadable && <p role="alert" className="text-xs text-danger">{t('account.brain.unreadable')}</p>}
      {settings && (
        <div role="group" aria-label={t('account.brain.title')} data-brain-memory className="flex flex-col gap-2">
          {MEMORY_FLAGS.map((flag) => (
            <Row key={flag} label={t(`account.brain.${flag}`)} hint={t(`account.brain.${flag}Hint`)}>
              {LOCKED.includes(flag)
                ? <Switch aria-label={t(`account.brain.${flag}`)} data-brain-flag={flag} data-brain-locked checked={false} disabled />
                : <Switch aria-label={t(`account.brain.${flag}`)} data-brain-flag={flag} checked={settings[flag]} disabled={busy}
                    onCheckedChange={(v) => void flip(flag, v)} />}
            </Row>
          ))}
        </div>
      )}
      {message && <p role={message.ok ? 'status' : 'alert'} className={message.ok ? 'text-xs text-fg-muted' : 'text-xs text-danger'}>{message.text}</p>}
    </Section>
  );
}
