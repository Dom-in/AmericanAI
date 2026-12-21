/**
 * The Marketplace: one search, then a tab per kind of thing (Agents, Skills,
 * Apps). The search stays when the tab changes, and each tab says how many of
 * its items match. The tabs come from `registry.ts`; this file only frames them.
 *
 * Routes: `/marketplace` (first tab), `/marketplace/:tab` (?q=…&category=…),
 * `/marketplace/:tab/:itemId` (one item's page).
 */
import { Search, Store } from "lucide-react";
import { Navigate, NavLink, useParams, useSearchParams } from "react-router";
import { EmptyState, Page, cx } from "@/components/ui";
import { t, useT } from "@/lib/i18n";
import { MARKETPLACE_TABS, marketplacePath, type MarketplaceTab } from "./registry";
import "./marketplace.css";

/** Where `/marketplace` leads. */
export const LANDING_TAB = "agents";

export function MarketplacePage() {
  useT();
  const { tab: tabId, itemId } = useParams();
  const [params, setParams] = useSearchParams();
  if (!tabId) return <Navigate to={marketplacePath(LANDING_TAB)} replace />;
  const update = (key: "q" | "category", value: string | null) => {
    const next = new URLSearchParams(params);
    if (value) next.set(key, value);
    else next.delete(key);
    setParams(next, { replace: true });
  };
  return (
    <MarketplaceShell
      tabs={MARKETPLACE_TABS}
      activeId={tabId ?? null}
      itemId={itemId ?? null}
      query={params.get("q") ?? ""}
      category={params.get("category")}
      onQuery={(q) => update("q", q)}
      onCategory={(c) => update("category", c)}
    />
  );
}

export interface MarketplaceShellProps {
  tabs: readonly MarketplaceTab[];
  activeId: string | null;
  itemId: string | null;
  query: string;
  category: string | null;
  onQuery: (query: string) => void;
  onCategory: (category: string | null) => void;
}

/** The page frame, without routing: what the tests render. */
export function MarketplaceShell({ tabs, activeId, itemId, query, category, onQuery, onCategory }: MarketplaceShellProps) {
  const active = tabs.find((tab) => tab.id === activeId) ?? null;
  if (active && itemId && active.Detail) {
    const Detail = active.Detail;
    return (
      <div className="page-scroll">
        <div className="page page-wide">
          <Detail itemId={itemId} />
        </div>
      </div>
    );
  }
  const categories = active?.categories() ?? [];
  const known = category && categories.some((c) => c.id === category) ? category : null;
  return (
    <Page wide title={t("marketplace.title")} description={t("marketplace.description")}>
      {active && (
        <label className="market-search">
          <Search size={16} aria-hidden />
          <input type="search" value={query} placeholder={t("marketplace.searchPlaceholder")} aria-label={t("marketplace.search")} onChange={(e) => onQuery(e.target.value)} />
        </label>
      )}
      {tabs.length > 0 && (
        <nav className="market-tabs" aria-label={t("marketplace.tabs")}>
          {tabs.map((tab) => (
            <NavLink key={tab.id} to={{ pathname: marketplacePath(tab.id), search: query ? `?${new URLSearchParams({ q: query })}` : "" }} className={cx("market-tab", tab.id === activeId && "market-tab-on")} aria-current={tab.id === activeId ? "page" : undefined}>
              {tab.label()}
              {query.trim() && tab.useMatches && <TabMatches tab={tab} query={query} />}
            </NavLink>
          ))}
        </nav>
      )}
      {!active ? (
        <EmptyState icon={Store} title={tabs.length === 0 ? t("marketplace.noTabs") : t("marketplace.unknownTab")}>
          <p>{tabs.length === 0 ? t("marketplace.noTabsBody") : t("marketplace.unknownTabBody")}</p>
        </EmptyState>
      ) : (
        <>
          <div className="market-filters">
            <p className="muted">{active.hint?.()}</p>
            {categories.length > 0 && (
              <select className="select market-category" value={known ?? ""} aria-label={t("marketplace.categories")} onChange={(e) => onCategory(e.target.value || null)}>
                <option value="">{t("marketplace.allCategories")}</option>
                {categories.map((c) => (
                  <option key={c.id} value={c.id}>
                    {c.label}
                  </option>
                ))}
              </select>
            )}
          </div>
          <active.List query={query} category={known} />
        </>
      )}
    </Page>
  );
}

/** How many of a tab's items match the search: a real count, or nothing while it loads. */
function TabMatches({ tab, query }: { tab: MarketplaceTab; query: string }) {
  const count = tab.useMatches?.(query) ?? null;
  if (count === null) return null;
  return (
    <span className="market-tab-count" aria-label={t("marketplace.matches", { count })}>
      {count}
    </span>
  );
}
