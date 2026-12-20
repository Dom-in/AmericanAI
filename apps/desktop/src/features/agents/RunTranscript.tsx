import { useQuery } from "@tanstack/react-query";
import { History } from "lucide-react";
import { useMemo, useState, type ReactNode } from "react";
import { LoadProblem } from "@/components/LoadProblem";
import { Badge, Button, Panel, Segmented } from "@/components/ui";
import type { ContentPart, RunDetail } from "@/lib/api";
import { rewindApi, type ArchivedMessage } from "@/lib/api-rewind";
import { formatRelative } from "@/lib/format";
import { plural, t } from "@/lib/i18n";
import { REWIND_KEY, canRewind, sideEffectLabel } from "@/lib/rewind";
import { DENSITIES, buildFlow, loadDensity, saveDensity, type Density, type FlowItem, type StepItem } from "@/lib/run-flow";
import { stepTrace } from "@/lib/run-trace";
import { prettyArguments } from "@/lib/work";
import { RewindDialog } from "./RewindDialog";
import { useRunNotes } from "./RunNotes";
import { RunTraceSummary, StepTraceRow } from "./StepTrace";
import { ToolBlock, ToolGroup } from "./ToolBlock";

interface RunTranscriptProps {
  detail: RunDetail;
  /**
   * Slot for what the owner added at a step (owner notes). Rendered after
   * that step; kept separate so notes can land without touching the flow.
   */
  afterStep?: (step: number) => ReactNode;
}

/**
 * The run as a reading column: what the employee was given, each step's text
 * with its numbers, and its tool calls as quiet blocks that open to their
 * input and output. Repeated one-call steps fold into one row. "Rewind to
 * here" sits on every step but the last. Owner notes sit where the run
 * read them; notes still waiting and the note box follow the flow.
 */
export function RunTranscript({ detail, afterStep }: RunTranscriptProps) {
  const r = detail.run;
  const [target, setTarget] = useState<number | null>(null);
  const [density, setDensity] = useState<Density>(() => loadDensity());
  const flow = useMemo(() => buildFlow(detail.transcript, detail.executions), [detail.transcript, detail.executions]);
  const numbers = useMemo(() => stepTrace(detail), [detail]);
  const notes = useRunNotes(detail);
  const last = flow.reduce((n, i) => (i.kind === "step" ? i.step : i.kind === "group" ? i.steps[i.steps.length - 1]!.step : n), 0);
  const rewindable = canRewind(r) && last > 0;
  const choose = (d: Density) => {
    setDensity(d);
    saveDensity(d);
  };

  const renderStep = (s: StepItem) => (
    <li key={s.index} className="flow-step">
      <div className="flow-head">
        <span className="flow-role">
          {r.employee_name}
          <span className="faint"> · {t("runs.step", { count: s.step })}</span>
        </span>
        {rewindable && s.step < last && (
          <Button size="sm" variant="ghost" icon={History} onClick={() => setTarget(s.step)}>
            {t("rewind.rewindHere")}
          </Button>
        )}
      </div>
      {density !== "summary" && <StepTraceRow numbers={numbers.get(s.step)} />}
      {s.parts.map((part, j) => (
        <PartView key={j} part={part} />
      ))}
      {s.tools.length > 0 &&
        (density === "summary" ? (
          <p className="faint flow-calls">{plural("runView.calls", s.tools.length)}</p>
        ) : (
          <div className="flow-tools">
            {s.tools.map((tool) => (
              <ToolBlock key={tool.id} tool={tool} density={density} />
            ))}
          </div>
        ))}
      {afterStep?.(s.step)}
    </li>
  );

  const renderItem = (item: FlowItem, i: number) => {
    if (item.kind === "step") return renderStep(item);
    if (item.kind === "group") return <ToolGroup key={`g${i}`} group={item} density={density} renderStep={renderStep} />;
    const note = notes.at(item.index);
    if (note) return note;
    return (
      <li key={item.index} className={`flow-message flow-${item.role}`}>
        <div className="flow-head">
          <span className="flow-role">{item.role === "user" ? t("runs.givenToEmployee") : t("runs.tool")}</span>
          {rewindable && item.index === 0 && (
            <Button size="sm" variant="ghost" icon={History} onClick={() => setTarget(0)}>
              {t("rewind.rewindStart")}
            </Button>
          )}
        </div>
        {item.parts.map((part, j) => (
          <PartView key={j} part={part} />
        ))}
      </li>
    );
  };

  return (
    <>
      <Panel
        title={t("runs.transcript")}
        className="run-reading"
        actions={
          <Segmented
            label={t("runView.density")}
            value={density}
            options={DENSITIES.map((d) => ({ value: d, label: t(`runView.density.${d}`) }))}
            onChange={choose}
          />
        }
      >
        {detail.transcript.length === 0 ? <p className="muted">{t("runs.noMessages")}</p> : <ol className="flow">{flow.map(renderItem)}</ol>}
        {notes.tail}
      </Panel>
      <RunTraceSummary detail={detail} steps={numbers} />
      <RewindBranches runId={r.id} />
      {target !== null && <RewindDialog runId={r.id} step={target} onClose={() => setTarget(null)} />}
    </>
  );
}

/** What earlier rewinds cut off: kept, never deleted. */
function RewindBranches({ runId }: { runId: string }) {
  const branches = useQuery({ queryKey: [...REWIND_KEY, "branches", runId], queryFn: () => rewindApi.branches(runId) });
  if (branches.error) return <LoadProblem error={branches.error} title={t("rewind.branchesFailed")} onRetry={() => void branches.refetch()} />;
  if (!branches.data || branches.data.length === 0) return null;
  return (
    <Panel title={t("rewind.branchesTitle")}>
      <ul className="plain-list">
        {[...branches.data].reverse().map((b) => (
          <li key={b.id} className="stack">
            <strong>{t("rewind.branch", { from: b.from_step, to: b.to_step, when: formatRelative(b.at) })}</strong>
            {b.instruction && <p className="muted selectable">{t("rewind.branchInstruction", { text: b.instruction })}</p>}
            {b.not_undone.length > 0 && (
              <p className="row-actions">
                <Badge tone="warn">{plural("rewind.notUndoneCount", b.not_undone.length)}</Badge>
                {b.not_undone.map((x) => (
                  <span key={x.call_id} className="faint">
                    {sideEffectLabel(x.kind)}: <span className="mono">{x.tool}</span>
                  </span>
                ))}
              </p>
            )}
            <details>
              <summary>
                {t("rewind.showBranch")} ({plural("rewind.branchMessages", b.messages.length)})
              </summary>
              <ArchivedMessages messages={b.messages} />
            </details>
          </li>
        ))}
      </ul>
    </Panel>
  );
}

function ArchivedMessages({ messages }: { messages: ArchivedMessage[] }) {
  return (
    <ol className="transcript">
      {messages.map((m) => (
        <li key={m.seq} className={`transcript-${m.message.role}`}>
          {m.message.content.map((part, j) => (
            <PartView key={j} part={part} />
          ))}
        </li>
      ))}
    </ol>
  );
}

export function PartView({ part }: { part: ContentPart }) {
  switch (part.type) {
    case "text":
      return part.text.trim() === "" ? null : <p className="prose selectable">{part.text}</p>;
    case "tool_call":
      return (
        <div className="transcript-tool">
          <span className="faint">{t("runs.calls")}</span> <span className="mono">{part.name}</span>
          <pre className="code-plain selectable">{prettyArguments(part.arguments)}</pre>
        </div>
      );
    case "tool_result":
      return (
        <div className="transcript-tool">
          <span className={part.is_error ? "tone-danger" : "faint"}>{part.is_error ? t("runs.toolError") : t("runs.toolResult")}</span>
          <pre className="code-plain selectable">{part.content}</pre>
        </div>
      );
    case "image":
      return <p className="muted">{t("runs.image", { type: part.media_type })}</p>;
  }
}
