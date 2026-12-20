import { Check, CircleAlert, Copy, Hand, Loader, Minus } from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { Link } from "react-router";
import { IconButton } from "@/components/ui";
import { copyText } from "@/lib/clipboard";
import { formatLatency } from "@/lib/format";
import { plural, t } from "@/lib/i18n";
import { callTarget, toolMs, toolState, type Density, type GroupItem, type ToolItem, type ToolState } from "@/lib/run-flow";
import { prettyArguments } from "@/lib/work";

const STATE_ICON: Record<ToolState, LucideIcon> = { ok: Check, error: CircleAlert, held: Hand, running: Loader, cancelled: Minus, unknown: Minus };
const STATE_TONE: Record<ToolState, string> = { ok: "tone-ok", error: "tone-danger", held: "tone-warn", running: "faint", cancelled: "faint", unknown: "faint" };

/** One tool call as a quiet block: a one-line summary that opens to its input and output. */
export function ToolBlock({ tool, density }: { tool: ToolItem; density: Density }) {
  const state = toolState(tool);
  const Icon = STATE_ICON[state];
  const target = callTarget(tool.arguments);
  const ms = toolMs(tool);
  const input = prettyArguments(tool.arguments);
  return (
    <details className="tool-block" open={density === "full" || state === "held"} key={density}>
      <summary className="tool-block-summary">
        <Icon size={13} aria-hidden className={STATE_TONE[state]} />
        <span className="mono tool-block-name">{tool.name}</span>
        {target && <span className="muted truncate tool-block-target">{target}</span>}
        <span className="faint tool-block-meta">
          {t(`runView.state.${state}`)}
          {ms !== null && ` · ${formatLatency(ms)}`}
        </span>
      </summary>
      <div className="tool-block-body">
        {state === "held" && (
          <p className="tool-block-held">
            {t("runView.heldBody")}{" "}
            <Link to="/reviews" className="link-btn">
              {t("runView.openInbox")}
            </Link>
          </p>
        )}
        <IoView label={t("runView.input")} copyLabel={t("runView.copyInput")} text={input} />
        {tool.result ? (
          <IoView label={tool.result.is_error ? t("runView.error") : t("runView.output")} copyLabel={t("runView.copyOutput")} text={tool.result.content} danger={tool.result.is_error} />
        ) : (
          <p className="faint">{t("runView.noOutput")}</p>
        )}
      </div>
    </details>
  );
}

function IoView({ label, copyLabel, text, danger }: { label: string; copyLabel: string; text: string; danger?: boolean }) {
  return (
    <div className="tool-io">
      <div className="tool-io-head">
        <span className={danger ? "tone-danger" : "faint"}>{label}</span>
        <IconButton icon={Copy} label={copyLabel} size={13} onClick={() => void copyText(text)} />
      </div>
      <pre className="code-plain selectable">{text}</pre>
    </div>
  );
}

/** Repeated one-call steps of the same tool, folded into one row. */
export function ToolGroup({ group, density, renderStep }: { group: GroupItem; density: Density; renderStep: (step: GroupItem["steps"][number]) => React.ReactNode }) {
  const first = group.steps[0]!.step;
  const last = group.steps[group.steps.length - 1]!.step;
  const errors = group.steps.filter((s) => toolState(s.tools[0]!) === "error").length;
  return (
    <li className="flow-group">
      <details open={density === "full"} key={density}>
        <summary className="tool-block-summary">
          <span className="mono tool-block-name">{group.tool}</span>
          <span className="muted">{t("runView.times", { count: group.steps.length })}</span>
          <span className="faint tool-block-meta">
            {t("runView.stepRange", { from: first, to: last })}
            {errors > 0 && ` · ${plural("runView.errors", errors)}`}
          </span>
        </summary>
        <ol className="flow">{group.steps.map((s) => renderStep(s))}</ol>
      </details>
    </li>
  );
}
