// Registers the nextMenu strings: English now, every other locale as its own chunk (a fixed map of literal imports; see ../registry.ts).
// Import this module from the screens that use these keys.
import { defineArea } from '../registry';
import { EN_GB_NEXT_MENU } from './en-GB';

defineArea('nextMenu', EN_GB_NEXT_MENU, {
  "de-DE": () => import('./de-DE').then((m) => m.DE_DE_NEXT_MENU),
  "es-ES": () => import('./es-ES').then((m) => m.ES_ES_NEXT_MENU),
  "fr-FR": () => import('./fr-FR').then((m) => m.FR_FR_NEXT_MENU),
  "it-IT": () => import('./it-IT').then((m) => m.IT_IT_NEXT_MENU),
  "nb-NO": () => import('./nb-NO').then((m) => m.NB_NO_NEXT_MENU),
  "nl-NL": () => import('./nl-NL').then((m) => m.NL_NL_NEXT_MENU),
  "pt-BR": () => import('./pt-BR').then((m) => m.PT_BR_NEXT_MENU),
  "sv-SE": () => import('./sv-SE').then((m) => m.SV_SE_NEXT_MENU),
});
