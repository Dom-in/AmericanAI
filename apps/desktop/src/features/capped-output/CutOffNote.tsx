import { TriangleAlert } from "lucide-react";
import type { RunDetail } from "@/lib/api";
import { formatInt } from "@/lib/format";
import { t } from "@/lib/i18n";
import { cutOffAt } from "./logic";
import "./capped-output.css";

/**
 * Under a step whose answer stopped because it reached the most output the
 * request allowed: says so in plain words, so a short or broken answer is
 * not mistaken for a whole one.
 */
export function CutOffNote({ detail, step }: { detail: Pick<RunDetail, "cut_offs">; step: number }) {
  const cut = cutOffAt(detail.cut_offs, step);
  if (!cut) return null;
  return (
    <p className="cut-off-note tone-warn" role="note">
      <TriangleAlert size={14} aria-hidden />
      <span>
        {cut.output_tokens != null ? t("cappedOutput.cutOffAt", { tokens: formatInt(cut.output_tokens) }) : t("cappedOutput.cutOff")}{" "}
        {t("cappedOutput.mayBeIncomplete")}
      </span>
    </p>
  );
}
