/** An icon per skill category, for cards without one of their own. */
import { BarChart3, BriefcaseBusiness, Code2, FileText, GraduationCap, LifeBuoy, ListChecks, Megaphone, Microscope, Palette, UsersRound, Workflow, type LucideIcon } from "lucide-react";

export const CATEGORY_ICON: Record<string, LucideIcon> = {
  productivity: ListChecks,
  documents: FileText,
  design: Palette,
  research: Microscope,
  "data-analytics": BarChart3,
  automation: Workflow,
  coding: Code2,
  "marketing-sales": Megaphone,
  support: LifeBuoy,
  "business-admin": BriefcaseBusiness,
  education: GraduationCap,
  community: UsersRound,
};
