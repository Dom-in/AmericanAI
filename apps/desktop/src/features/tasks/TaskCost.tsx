import { useQuery } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { costApi } from "@/lib/api-cost";
import { costKeys, meterView, previewView } from "@/lib/cost";
import { Disclosure } from "@/components/Disclosure";
import { cx } from "@/components/ui";
import { t } from "@/lib/i18n";

/** The estimate before a run: the price, and the AI once one is chosen. Where the figures come from opens on request. Rows of a `<dl>`. */
export function CostEstimateRows({ taskId }: { taskId: string }) {
  const q = useQuery({ queryKey: costKeys.preview(taskId), queryFn: () => costApi.preview(taskId) });
  if (q.error) return <Row label={t("taskCost.estimate")}><span className="muted">{t("taskCost.loadFailed")}</span></Row>;
  if (!q.data) return null;
  const v = previewView(q.data);
  return (
    <>
      <Row label={t("taskCost.estimate")}>
        <div className="cell-stack">
          <span className={cx(v.hasFigure ? "num" : "muted")}>{v.estimate}</span>
          <Disclosure inline title={t("ui.details")}>
            {v.model ? <span className="faint">{v.price}</span> : v.noModel && <span className="faint">{v.noModel}</span>}
            <span className="faint">{v.basis}</span>
            {v.hasFigure && <span className="faint">{t("taskCost.cacheNote")}</span>}
          </Disclosure>
        </div>
      </Row>
      {v.model && <Row label={t("taskCost.model")}>{v.model}</Row>}
    </>
  );
}

/** Spent so far, and the spending limit when there is one. Token figures open on request. Rows of a `<dl>`; refreshed by every recorded model request. */
export function SpendRows({ taskId }: { taskId: string }) {
  const q = useQuery({ queryKey: costKeys.meter(taskId), queryFn: () => costApi.meter(taskId) });
  if (q.error) return <Row label={t("taskCost.spent")}><span className="muted">{t("taskCost.loadFailed")}</span></Row>;
  if (!q.data) return null;
  const v = meterView(q.data);
  return (
    <>
      <Row label={t("taskCost.spent")}>
        <div className="cell-stack">
          <span className={cx("num", v.partlyUnknown && "tone-warn")}>{v.spent}</span>
          {(v.tokens || v.notes.length > 0) && (
            <Disclosure inline title={t("ui.details")}>
              {v.tokens && <span className="faint">{v.tokens}</span>}
              {v.notes.length > 0 && <span className="faint">{v.notes.join(" · ")}</span>}
            </Disclosure>
          )}
        </div>
      </Row>
      {v.cap && (
        <Row label={t("taskCost.cap")}>
          <div className="cell-stack">
            <span className={cx("num", `tone-${v.capTone}`)}>{v.cap}</span>
            {v.warning && <span className="tone-warn">{t("taskCost.capWarning")}</span>}
            <span className="faint">{t("taskCost.capScopeNote")}</span>
          </div>
        </Row>
      )}
    </>
  );
}

/** Compact spent / cap for a board card while the task is being worked on. */
export function SpendChip({ taskId }: { taskId: string }) {
  const q = useQuery({ queryKey: costKeys.meter(taskId), queryFn: () => costApi.meter(taskId) });
  if (!q.data) return null;
  const v = meterView(q.data);
  const label = t("taskCost.meterLabel", { spent: v.spent });
  return (
    <span className={cx("agent-status", (v.warning || v.partlyUnknown) && "agent-status-warn")} title={v.cap ? `${label} · ${v.cap}` : label}>
      <span className="num">{v.capPct === null ? v.spent : t("taskCost.chip", { spent: v.spent, pct: v.capPct })}</span>
    </span>
  );
}

function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <>
      <dt>{label}</dt>
      <dd>{children}</dd>
    </>
  );
}
