/** An icon per agent category. */
import { BarChart3, ClipboardList, Code2, FileText, Microscope, ServerCog, ShieldCheck, type LucideIcon } from "lucide-react";

export const AGENT_ICON: Record<string, LucideIcon> = {
  coding: Code2,
  quality: ShieldCheck,
  operations: ServerCog,
  research: Microscope,
  documents: FileText,
  "data-analytics": BarChart3,
  product: ClipboardList,
};
