// Registers the strings of the new Tasks page: English now, every other locale as its own chunk (a fixed map of literal imports; see ../registry.ts).
// Import this module from the screens that use these keys.
import { defineArea } from '../registry';
import { EN_GB_NEXT_TASKS } from './en-GB';

defineArea('nextTasks', EN_GB_NEXT_TASKS, {
  "de-DE": () => import('./de-DE').then((m) => m.DE_DE_NEXT_TASKS),
  "es-ES": () => import('./es-ES').then((m) => m.ES_ES_NEXT_TASKS),
  "fr-FR": () => import('./fr-FR').then((m) => m.FR_FR_NEXT_TASKS),
  "it-IT": () => import('./it-IT').then((m) => m.IT_IT_NEXT_TASKS),
  "nb-NO": () => import('./nb-NO').then((m) => m.NB_NO_NEXT_TASKS),
  "nl-NL": () => import('./nl-NL').then((m) => m.NL_NL_NEXT_TASKS),
  "pt-BR": () => import('./pt-BR').then((m) => m.PT_BR_NEXT_TASKS),
  "sv-SE": () => import('./sv-SE').then((m) => m.SV_SE_NEXT_TASKS),
});
