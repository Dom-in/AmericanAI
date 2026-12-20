/** The Apps tab: integrations (MCP servers) from the curated list. */
import { t } from "@/lib/i18n";
import type { MarketplaceTab } from "../registry";
import { AppDetail } from "./AppDetail";
import { AppsList } from "./AppsList";
import { APP_CATEGORIES } from "./logic";

export const tab: MarketplaceTab = {
  id: "apps",
  order: 2,
  label: () => t("marketplaceApps.tab"),
  categories: () => APP_CATEGORIES.map((id) => ({ id, label: t(`marketplaceApps.category.${id}`) })),
  List: AppsList,
  Detail: AppDetail,
};
