/** Presentation of automations and their runs. Pure, so it is unit tested. */
import type { RunStatus, StepStatus, WorkflowStats } from "./api-automations";
import { localizeFields, localizeTable, plural, t } from "./i18n";
import type { WorkTone as Tone } from "./work";

export const RUN_STATUS: Record<RunStatus, { label: string; tone: Tone }> = {
  queued: { label: "Queued", tone: "neutral" },
  running: { label: "Running", tone: "accent" },
  waiting_approval: { label: "Waiting for you", tone: "warn" },
  waiting_event: { label: "Waiting for an event", tone: "neutral" },
  sleeping: { label: "Waiting", tone: "neutral" },
  needs_verification: { label: "Needs a check", tone: "warn" },
  succeeded: { label: "Succeeded", tone: "ok" },
  succeeded_silently: { label: "Nothing to report", tone: "ok" },
  failed: { label: "Failed", tone: "danger" },
  cancelled: { label: "Cancelled", tone: "neutral" },
};

localizeTable(RUN_STATUS, "records.auto.run", ["label"]);

export const STEP_STATUS: Record<StepStatus, string> = {
  running: "Running",
  retrying: "Retrying",
  sleeping: "Waiting",
  waiting_event: "Waiting for an event",
  waiting_approval: "Waiting for you",
  interrupted: "Interrupted",
  succeeded: "Succeeded",
  failed: "Failed",
  timed_out: "Timed out",
  rejected: "Rejected",
};
localizeFields(STEP_STATUS, "records.auto.step", Object.keys(STEP_STATUS) as StepStatus[]);

const FINISHED: readonly RunStatus[] = ["succeeded", "succeeded_silently", "failed", "cancelled"];

export function isFinished(status: RunStatus): boolean {
  return FINISHED.includes(status);
}

/** The owner's IANA time zone, so "09:00" in a starter means nine where they are. */
export function ownTimeZone(): string | null {
  try {
    return Intl.DateTimeFormat().resolvedOptions().timeZone || null;
  } catch {
    return null;
  }
}

/** Counts from stored runs, in words; `null` when it never ran. */
export function runCountsText(stats: Pick<WorkflowStats, "total" | "by_status">): string | null {
  if (stats.total === 0) return null;
  const ok = (stats.by_status.succeeded ?? 0) + (stats.by_status.succeeded_silently ?? 0);
  const failed = stats.by_status.failed ?? 0;
  const parts = [plural("records.auto.count.runs", stats.total), plural("records.auto.count.ok", ok)];
  if (failed > 0) parts.push(plural("records.auto.count.failed", failed));
  return parts.join(" · ");
}

/** Who started a run, in words. */
export function triggeredBy(kind: "schedule" | "event" | "webhook" | "manual", actor: string | null): string {
  switch (kind) {
    case "schedule":
      return t("records.auto.by.schedule");
    case "event":
      return t("records.auto.by.event");
    case "webhook":
      return t("records.auto.by.webhook");
    case "manual":
      return actor?.startsWith("user:") ? t("records.auto.by.you") : t("records.auto.by.manual");
  }
}
