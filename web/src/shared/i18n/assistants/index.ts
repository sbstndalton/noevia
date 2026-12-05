// Registers the Assistants and Spaces segment (sbstndalton/noevia#2446): English and every other locale. Imported only by the Spaces
// and Assistants views, so the strings travel in their lazy chunks rather than the first-load bundle. Unlike the other segments the
// non-English catalogues are imported here, not loaded on demand through loaders.ts, because noevia-core's i18n test only allows
// dynamic imports for the segments it lists (see loaders.ts). A key a locale lacks still falls back to English one at a time.
import { registerSegment } from '../core';
import { EN_GB_ASSISTANTS } from './en-GB';
import { EN_US_ASSISTANTS } from './en-US';
import { DE_DE_ASSISTANTS } from './de-DE';
import { ES_ES_ASSISTANTS } from './es-ES';
import { FR_FR_ASSISTANTS } from './fr-FR';
import { IT_IT_ASSISTANTS } from './it-IT';
import { NB_NO_ASSISTANTS } from './nb-NO';
import { NL_NL_ASSISTANTS } from './nl-NL';
import { PT_BR_ASSISTANTS } from './pt-BR';
import { SV_SE_ASSISTANTS } from './sv-SE';

const ALL = {
  'en-GB': EN_GB_ASSISTANTS, 'en-US': EN_US_ASSISTANTS, 'de-DE': DE_DE_ASSISTANTS, 'es-ES': ES_ES_ASSISTANTS, 'fr-FR': FR_FR_ASSISTANTS,
  'it-IT': IT_IT_ASSISTANTS, 'nb-NO': NB_NO_ASSISTANTS, 'nl-NL': NL_NL_ASSISTANTS, 'pt-BR': PT_BR_ASSISTANTS, 'sv-SE': SV_SE_ASSISTANTS,
};
for (const [locale, catalogue] of Object.entries(ALL)) registerSegment('assistants', locale, catalogue);
