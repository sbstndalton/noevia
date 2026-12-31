// Settings > Appearance: "Moving background", dot count, "Who draws" (Off, Tiny model — "Novie herself" stays out until there is a route),
// and local on-device "Use a photo" conversion (never uploaded anywhere).
import { useEffect, useId, useRef, useState } from 'react';
import { Switch } from '../components/ui/switch';
import { counted } from '../lib/dots/count';
import { fromImage } from '../lib/dots/draw-scene';
import {
  setLocalPhotoPicture,
  setWhoDraws,
  useLocalPhotoPicture,
  useWhoDraws,
  type WhoDraws,
} from '../lib/dots/draw-client';
import { useFeature } from '../data/features';
import { isNext } from '../front';
import { setMovingBackground, useMovingBackground } from '../lib/moving-background';
import { useT } from '../i18n';
import '../i18n/settings';
import { formatCount } from '../i18n/format';

const DRAW_CHOICES: readonly WhoDraws[] = ['off', 'tiny'];

export function MovingBackgroundRow() {
  const t = useT(), id = useId(), on = useMovingBackground();
  const nextFace = isNext();
  const drawBlocksOn = useFeature('drawBlocks').on;
  const whoDraws = useWhoDraws();
  const photo = useLocalPhotoPicture();
  const fileRef = useRef<HTMLInputElement>(null);
  const [counts, setCounts] = useState(false), [, again] = useState(0);
  const [photoNote, setPhotoNote] = useState<'plain' | 'bad' | null>(null);
  // On a computer her page may go on behind this one.
  useEffect(() => {
    if (!counts || !on) return undefined;
    const every = window.setInterval(() => again((n) => n + 1), 1000);
    return () => window.clearInterval(every);
  }, [counts, on]);
  const { frames, min, max } = counted, n = (v: number) => formatCount(v, t.locale);

  const pickPhoto = (file: File | undefined) => {
    if (!file) return;
    setPhotoNote(null);
    const url = URL.createObjectURL(file);
    const img = new Image();
    img.onload = () => {
      try {
        const light = document.documentElement.getAttribute('data-theme') === 'light';
        const pic = fromImage(img, light);
        if (!pic) {
          setPhotoNote('plain');
        } else {
          setLocalPhotoPicture(pic);
        }
      } catch {
        setPhotoNote('plain');
      } finally {
        URL.revokeObjectURL(url);
      }
    };
    img.onerror = () => {
      URL.revokeObjectURL(url);
      setPhotoNote('bad');
    };
    img.src = url;
  };

  return (
    <div className="ap-dots" data-ap-dots="">
      <label className="ap-line">
        <span className="min-w-0 flex-1">{t('settings.dots.title')}<small id={`${id}-body`} className="block text-sm text-fg-muted">{t('settings.dots.body')}</small></span>
        <Switch data-testid="settings-moving-background" aria-label={t('settings.dots.title')} aria-describedby={`${id}-body`} checked={on} onCheckedChange={setMovingBackground} />
      </label>
      {on && (
        <>
          <button type="button" data-count-dots="" className="ap-text" aria-expanded={counts} onClick={() => setCounts(!counts)}>{t('settings.dots.count')}</button>
          {counts && <p data-dots-counted="" className="text-sm text-fg-muted wrap-anywhere">{frames ? t('settings.dots.counted', { fewest: n(min), most: n(max), frames: n(frames) }) : t('settings.dots.none')}</p>}
          {nextFace && drawBlocksOn && (
          <div className="ap-draw" data-ap-draw="">
            <p id={`${id}-draw`} className="text-sm font-medium text-fg">{t('settings.dots.draw.title')}</p>
            <p className="text-sm text-fg-muted">{t('settings.dots.draw.body')}</p>
            <div role="radiogroup" aria-labelledby={`${id}-draw`} className="ap-mode ap-draw-choices">
              {DRAW_CHOICES.map((choice, idx) => (
                <button
                  key={choice}
                  type="button"
                  role="radio"
                  aria-checked={whoDraws === choice}
                  tabIndex={whoDraws === choice ? 0 : -1}
                  data-who-draws={choice}
                  onClick={() => setWhoDraws(choice)}
                  onKeyDown={(e) => {
                    if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight' && e.key !== 'ArrowUp' && e.key !== 'ArrowDown') return;
                    e.preventDefault();
                    const dir = e.key === 'ArrowLeft' || e.key === 'ArrowUp' ? -1 : 1;
                    const nextIdx = (idx + dir + DRAW_CHOICES.length) % DRAW_CHOICES.length;
                    const nextChoice = DRAW_CHOICES[nextIdx]!;
                    setWhoDraws(nextChoice);
                    (e.currentTarget.parentElement?.querySelectorAll<HTMLButtonElement>('[role="radio"]')[nextIdx])?.focus();
                  }}
                >
                  {t(choice === 'off' ? 'settings.dots.draw.off' : 'settings.dots.draw.tiny')}
                </button>
              ))}
            </div>
          </div>
          )}
          {nextFace && (
          <div className="ap-draw" data-ap-draw-photo="">
            <div className="ap-draw-photo">
              <input
                ref={fileRef}
                type="file"
                accept="image/*"
                hidden
                data-draw-photo-input=""
                aria-label={t('settings.dots.draw.photo')}
                onChange={(e) => {
                  const file = e.target.files?.[0];
                  e.target.value = '';
                  pickPhoto(file);
                }}
              />
              <button type="button" data-draw-photo="" className="ap-text" onClick={() => fileRef.current?.click()}>{t('settings.dots.draw.photo')}</button>
              {photo && <button type="button" data-draw-photo-clear="" className="ap-text" onClick={() => { setPhotoNote(null); setLocalPhotoPicture(null); }}>{t('settings.dots.draw.photoClear')}</button>}
            </div>
            <p className="text-sm text-fg-muted">{t('settings.dots.draw.photoNote')}</p>
            {photoNote && <p role="alert" data-draw-photo-note={photoNote} className="text-sm text-fg-muted">{t(photoNote === 'plain' ? 'settings.dots.draw.photoPlain' : 'settings.dots.draw.photoBad')}</p>}
          </div>
          )}
        </>
      )}
    </div>
  );
}
