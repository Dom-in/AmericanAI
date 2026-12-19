/**
 * The Marketplace: one page with a tab per kind of thing (Skills, Apps, and
 * later Agents), a search box and category chips. The tabs come from
 * `registry.ts`; this file only frames them.
 *
 * Routes: `/marketplace` (first tab), `/marketplace/:tab` (?q=…&category=…),
 * `/marketplace/:tab/:itemId` (one item's page).
 */
import { Search, Store } from "lucide-react";
import { Navigate, NavLink, useParams, useSearchParams } from "react-router";
import { EmptyState, Page, cx } from "@/components/ui";
import { t, useT } from "@/lib/i18n";
import { CategoryChips } from "./components";
import { MARKETPLACE_TABS, marketplacePath, type MarketplaceTab } from "./registry";
import "./marketplace.css";

/** Where `/marketplace` leads. */
export const LANDING_TAB = "skills";

export function MarketplacePage() {
  useT();
  const { tab: tabId, itemId } = useParams();
  const [params, setParams] = useSearchParams();
  // The hub lands on Skills, as the rail does.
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
      {tabs.length > 0 && (
        <nav className="market-tabs" aria-label={t("marketplace.tabs")}>
          {tabs.map((tab) => (
            <NavLink key={tab.id} to={marketplacePath(tab.id)} className={cx("market-tab", tab.id === activeId && "market-tab-on")} aria-current={tab.id === activeId ? "page" : undefined}>
              {tab.label()}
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
            <label className="market-search">
              <Search size={14} aria-hidden />
              <input type="search" value={query} placeholder={t("marketplace.searchPlaceholder", { tab: active.label() })} aria-label={t("marketplace.search")} onChange={(e) => onQuery(e.target.value)} />
            </label>
            {categories.length > 0 && <CategoryChips categories={categories} value={known} onChange={onCategory} />}
          </div>
          <active.List query={query} category={known} />
        </>
      )}
    </Page>
  );
}
