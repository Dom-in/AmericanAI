/** Presentation and query building for the audit log viewer. Pure, unit tested. */
import type { AnchorStatus, AuditActor, AuditOutcomeKind, AuditQuery } from "./api-audit";
import type { WorkTone } from "./work";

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

/** Who acted, with a name when one is known. Unknown ids are shown, never guessed. */
export function actorLabel(actor: AuditActor, employeeName: (id: string) => string | undefined): string {
  if (actor.kind === "system") return "System";
  if (actor.kind === "employee" && actor.id) return employeeName(actor.id) ?? `AI employee ${shortId(actor.id)}`;
  return actor.id ? `${ACTOR_KIND_LABEL[actor.kind]} ${shortId(actor.id)}` : ACTOR_KIND_LABEL[actor.kind];
}

export function shortId(id: string): string {
  return id.length > 8 ? id.slice(-8) : id;
}

export function describeAnchor(anchor: AnchorStatus): string {
  if (typeof anchor === "object") return `${anchor.behind} newest ${anchor.behind === 1 ? "entry is" : "entries are"} not yet anchored`;
  return { current: "Anchored", missing: "Anchor missing", empty: "No entries yet" }[anchor];
}
