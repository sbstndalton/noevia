// Settings > Appearance: "Moving background", for this browser only, and under it the count of the dots since the page was opened.
import { useEffect, useId, useState } from 'react';
import { Switch } from '../components/ui/switch';
import { counted } from '../lib/dots/count';
import { setMovingBackground, useMovingBackground } from '../lib/moving-background';
import { useT } from '../i18n';
import '../i18n/settings';
import { formatCount } from '../i18n/format';

export function MovingBackgroundRow() {
  const t = useT(), id = useId(), on = useMovingBackground();
  const [counts, setCounts] = useState(false), [, again] = useState(0);
  // On a computer her page may go on behind this one.
  useEffect(() => {
    if (!counts || !on) return undefined;
    const every = window.setInterval(() => again((n) => n + 1), 1000);
    return () => window.clearInterval(every);
  }, [counts, on]);
  const { frames, min, max, extra } = counted, n = (v: number) => formatCount(v, t.locale);
  return (
    <div className="ap-dots" data-ap-dots="">
      <label className="ap-line">
        <span className="min-w-0 flex-1">{t('settings.dots.title')}<small id={`${id}-body`} className="block text-sm text-fg-muted">{t('settings.dots.body')}</small></span>
        <Switch data-testid="settings-moving-background" aria-label={t('settings.dots.title')} aria-describedby={`${id}-body`} checked={on} onCheckedChange={setMovingBackground} />
      </label>
      {on && <button type="button" data-count-dots="" className="ap-text" aria-expanded={counts} onClick={() => setCounts(!counts)}>{t('settings.dots.count')}</button>}
      {on && counts && <p data-dots-counted="" className="text-sm text-fg-muted wrap-anywhere">{frames ? t('settings.dots.counted', { fewest: n(min), most: n(max), frames: n(frames) }) + (extra ? ` ${t('settings.dots.asks')}` : '') : t('settings.dots.none')}</p>}
    </div>
  );
}
