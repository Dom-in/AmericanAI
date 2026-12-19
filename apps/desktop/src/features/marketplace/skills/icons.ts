/** An icon per skill category, for cards without one of their own. */
import { BarChart3, Code2, FileText, ListChecks, Microscope, Palette, Workflow, type LucideIcon } from "lucide-react";

export const CATEGORY_ICON: Record<string, LucideIcon> = {
  productivity: ListChecks,
  documents: FileText,
  design: Palette,
  research: Microscope,
  "data-analytics": BarChart3,
  automation: Workflow,
  coding: Code2,
};
