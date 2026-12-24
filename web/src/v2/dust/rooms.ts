// Which page has which background, and where on that page words and the writing box stand. A page that isn't in here has none.
import type { DustRooms } from './dust-facts';
import type { Shape } from './shape';
import { chatShape } from './shapes/chat';

export interface Room<F extends DustRooms[keyof DustRooms]> {
  shape: Shape<F>;
  /** What holds words, and the box the picture goes down behind. */
  words: string; box: string;
}
export const ROOMS: { readonly [K in keyof DustRooms]: Room<DustRooms[K]> } = {
  chat: { shape: chatShape, words: '.thread, .dock, .chat-home .suggest, .chat-home .greet', box: ':is(.dock, .home-box) .composer' },
};
