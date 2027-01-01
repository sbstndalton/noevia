// The pages her menu opens that today's app has no address for: `#/agents/more/<page>`, and what stands after it. Without imports that run: the navigation and its tests read it too.
export const MORE_SUB = 'more';
export const MENU_PAGES = ['search', 'made', 'channels', 'earlier', 'opens', 'code'] as const;
export type MenuPage = (typeof MENU_PAGES)[number];
/** The page an address names, or null. `parts`: what stands after `#/agents`. */
export const menuPageOf = (parts: readonly string[]): MenuPage | null => {
  if (parts[0] !== MORE_SUB || !parts[1]) return null;
  const page = parts[1].split('?')[0];
  return MENU_PAGES.find((p) => p === page) ?? null;
};
/** The pages with a picture of their own: Search the magnifying glass, what she made the paper boat, Code its lines. Null: what she is doing. */
export const menuPicture = (page: MenuPage): 'code' | 'boat' | 'look' | null => (page === 'code' ? 'code' : page === 'made' ? 'boat' : page === 'search' ? 'look' : null);
