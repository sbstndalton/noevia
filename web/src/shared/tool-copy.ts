// #326: the name a person sees for one tool. The server sends tool ids ("tavily_search", "diary_read_month"); a
// chat card, an approval, the Agents tool list and the catalogue search word each in-app id from the catalogue
// (`tool.label.<id>` in src/shared/i18n/<locale>.ts), the same way toolbox-copy.ts words a box. An id this build
// has no wording for reads as its own words ("search_issues" -> "Search issues"), minus a known vendor prefix.
// A third-party box's tools keep their own names, only made readable. The raw id stays for a title attribute.
// Pure and free of React so the tests load it directly.
import type { MessageKey } from './i18n/core';

type Translator = (key: MessageKey) => string;

/** Vendor words an in-app tool id can start with ("tavily_search"); never shown. Keep this list short and here. */
export const TOOL_VENDOR_PREFIXES: readonly string[] = ['tavily'];

/** "search_issues" / "search-issues" -> "Search issues". Words keep their own case; only the first letter is raised. */
export function humaniseToolId(id: string): string {
  const words = id.replace(/[_\-.\s]+/g, ' ').trim();
  return words ? words.charAt(0).toUpperCase() + words.slice(1) : id;
}

/** The id without a known vendor word in front, when something is left after it. */
function withoutVendor(id: string): string {
  const parts = id.split(/[_\-.]+/).filter(Boolean);
  return parts.length > 1 && TOOL_VENDOR_PREFIXES.includes(parts[0].toLowerCase()) ? parts.slice(1).join('_') : id;
}

/**
 * The visible name of a tool. `inApp: false` marks a third party's own box: its tools keep their names, humanised.
 * Otherwise (an in-app box, or a chat card that does not know the box) a catalogued id gets its translated label;
 * an uncatalogued one gets `label` when the server sent one, or its readable id without a vendor prefix.
 */
export function toolLabel(t: Translator, name: string, opts: { inApp?: boolean; label?: string } = {}): string {
  if (opts.inApp === false) return humaniseToolId(name);
  const key = `tool.label.${name}`;
  const text = t(key as MessageKey);
  if (text && text !== key) return text;
  return opts.label?.trim() || humaniseToolId(withoutVendor(name));
}
