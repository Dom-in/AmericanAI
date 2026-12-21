import { Button, IconButton, Status } from "@/components/ui";
import { X } from "lucide-react";
import type { FileChange, RestoreRecord } from "@/lib/api-undo";
import { backendLine } from "@/lib/backendText";
import { t } from "@/lib/i18n";
import { OUTCOME_TONE, outcomeLabel, restoreSummaryText, shownPath, summarizeRestore } from "@/lib/undo";

/** What the last restore did, file by file; a file left alone can be overwritten after a second confirmation. */
export function RestoreResult({ records, files, onForce, onDismiss }: { records: RestoreRecord[]; files: FileChange[]; onForce: (file: FileChange) => void; onDismiss: () => void }) {
  const summary = summarizeRestore(records);
  return (
    <div className={`undo-result note note-${summary.tone === "danger" ? "warn" : "accent"}`} role="status">
      <div className="stack">
        <strong>{restoreSummaryText(summary)}</strong>
        <ul className="plain-list">
          {records
            .filter((r) => r.outcome === "conflict" || r.outcome === "failed")
            .map((r) => {
              const change = files.find((f) => f.file.path === r.path);
              return (
                <li key={r.id} className="file-line">
                  <Status tone={OUTCOME_TONE[r.outcome]}>{outcomeLabel(r.outcome)}</Status>
                  <span className="mono selectable" title={r.path}>{shownPath(r.rel_path)}</span>
                  {r.outcome === "failed" && r.detail && <span className="faint selectable">{backendLine(r.detail)}</span>}
                  {r.outcome === "conflict" && change && (
                    <Button size="sm" variant="danger-quiet" onClick={() => onForce(change)}>
                      {t("undo.overwrite")}
                    </Button>
                  )}
                </li>
              );
            })}
        </ul>
      </div>
      <IconButton icon={X} label={t("undo.dismiss")} onClick={onDismiss} />
    </div>
  );
}
