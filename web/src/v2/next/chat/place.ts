import { front } from '../../front';

/** Where her question stands in the new front end: above the message box, or in the talk as on today's page. The one place to change it. */
export const ABOVE_THE_BOX = true;
/** Tests set it. */
export const PLACE = { above: ABOVE_THE_BOX };
/** Never on today's page. */
export const questionAbove = (): boolean => front() === 'next' && PLACE.above;
