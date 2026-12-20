/** Registers the Agents tab with the Marketplace shell (see ../registry.ts). */
import { t } from "@/lib/i18n";
import type { MarketplaceTab } from "../registry";
import { AgentDetail } from "./AgentDetail";
import { AgentsList } from "./AgentsList";
import { AGENT_CATEGORIES } from "./logic";

export const tab: MarketplaceTab = {
  id: "agents",
  order: 30,
  label: () => t("marketplaceAgents.tab"),
  categories: () => AGENT_CATEGORIES.map((id) => ({ id, label: t(`marketplaceAgents.category.${id}`) })),
  List: AgentsList,
  Detail: AgentDetail,
};
