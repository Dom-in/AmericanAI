/** Registers the Skills tab with the Marketplace shell (see ../registry.ts). */
import { t } from "@/lib/i18n";
import type { MarketplaceTab } from "../registry";
import { SKILL_CATEGORIES } from "./logic";
import { SkillDetail } from "./SkillDetail";
import { SkillsList } from "./SkillsList";

export const tab: MarketplaceTab = {
  id: "skills",
  order: 10,
  label: () => t("marketplaceSkills.tab"),
  categories: () => SKILL_CATEGORIES.map((id) => ({ id, label: t(`marketplaceSkills.category.${id}`) })),
  List: SkillsList,
  Detail: SkillDetail,
};
