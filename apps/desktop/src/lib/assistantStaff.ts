/**
 * Presentation logic for the assistant's inbox: the Today panel's links,
 * what a staff proposal would change (in the owner's words), and how a
 * decided proposal ended. Pure functions, unit tested.
 */
import type { LinkKind, Today, TodayItem } from "./api-assistant";
import type { StaffAction, StaffProposal } from "./api-assistant-staff";
import { formatMoney, t } from "./i18n";

/** Where a Today row leads. */
export function todayTarget(item: TodayItem): string {
  const kinds: Partial<Record<LinkKind, string>> = {
    task: `/tasks/${encodeURIComponent(item.id)}`,
    plan_session: `/planning/${encodeURIComponent(item.id)}`,
    proposal: "/assistant",
    company: "/companies",
  };
  return kinds[item.kind] ?? "/assistant";
}

export function todayIsEmpty(today: Today): boolean {
  return today.needs_you.length === 0 && today.in_progress.length === 0 && today.done_today.length === 0;
}

function money(usd: number | null): string {
  return usd === null ? t("assistant.staffNoBudget") : formatMoney(usd);
}

/** One line per fact the owner needs before accepting. Old and new values both shown. */
export function staffDetail(action: StaffAction): string[] {
  switch (action.type) {
    case "hire_employee":
      return [t("assistant.staffHireLine", { name: action.name || t("assistant.staffUnnamed"), title: action.title, role: action.role_kind })];
    case "change_instructions":
      return [
        t("assistant.staffInstructionsFor", { name: action.employee_name }),
        t("assistant.staffBefore", { text: action.current_description || t("assistant.staffBlank") }),
        t("assistant.staffAfter", { text: action.new_description }),
      ];
    case "add_automation":
      return [t("assistant.staffAutomationLine", { name: action.name, schedule: action.schedule }), t("assistant.staffCreatesTask", { title: action.task_title })];
    case "raise_budget":
      return [t("assistant.staffBudgetLine", { from: money(action.current_monthly_usd), to: money(action.new_monthly_usd) })];
    case "add_task":
      return [t("suggestedWork.byAfter", { name: action.employee_name, task: action.after_task_title })];
  }
}

export type StaffOutcomeTone = "ok" | "danger" | "neutral" | "warn";

/** How a proposal stands, for its badge. */
export function staffOutcome(p: StaffProposal): { label: string; tone: StaffOutcomeTone } {
  if (p.status === "pending") return { label: t("assistant.staffPending"), tone: "warn" };
  if (p.status === "rejected") return { label: t("assistant.staffRejected"), tone: "neutral" };
  if (p.status === "expired") return { label: t("assistant.staffExpired"), tone: "neutral" };
  if (p.apply_result === "applied") return { label: t("assistant.staffApplied"), tone: "ok" };
  if (p.apply_result === "failed") return { label: t("assistant.staffFailed"), tone: "danger" };
  return { label: t("assistant.staffApplying"), tone: "neutral" };
}
