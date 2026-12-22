/** On a task's page: who carries the task on while its agent app is at its usage limit, and until when. */
import type { HandoverView } from "@/lib/api-ext-agents";
import { useT } from "@/lib/i18n";
import { costText, handoverLine } from "./logic";
import "./limit-backup.css";

export function HandoverLine({ handover }: { handover: HandoverView | null | undefined }) {
  const t = useT();
  if (!handover) return null;
  return (
    <p className="limit-backup-line" role="status">
      <span>{handoverLine(handover)}</span> <span className="limit-backup-note">{t("limitBackup.costIs", { cost: costText(handover.cost) })}</span>
    </p>
  );
}
