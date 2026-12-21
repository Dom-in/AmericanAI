import { Check, CircleAlert, Copy, Hand, Layers, Loader, Minus, type LucideIcon } from "lucide-react";
import type { ReactNode } from "react";
import { Link } from "react-router";
import { IconButton } from "@/components/ui";
import { toolText } from "@/lib/api-knowledge";
import { copyText } from "@/lib/clipboard";
import { formatLatency } from "@/lib/format";
import { plural, t } from "@/lib/i18n";
import { callTarget, toolMs, toolState, type Density, type GroupItem, type StepItem, type ToolItem, type ToolState } from "@/lib/run-flow";
import { prettyArguments } from "@/lib/work";
import { WorkLine } from "./WorkLine";

const STATE_ICON: Record<ToolState, LucideIcon> = { ok: Check, error: CircleAlert, held: Hand, running: Loader, cancelled: Minus, unknown: Minus };
const STATE_TONE: Record<ToolState, string> = { ok: "tone-ok", error: "tone-danger", held: "tone-warn", running: "faint", cancelled: "faint", unknown: "faint" };

/** One tool call as a quiet line that opens to its input and output. A held call starts open. */
export function ToolBlock({ tool, density = "normal" }: { tool: ToolItem; density?: Density }) {
  const state = toolState(tool);
  const target = callTarget(tool.arguments);
  const ms = toolMs(tool);
  return (
    <WorkLine
      key={density}
      icon={STATE_ICON[state]}
      iconClass={STATE_TONE[state]}
      open={density === "full" || state === "held"}
      meta={
        <>
          {t(`runView.state.${state}`)}
          {ms !== null && ` · ${formatLatency(ms)}`}
        </>
      }
      body={
        <>
          {state === "held" && (
            <p className="tool-held">
              {t("runView.heldBody")}{" "}
              <Link to="/reviews" className="link-btn">
                {t("runView.openInbox")}
              </Link>
            </p>
          )}
          <IoView label={t("runView.input")} copyLabel={t("runView.copyInput")} text={prettyArguments(tool.arguments)} />
          {tool.result ? (
            <IoView label={tool.result.is_error ? t("runView.error") : t("runView.output")} copyLabel={t("runView.copyOutput")} text={toolText(tool.result.content)} danger={tool.result.is_error} />
          ) : (
            <p className="faint">{t("runView.noOutput")}</p>
          )}
        </>
      }
    >
      <span className="mono">{tool.name}</span>
      {target && <span className="muted"> {target}</span>}
    </WorkLine>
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

/** Repeated one-call steps of the same tool, folded into one line. A flow list item. */
export function ToolGroup({ group, density = "normal", renderStep }: { group: GroupItem; density?: Density; renderStep: (step: StepItem) => ReactNode }) {
  const first = group.steps[0]!.step;
  const last = group.steps[group.steps.length - 1]!.step;
  const errors = group.steps.filter((s) => toolState(s.tools[0]!) === "error").length;
  // A call waiting for the owner must be seen without opening the group.
  const held = group.steps.some((s) => toolState(s.tools[0]!) === "held");
  return (
    <li className="flow-tools">
      <WorkLine
        key={density}
        icon={Layers}
        open={density === "full" || held}
        meta={
          <>
            {t("runView.stepRange", { from: first, to: last })}
            {errors > 0 && ` · ${plural("runView.errors", errors)}`}
          </>
        }
        body={<ol className="flow">{group.steps.map((s) => renderStep(s))}</ol>}
      >
        <span className="mono">{group.tool}</span> <span className="muted">{t("runView.times", { count: group.steps.length })}</span>
      </WorkLine>
    </li>
  );
}
