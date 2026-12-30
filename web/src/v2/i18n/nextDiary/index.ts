// Registers the strings of the new front's Diary: English now, every other locale as its own chunk (see ../registry.ts).
import { defineArea } from '../registry';
import { EN_GB_NEXTDIARY } from './en-GB';

defineArea('nextDiary', EN_GB_NEXTDIARY, {
  "de-DE": () => import('./de-DE').then((m) => m.DE_DE_NEXTDIARY),
  "es-ES": () => import('./es-ES').then((m) => m.ES_ES_NEXTDIARY),
  "fr-FR": () => import('./fr-FR').then((m) => m.FR_FR_NEXTDIARY),
  "it-IT": () => import('./it-IT').then((m) => m.IT_IT_NEXTDIARY),
  "nb-NO": () => import('./nb-NO').then((m) => m.NB_NO_NEXTDIARY),
  "nl-NL": () => import('./nl-NL').then((m) => m.NL_NL_NEXTDIARY),
  "pt-BR": () => import('./pt-BR').then((m) => m.PT_BR_NEXTDIARY),
  "sv-SE": () => import('./sv-SE').then((m) => m.SV_SE_NEXTDIARY),
});
