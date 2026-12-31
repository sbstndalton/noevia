import { useEffect, useRef, useState } from 'react';
import { ArrowLeftRight, RotateCcw } from 'lucide-react';
import { Button } from '../components/ui/button';
import { isNext } from '../front';
import { DEFAULT_NX_OWN, luminance, parseHex, PRESETS, toHex, type Appearance, type Look, type useTheme } from './theme';
import type { useColorSource } from './color-source';
import { formatList } from '../i18n/format';
import '../i18n/settings';
import { useT, type V2Key } from '../i18n';

const HOLD_MS = 320;
const SLOP_PX = 8;

type NextChoice = { id: string; preset: Appearance['preset']; mode?: 'dark' | 'light'; labelKey: V2Key; shortKey: V2Key };
const NEXT_ORDER: readonly NextChoice[] = [
  { id: 'burgundy', preset: 'burgundy', mode: 'dark', labelKey: 'settings.preset.burgundy', shortKey: 'settings.preset.short.burgundy' },
  { id: 'slate', preset: 'slate', labelKey: 'settings.preset.slate', shortKey: 'settings.preset.short.slate' },
  { id: 'paper', preset: 'burgundy', mode: 'light', labelKey: 'settings.preset.paper', shortKey: 'settings.preset.short.paper' },
  ...PRESETS.filter((p) => p.id !== 'burgundy' && p.id !== 'slate').map((p) => ({
    id: p.id,
    preset: p.id,
    labelKey: `settings.preset.${p.id}` as V2Key,
    shortKey: `settings.preset.short.${p.id}` as V2Key,
  })),
];

/** The themes. A tap picks one. Holding one shows the whole app in it until you let go; Compare does the same for the theme you had before, so there is a way
 *  that needs no secret gesture. Nothing is saved by looking. */
export function ThemePicker({ themeState, colors }: { themeState: ReturnType<typeof useTheme>; colors: ReturnType<typeof useColorSource> }) {
  const t = useT();
  const next = isNext();
  const { appearance, setAppearance, setTheme, mode, peek } = themeState;
  const [before, setBefore] = useState<Look | null>(null);
  const [comparing, setComparing] = useState(false);
  const [held, setHeld] = useState<Appearance['preset'] | null>(null);
  const hold = useRef<{ timer: number; pointerId: number; x: number; y: number; showing: boolean } | null>(null);
  const releaseListener = useRef<((e: PointerEvent) => void) | null>(null);
  const swallowResetTimer = useRef<number | undefined>(undefined);
  const swallowClick = useRef(false);

  const detachRelease = () => {
    const listener = releaseListener.current;
    if (!listener) return;
    window.removeEventListener('pointerup', listener);
    window.removeEventListener('pointercancel', listener);
    releaseListener.current = null;
  };
  const scheduleSwallowReset = () => {
    window.clearTimeout(swallowResetTimer.current);
    swallowResetTimer.current = window.setTimeout(() => { swallowClick.current = false; swallowResetTimer.current = undefined; }, 100);
  };
  const letGo = (e?: { pointerId?: number }) => {
    const h = hold.current;
    if (!h) return;
    if (e && e.pointerId !== h.pointerId) return;
    window.clearTimeout(h.timer);
    hold.current = null;
    detachRelease();
    if (h.showing) { peek(null); setComparing(false); setHeld(null); scheduleSwallowReset(); }
  };
  const startHold = (e: React.PointerEvent, preset: Appearance['preset'], nextLook: Look) => {
    letGo();
    window.clearTimeout(swallowResetTimer.current);
    swallowResetTimer.current = undefined;
    swallowClick.current = false;
    if (e.button !== 0) return;
    const pointerId = e.pointerId;
    const timer = window.setTimeout(() => {
      if (!hold.current || hold.current.pointerId !== pointerId) return;
      hold.current.showing = true;
      swallowClick.current = true;
      setHeld(preset);
      peek(nextLook);
      // The click that ends a hold comes right after the release, or not at all when it was let go elsewhere.
      const released = (ev: PointerEvent) => {
        if (hold.current && ev.pointerId !== hold.current.pointerId) return;
        detachRelease();
        if (hold.current) {
          window.clearTimeout(hold.current.timer);
          hold.current = null;
          peek(null); setComparing(false); setHeld(null);
        }
        scheduleSwallowReset();
      };
      detachRelease();
      releaseListener.current = released;
      window.addEventListener('pointerup', released);
      window.addEventListener('pointercancel', released);
    }, HOLD_MS);
    hold.current = { timer, pointerId, x: e.clientX, y: e.clientY, showing: false };
  };
  // Another theme or colour of your own, from anywhere on the page, is what you want to see now: stop looking.
  const look = JSON.stringify([appearance.preset, appearance.custom, appearance.nxOwn ?? null]);
  useEffect(() => { peek(null); setComparing(false); setHeld(null); }, [look, peek]);
  // Leaving the page while looking puts the saved theme back.
  useEffect(() => () => {
    if (hold.current) {
      window.clearTimeout(hold.current.timer);
      hold.current = null;
    }
    detachRelease();
    window.clearTimeout(swallowResetTimer.current);
    swallowResetTimer.current = undefined;
    peek(null);
  }, [peek]);

  const pick = (preset: Appearance['preset'], forcedMode?: 'dark' | 'light') => {
    if (swallowClick.current) { swallowClick.current = false; return; } // the end of a hold, not a tap
    peek(null); setComparing(false);
    const sameMode = !forcedMode || mode === forcedMode;
    if (appearance.custom === null && !appearance.nxOwn && appearance.preset === preset && sameMode && !colors.setting.length) return;
    setBefore(colors.take());
    if (forcedMode) setTheme(forcedMode);
    setAppearance({ ...appearance, preset, custom: null, nxOwn: null });
  };
  const pickOwn = (raw: string) => {
    const rgb = parseHex(raw);
    const hex = rgb && toHex(rgb);
    if (!hex) return;
    peek(null); setComparing(false);
    setBefore(colors.take());
    setAppearance({ ...appearance, custom: null, nxOwn: hex });
  };
  const changed = before !== null && (before.preset !== appearance.preset || before.custom !== null || (before.nxOwn ?? null) !== (appearance.nxOwn ?? null) || (!!before.modColors && !!colors.off?.names.length)) && appearance.custom === null;

  // Straight after a pick over own colours the Undo beside Compare gives them back; in every other case this line does.
  const ownLine = !!colors.off?.own && !(changed && before?.custom);
  const quoted = (names: readonly string[]) => formatList(names.map((n) => `“${n}”`), t.locale);
  const nameOf = (preset: Appearance['preset']) => t(`settings.preset.${preset}` as V2Key);
  // The outline is on the theme you see, the check on the one that is saved.
  const looking: Look | null = held ? { preset: held, custom: null } : comparing ? before : null;
  const seen = looking ? (looking.modColors ? null : looking) : colors.setting.length ? null : appearance; // with a change's colours on screen, no theme is
  const line = !looking ? t('settings.theme.hint') : looking.custom || looking.modColors ? t('settings.theme.showingBefore') : t('settings.theme.showing', { name: nameOf(looking.preset) });
  const ownValue = appearance.nxOwn && parseHex(appearance.nxOwn) ? appearance.nxOwn : DEFAULT_NX_OWN;
  const ownLum = luminance(ownValue);
  const ownTone = ownLum > 0.28 ? 'light' : ownLum < 0.1 ? 'dark' : undefined;
  const ownActive = next && appearance.custom === null && Boolean(appearance.nxOwn);

  return (
    <div className="flex flex-col gap-3">
      {/* Both can be so at once: Light switches off the change that sets the page, and another one goes on setting the accent. The way back stays either way. */}
      {colors.setting.length > 0 && <p role="status" data-theme-mod="on" className="text-sm text-fg-muted wrap-anywhere">{t('settings.theme.modSets', { name: quoted(colors.setting) })}</p>}
      {colors.off && (colors.off.names.length > 0 || ownLine) && (
        <div role="status" data-theme-mod="off" className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 text-sm text-fg-muted">
          <span className="min-w-0 wrap-anywhere">
            {colors.off.names.length > 0 && t('settings.theme.modOff', { name: quoted(colors.off.names) })}
            {colors.off.own && <> <span data-own-off="">{t('settings.theme.ownOff')}</span></>}
          </span>
          <Button type="button" size="sm" variant="ghost" className="pointer-coarse:min-h-touch" data-theme-mod-undo="" onClick={() => { peek(null); setComparing(false); setBefore(null); colors.undo(); }}>
            <RotateCcw aria-hidden strokeWidth={1.75} /> {t('settings.mods.undo')}
          </Button>
        </div>
      )}
      {next ? (
        <>
          <div className="preset-grid nx-preset-grid" data-next-colours="">
            {NEXT_ORDER.map((item) => {
              const tileMode = item.mode ?? (ownActive ? 'dark' : mode);
              const isPaper = item.id === 'paper';
              const active = !ownActive && appearance.custom === null && appearance.preset === item.preset && (isPaper ? mode === 'light' : item.id === 'burgundy' ? mode === 'dark' : true);
              const shown = !ownActive && seen !== null && !seen.nxOwn && seen.custom === null && seen.preset === item.preset && (isPaper ? mode === 'light' : item.id === 'burgundy' ? mode === 'dark' : true);
              return (
                <button
                  key={item.id}
                  type="button"
                  aria-label={t(item.labelKey)}
                  aria-pressed={active}
                  data-nx-colour={item.id}
                  data-held={held === item.preset || undefined}
                  data-shown={shown || undefined}
                  className="swatch hold-to-see nx-swatch-btn"
                  onClick={() => pick(item.preset, item.mode)}
                  onContextMenu={(e) => { if (hold.current) e.preventDefault(); }}
                  onPointerDown={(e) => {
                    if (isPaper) { letGo(); swallowClick.current = false; return; }
                    startHold(e, item.preset, { preset: item.preset, custom: null, nxOwn: null });
                  }}
                  onPointerMove={(e) => {
                    const h = hold.current;
                    if (h && e.pointerId === h.pointerId && !h.showing && Math.hypot(e.clientX - h.x, e.clientY - h.y) > SLOP_PX) letGo(e);
                  }}
                  onPointerUp={(e) => letGo(e)}
                  onPointerCancel={(e) => letGo(e)}
                  onPointerLeave={(e) => letGo(e)}
                >
                  <i className="nx-swatch" data-theme={tileMode} data-preset={item.preset} data-black={(appearance.trueBlack && tileMode === 'dark') || undefined} aria-hidden>
                    <span className="nx-swatch-logo" />
                    <b />
                    <s />
                    <em />
                  </i>
                  <span aria-hidden>{t(item.shortKey)}</span>
                </button>
              );
            })}
          </div>
          <label className="nx-own-pill" data-active={ownActive ? 'true' : undefined}>
            <input
              type="color"
              data-nx-own-input=""
              aria-label={t('settings.color.anyAria')}
              value={ownValue}
              onChange={(e) => pickOwn(e.target.value)}
            />
            <span className="nx-own-mini nx-swatch" data-nx-own="on" data-nx-own-tone={ownTone} style={{ '--nx-own': ownValue } as React.CSSProperties} aria-hidden>
              <span className="nx-swatch-logo" />
              <b />
              <em />
            </span>
            <span>{t('settings.color.any')}</span>
          </label>
        </>
      ) : (
        <div className="preset-grid">
          {PRESETS.map((p) => (
            <button
              key={p.id}
              type="button"
              aria-label={nameOf(p.id)}
              aria-pressed={appearance.custom === null && appearance.preset === p.id}
              data-held={held === p.id || undefined}
              data-shown={(seen !== null && seen.custom === null && seen.preset === p.id) || undefined}
              className="swatch hold-to-see"
              onClick={() => pick(p.id)}
              onContextMenu={(e) => { if (hold.current) e.preventDefault(); }}
              onPointerDown={(e) => startHold(e, p.id, { preset: p.id, custom: null })}
              onPointerMove={(e) => {
                const h = hold.current;
                if (h && e.pointerId === h.pointerId && !h.showing && Math.hypot(e.clientX - h.x, e.clientY - h.y) > SLOP_PX) letGo(e); // scrolling, not holding
              }}
              onPointerUp={(e) => letGo(e)}
              onPointerCancel={(e) => letGo(e)}
              onPointerLeave={(e) => letGo(e)}
            >
              <i data-theme={mode} data-preset={p.id} data-black={(appearance.trueBlack && mode === 'dark') || undefined} aria-hidden><b /><u /><u /><s /><em /></i>
              <span aria-hidden>{t(`settings.preset.short.${p.id}` as V2Key)}</span>
            </button>
          ))}
        </div>
      )}
      {/* What you are looking at while you hold one or compare; how to hold is only said to a screen reader, where the pictures do not say it. */}
      <p role="status" data-theme-line="" className={looking ? 'text-sm text-fg-muted' : 'sr-only'}>{line}</p>
      {changed && (
        <div data-theme-compare="" className="flex flex-wrap items-center gap-2">
          <Button type="button" size="sm" variant="secondary" className="pointer-coarse:min-h-touch" data-comparing={comparing || undefined}
            onClick={() => { peek(comparing ? null : before); setComparing(!comparing); }}>
            <ArrowLeftRight aria-hidden strokeWidth={1.75} /> {comparing ? t('settings.theme.show', { name: nameOf(appearance.preset) }) : t('settings.theme.compare')}
          </Button>
          {!colors.off?.names.length && <Button type="button" size="sm" variant="ghost" className="pointer-coarse:min-h-touch" onClick={() => { peek(null); setComparing(false); setAppearance({ ...appearance, preset: before.preset, custom: before.custom, nxOwn: before.nxOwn ?? null }); setBefore(null); }}>
            <RotateCcw aria-hidden strokeWidth={1.75} /> {t('settings.mods.undo')}
          </Button>}
        </div>
      )}
    </div>
  );
}
