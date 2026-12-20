/**
 * The Marketplace's tabs. Each tab lives in its own folder
 * (`marketplace/<tab>/`) and registers itself by exporting `tab` from
 * `marketplace/<tab>/tab.ts`; the shell finds them here, so adding a tab never
 * means editing the shell.
 */
import type { ComponentType } from "react";

export interface MarketplaceCategory {
  id: string;
  /** Localised label. */
  label: string;
}

/** What the shell hands to a tab's list: the search box and the chosen category. */
export interface MarketplaceListProps {
  query: string;
  /** `null` for "All". */
  category: string | null;
}

export interface MarketplaceDetailProps {
  itemId: string;
}

export interface MarketplaceTab {
  /** URL segment: `/marketplace/<id>`. */
  id: string;
  /** Position in the tab bar, lowest first. */
  order: number;
  /** Localised tab label (a function so it follows the current language). */
  label: () => string;
  /** One plain sentence under the tabs: what this tab is for. */
  hint?: () => string;
  /** How many items match a search (a hook; `null` while loading or unavailable), so one search covers every tab. */
  useMatches?: (query: string) => number | null;
  /** Categories to choose from in this tab, localised. */
  categories: () => MarketplaceCategory[];
  List: ComponentType<MarketplaceListProps>;
  /** The page for one item: `/marketplace/<id>/<itemId>`. */
  Detail?: ComponentType<MarketplaceDetailProps>;
}

const modules = import.meta.glob<{ tab: MarketplaceTab }>("./*/tab.ts", { eager: true });

/** Every registered tab, in tab-bar order. */
export const MARKETPLACE_TABS: readonly MarketplaceTab[] = sortTabs(Object.values(modules).map((m) => m.tab));

export function sortTabs(tabs: MarketplaceTab[]): MarketplaceTab[] {
  return [...tabs].sort((a, b) => a.order - b.order || a.id.localeCompare(b.id));
}

/** Path of a tab, or of one item in it. */
export function marketplacePath(tabId: string, itemId?: string): string {
  const base = `/marketplace/${encodeURIComponent(tabId)}`;
  return itemId ? `${base}/${encodeURIComponent(itemId)}` : base;
}

/** Case-insensitive match of the search box against any of the given texts. */
export function matchesQuery(query: string, ...texts: (string | null | undefined)[]): boolean {
  const q = query.trim().toLowerCase();
  if (!q) return true;
  const words = q.split(/\s+/);
  const hay = texts.filter(Boolean).join(" ").toLowerCase();
  return words.every((w) => hay.includes(w));
}
