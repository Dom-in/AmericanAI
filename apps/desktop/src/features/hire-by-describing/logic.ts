/** Pure logic and wording for "Describe the job". No React, no calls. */
import type { ConnectedPoolItem } from "@/features/company-wizard/types";
import type { HireOrg, MinTier, ModelRef } from "@/features/hire-from-profile/types";
import type { OrgView } from "@/lib/api";
import type { AiPart, DraftedJob } from "@/lib/api-jobs";
import { t } from "@/lib/i18n";
import { templateText } from "@/lib/templateText";

/** `aai_jobs::describe::MAX_DESCRIPTION`. */
export const MAX_DESCRIPTION = 2000;

/** Least to most capable, as the owner reads it. */
export const LEVELS: readonly MinTier[] = ["light", "standard", "strong", "frontier"];

export function canDraft(description: string): boolean {
  return /[\p{L}\p{N}]/u.test(description) && [...description.trim()].length <= MAX_DESCRIPTION;
}

/**
 * The AIs that can write a draft: ready ones the app reaches itself. A vendor's
 * own app (a subscription) is not asked here, nor is the built-in test provider.
 */
export function writers(items: readonly ConnectedPoolItem[]): ConnectedPoolItem[] {
  return items.filter((i) => i.status === "ready" && i.connection !== "subscription" && i.provider !== "mock");
}

export function writerRef(items: readonly ConnectedPoolItem[], id: string): ModelRef | null {
  const i = items.find((x) => x.id === id);
  return i ? { provider: i.provider, model_id: i.model_id, account_id: i.account_id } : null;
}

/** Why the picked AI did not write it; `null` when it did, or when none was picked. */
export function skipText(ai: AiPart): string | null {
  if (ai.status !== "not_used") return null;
  const why = t(`hireByDescribing.skip.${ai.why}`);
  return ai.request_sent ? `${why} ${t("hireByDescribing.requestSent")}` : why;
}

/** One sentence on where the draft came from. */
export function basisText({ draft, ai }: DraftedJob): string {
  switch (draft.basis.kind) {
    case "template":
      return t("hireByDescribing.basis.template", { title: draft.basis.title });
    case "general":
      return t("hireByDescribing.basis.general");
    case "model":
      return t("hireByDescribing.basis.model", { model: ai.status === "wrote" ? ai.model : "AI" });
  }
}

/** Said when the owner closes after saving the job but before hiring: what happened, and how to go on. */
export function keptNotice(title: string): [title: string, detail: string] {
  return [t("hireByDescribing.kept", { title }), t("hireByDescribing.keptWhere", { describe: t("hireByDescribing.open"), pick: t("hireByDescribing.pickReady") })];
}

/** The company as the hire dialog needs it. */
export function hireOrg(companyId: string, org: OrgView): HireOrg {
  return {
    company_id: companyId,
    company_name: org.chart.company_name,
    departments: org.departments.map((d) => ({ id: d.id, name: templateText(d.name) })),
    managers: org.employees
      .map((r) => r.employee)
      .filter((e) => e.role_kind !== "specialist" && e.status !== "retired")
      .map((e) => ({ id: e.id, name: e.name, title: e.title, department_id: e.role_kind === "ceo" ? null : e.department_id })),
  };
}
