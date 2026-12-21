/** "Auto set up" result: the proposed chain as a diff against the current one, with a reason per step. */
import { Button, cx } from "@/components/ui";
import { localizeFields, useT } from "@/lib/i18n";
import { modelReason } from "@/lib/modelReasons";
import { describeStep, diffHasChanges, type DiffEntry, type DiffKind } from "./logic";
import type { ModelOption } from "./types";

const KIND_LABEL: Record<DiffKind, string> = {
  same: "Unchanged",
  changed: "Changed",
  added: "Added",
  removed: "Removed",
  moved: "Moved",
};
localizeFields(KIND_LABEL, "fallbackBlocks.diff", ["same", "changed", "added", "removed", "moved"]);

interface ProposalPanelProps {
  diff: readonly DiffEntry[];
  summary: string | null;
  models: readonly ModelOption[];
  onAccept: () => void;
  onReject: () => void;
}

export function ProposalPanel({ diff, summary, models, onAccept, onReject }: ProposalPanelProps) {
  const t = useT();
  const changed = diffHasChanges(diff);
  return (
    <section className="fb-proposal" aria-labelledby="fb-proposal-title">
      <header className="fb-proposal-head">
        <h3 id="fb-proposal-title">{t("fallbackBlocks.proposedChain")}</h3>
        {summary && <p className="fb-muted">{modelReason(summary)}</p>}
      </header>
      {!changed && <p className="fb-muted">{t("fallbackBlocks.proposalSame")}</p>}
      <ol className="fb-diff">
        {diff.map((d, i) => {
          const step = d.after ?? d.before;
          if (!step) return null;
          return (
            <li key={`${step.id}-${i}`} className={cx("fb-diff-row", `fb-diff-${d.kind}`)}>
              <span className="fb-diff-kind">{KIND_LABEL[d.kind]}</span>
              <div className="fb-diff-text">
                <span className="fb-diff-step">{describeStep(step, models)}</span>
                {d.changes.length > 0 && <span className="fb-diff-changes">{d.changes.join("; ")}</span>}
                {d.reason && <span className="fb-diff-reason">{modelReason(d.reason)}</span>}
              </div>
            </li>
          );
        })}
      </ol>
      <footer className="fb-proposal-foot">
        <Button variant="ghost" onClick={onReject}>
          {t("fallbackBlocks.keepMine")}
        </Button>
        <Button variant="primary" onClick={onAccept} disabled={!changed}>
          {t("fallbackBlocks.useProposed")}
        </Button>
      </footer>
    </section>
  );
}
