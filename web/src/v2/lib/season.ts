import { PALETTE_COLOURS, calendarLogo, type Hemisphere, type LogoPalette } from '../../shared/logo-calendar';
import { detectHemisphere } from '../../shared/hemisphere';
import faviconTemplate from '../assets/favicon.svg?raw';

// A12 Seasonal logo and tab icon. Classic's calendar and hemisphere rules (src/logo-calendar.ts, src/hemisphere.ts, shared, unchanged): four seasons by
// the date, the hemisphere from the browser's time zone, no setting and no location prompt. The v2 mark's spark takes the season's colour and the
// tab icon is the v2 favicon recoloured the same way. A person who chose their own colours (Theme Studio) keeps their accent: the season does not
// override it. The installed-app icons are static files and stay as they are (an installed icon cannot change daily).

/** The spark colour for a palette and mode: the lighter shade on a dark page, the darker one on a light page. */
export const sparkColour = (palette: LogoPalette, mode: 'light' | 'dark'): string | null => (palette === 'default' ? null : PALETTE_COLOURS[palette][mode === 'light' ? 'dark' : 'mid']);

/** The v2 favicon with the two theme accents (its light and dark spark) swapped for the season's. 'default' returns it unchanged. */
export function seasonalFavicon(template: string, palette: LogoPalette): string {
  if (palette === 'default') return template;
  const c = PALETTE_COLOURS[palette];
  return template.replace(/#8a2a3b/gi, c.dark).replace(/#d97a8b/gi, c.mid);
}
export const faviconHref = (template: string, palette: LogoPalette) => `data:image/svg+xml,${encodeURIComponent(seasonalFavicon(template, palette))}`;

let applied: LogoPalette | null = null;
/** Points the tab icon at the palette; the page keeps its static icon when there is none to change. Only rewrites when the palette changed. */
export function applyFavicon(palette: LogoPalette, doc: Document = document): void {
  if (palette === applied) return;
  const link = doc.querySelector<HTMLLinkElement>('link[rel="icon"]');
  if (!link) return;
  link.type = 'image/svg+xml';
  if (palette === 'default') { applied = palette; return; }
  link.href = faviconHref(faviconTemplate, palette);
  applied = palette;
}

/** Sets the season on the page: `data-logo-palette`, the spark colour, and the tab icon. */
export function refreshSeason(now = new Date(), doc: Document = document, hemisphere: Hemisphere = detectHemisphere()): LogoPalette {
  const palette = calendarLogo(hemisphere, now);
  const root = doc.documentElement;
  root.dataset.logoPalette = palette;
  const mode = root.dataset.theme === 'light' ? 'light' : 'dark';
  const colour = root.dataset.custom === 'on' ? null : sparkColour(palette, mode);
  if (colour) root.style.setProperty('--logo-spark', colour); else root.style.removeProperty('--logo-spark');
  applyFavicon(palette, doc);
  return palette;
}

/** Starts it, and keeps it right across a season change, a suspended tab coming back, and a theme change. Returns the cleanup. */
export function startSeason(): () => void {
  refreshSeason();
  const timer = window.setInterval(() => refreshSeason(), 3_600_000);
  const onVisible = () => refreshSeason();
  document.addEventListener('visibilitychange', onVisible);
  const watch = typeof MutationObserver === 'undefined' ? null : new MutationObserver(() => refreshSeason());
  watch?.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme', 'data-custom'] });
  return () => { window.clearInterval(timer); document.removeEventListener('visibilitychange', onVisible); watch?.disconnect(); };
}
