/** Presentation and query building for the audit log viewer. Pure, unit tested. */
import type { AnchorStatus, AuditActor, AuditIntegrity, AuditOutcomeKind, AuditQuery } from "./api-audit";
import type { WorkTone } from "./work";
import { formatDateTime, humanize } from "./format";
import { t, localizeTable, tr } from "@/lib/i18n";

export interface AuditFilters {
  actorKind: "" | AuditActor["kind"];
  actorId: string;
  action: string;
  companyId: string;
  outcome: "" | AuditOutcomeKind;
}

export const NO_AUDIT_FILTERS: AuditFilters = { actorKind: "", actorId: "", action: "", companyId: "", outcome: "" };

export const AUDIT_PAGE_SIZE = 50;

/** The backend query for a set of filters and a page cursor; empty filters are left out. */
export function auditQuery(filters: AuditFilters, beforeSeq: number | null, limit = AUDIT_PAGE_SIZE): AuditQuery {
  const q: AuditQuery = { limit };
  if (filters.actorKind) q.actor_kind = filters.actorKind;
  if (filters.actorId.trim()) q.actor_id = filters.actorId.trim();
  if (filters.action.trim()) q.action = filters.action.trim();
  if (filters.companyId) q.company_id = filters.companyId;
  if (filters.outcome) q.outcome = filters.outcome;
  if (beforeSeq !== null) q.before_seq = beforeSeq;
  return q;
}

export const OUTCOME: Record<AuditOutcomeKind, { label: string; tone: WorkTone }> = {
  allowed: { label: "Allowed", tone: "neutral" },
  denied: { label: "Denied", tone: "warn" },
  failed: { label: "Failed", tone: "danger" },
};

export const ACTOR_KIND_LABEL: Record<AuditActor["kind"], string> = {
  human: "Person",
  employee: "AI employee",
  system: "System",
  device: "Device",
};

/**
 * An action code in words: "approval.approve_high" reads "Approval: approve high risk". The codes come from
 * aai-security authz/matrix.rs and the crates that record their own; one with no words here is shown in English.
 */
export function actionLabel(action: string): string {
  const [area = "", ...rest] = action.split(".");
  const act = rest.join(".");
  if (!act) return tr(`audit.area.${area}`, humanize(area));
  if (area === "event") return tr(`audit.event.${act}`, humanize(act));
  return `${tr(`audit.area.${area}`, humanize(area))}: ${tr(`audit.act.${act}`, act.replace(/[._]/g, " "))}`;
}

/** How many filters are set besides the outcome, which is always in view. */
export function hiddenFilterCount(f: AuditFilters): number {
  return [f.actorKind, f.actorId, f.action.trim(), f.companyId].filter(Boolean).length;
}

/** Who acted, with a name when one is known. Unknown ids are shown, never guessed. */
export function actorLabel(actor: AuditActor, employeeName: (id: string) => string | undefined): string {
  if (actor.kind === "system") return ACTOR_KIND_LABEL.system;
  if (actor.kind === "employee" && actor.id) return employeeName(actor.id) ?? `${ACTOR_KIND_LABEL.employee} ${shortId(actor.id)}`;
  return actor.id ? `${ACTOR_KIND_LABEL[actor.kind]} ${shortId(actor.id)}` : ACTOR_KIND_LABEL[actor.kind];
}

export function shortId(id: string): string {
  return id.length > 8 ? id.slice(-8) : id;
}

export function describeAnchor(anchor: AnchorStatus): string {
  if (typeof anchor === "object") return t("audit.anchor.behind", { count: anchor.behind });
  return t(`audit.anchor.${anchor}`);
}

/** One problem with the audit trail: a sentence in the chosen language, and the app's English detail when there is one. */
export interface IntegrityProblem {
  text: string;
  detail: string | null;
}

/**
 * What needs the owner's attention, most serious first, built from the verification report
 * (aai-app audit.rs `integrity_problems` says the same in English). With no report, the stored
 * English problems are shown as they are.
 */
export function integrityProblems(data: AuditIntegrity | null | undefined): IntegrityProblem[] {
  if (!data || data.problems.length === 0) return [];
  const report = data.report;
  if (!report) {
    if (data.error) return [{ text: t("backend.audit.checkFailed"), detail: data.error }];
    return data.problems.map((text) => ({ text, detail: null }));
  }
  const out: IntegrityProblem[] = [];
  if (report.first_break) out.push({ text: t("backend.audit.damaged", { seq: report.first_break.seq }), detail: report.first_break.detail || null });
  else if (!report.ok) out.push({ text: t("backend.audit.failed"), detail: null });
  if (report.anchor === "missing") out.push({ text: t("backend.audit.anchorMissing"), detail: null });
  if (report.tamper_alerts > 0) out.push({ text: t("backend.audit.tamper", { count: report.tamper_alerts }), detail: null });
  if (report.lost_entries > 0) out.push({ text: t("backend.audit.lost", { count: report.lost_entries }), detail: null });
  else if (report.recording_gaps > 0) out.push({ text: t("backend.audit.lostSome"), detail: null });
  // aai-app audit.rs `restore_explanation`: a restore at this start removed the newer entries.
  if (data.restored_backup_made_at) out.push({ text: t("backend.audit.restored", { when: formatDateTime(data.restored_backup_made_at) }), detail: null });
  // The backend found something this list does not know yet: show its words rather than nothing.
  if (out.length === 0) return data.problems.map((text) => ({ text, detail: null }));
  return out;
}

localizeTable(OUTCOME, "audit.outcomeKind", ["label"]);
for (const k of Object.keys(ACTOR_KIND_LABEL) as AuditActor["kind"][]) {
  const english = ACTOR_KIND_LABEL[k];
  Object.defineProperty(ACTOR_KIND_LABEL, k, { enumerable: true, configurable: true, get: () => tr(`audit.actor.${k}`, english) });
}
