import { useMutation, useQueryClient } from "@tanstack/react-query";
import { SaveAsSkillButton } from "./SaveAsSkillButton";
import { ArrowLeft, RotateCw, Users } from "lucide-react";
import { useState } from "react";
import { Link, useParams } from "react-router";
import { AgentStatusMark, RunRow } from "@/components/work";
import { Button, EmptyState, ErrorState, Page, Panel, Skeleton } from "@/components/ui";
import { AGENT_STATUSES, api, type ContentPart, type RunDetail, type RunSummary } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { formatClock, formatDateTime, formatRelative, formatTokens, humanize } from "@/lib/format";
import { useAgentRuns, useEmergencyStop, useRun } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { AGENT_STATUS, handoverReasonText, prettyArguments, runFinished } from "@/lib/work";
import { t } from "@/lib/i18n";

export function AgentsPage() {
  const client = useQueryClient();
  const runs = useAgentRuns(null);
  const stopState = useEmergencyStop();
  const [showKey, setShowKey] = useState(false);
  const stop = useMutation({
    mutationFn: (runId: string) => api.workStop(runId),
    onSuccess: () => void client.invalidateQueries({ queryKey: queryKeys.work }),
    onError: (e) => toast("error", t("runs.stopFailed"), e.message),
  });
  const resume = useMutation({
    mutationFn: api.workResumeWaiting,
    onSuccess: (attempts) => {
      void client.invalidateQueries({ queryKey: queryKeys.work });
      const started = attempts.filter((a) => a.started).length;
      const failed = attempts.filter((a) => !a.started);
      if (attempts.length === 0) toast("info", t("runs.nothingToRetry"), t("runs.noneWaiting"));
      else if (failed.length === 0) toast("success", t("runs.continued", { count: started }));
      else toast("error", t("runs.partlyContinued", { started, failed: failed.length }), failed.map((f) => f.error ?? t("runs.unknownReason")).join(" · "));
    },
    onError: (e) => toast("error", t("runs.retryFailed"), e.message),
  });

  const all = runs.data ?? [];
  const working = all.filter((r) => r.executing);
  const held = all.filter((r) => !r.executing && !runFinished(r.status));
  const finished = all.filter((r) => runFinished(r.status));
  const waitingForModel = held.filter((r) => r.status === "waiting_for_resources");
  const list = (items: RunSummary[]) => (
    <ul className="run-list">
      {items.map((r) => (
        <RunRow key={r.id} run={r} onStop={(run) => stop.mutate(run.id)} stopping={stop.isPending && stop.variables === r.id} />
      ))}
    </ul>
  );

  return (
    <Page
      title={t("runs.title")}
      description={t("runs.description")}
      actions={
        <Button onClick={() => setShowKey((s) => !s)} aria-expanded={showKey}>
          {showKey ? t("runs.hideKey") : t("runs.statusKey")}
        </Button>
      }
    >
      {runs.error && <ErrorState error={runs.error} title={t("runs.loadFailed")} onRetry={() => void runs.refetch()} />}
      {showKey && (
        <Panel title={t("runs.statusMeaning")}>
          <ul className="status-key">
            {AGENT_STATUSES.map((s) => (
              <li key={s}>
                <AgentStatusMark status={s} />
                <span className="muted">{AGENT_STATUS[s].meaning}</span>
              </li>
            ))}
          </ul>
        </Panel>
      )}
      {runs.isPending && (
        <div className="panel">
          <Skeleton lines={4} />
        </div>
      )}
      {runs.data && all.length === 0 && (
        <div className="panel">
          <EmptyState icon={Users} title={t("runs.noRuns")}>
            <p>{t("runs.noRunsBody")}</p>
          </EmptyState>
        </div>
      )}
      {runs.data && all.length > 0 && (
        <>
          <Panel title={t("runs.workingNow", { count: working.length })} flush>
            {working.length === 0 ? <EmptyState compact title={t("runs.nobodyWorking")} /> : list(working)}
          </Panel>
          <Panel
            title={t("runs.heldUp", { count: held.length })}
            flush
            actions={
              waitingForModel.length > 0 ? (
                <Button size="sm" icon={RotateCw} onClick={() => resume.mutate()} busy={resume.isPending} disabled={stopState.data?.engaged} title={stopState.data?.engaged ? t("runs.releaseStopFirst") : undefined}>
                  {t("runs.retryWaiting", { count: waitingForModel.length })}
                </Button>
              ) : undefined
            }
          >
            {held.length === 0 ? (
              <EmptyState compact title={t("runs.nothingHeld")} />
            ) : (
              <>
                {waitingForModel.length > 0 && (
                  <p className="panel-note muted">{t("runs.waitingNote")}</p>
                )}
                {list(held)}
              </>
            )}
          </Panel>
          {finished.length > 0 && (
            <Panel title={t("runs.recentlyFinished")} flush>
              {list(finished)}
            </Panel>
          )}
        </>
      )}
    </Page>
  );
}

// ---- one run ------------------------------------------------------------------

export function RunPage() {
  const { runId } = useParams();
  const run = useRun(runId ?? null);
  const d = run.data;
  return (
    <Page
      title={d ? t("runs.runTitle", { employee: d.run.employee_name, task: d.run.task_title ?? t("runs.runFallback") }) : t("runs.run")}
      description={d ? t("runs.started", { time: formatDateTime(d.run.created_at) }) : undefined}
      actions={
        <>
          {d && d.run.status === "completed" && d.run.task_id && <SaveAsSkillButton runId={d.run.id} />}
          <Link to="/agents" className="btn btn-ghost">
            <ArrowLeft size={14} aria-hidden />
            <span>{t("runs.allRuns")}</span>
          </Link>
        </>
      }
    >
      {run.error && <ErrorState error={run.error} title={t("runs.runLoadFailed")} onRetry={() => void run.refetch()} />}
      {run.isPending && (
        <div className="panel">
          <Skeleton lines={6} />
        </div>
      )}
      {d && <RunBody detail={d} />}
    </Page>
  );
}

function NoteList({ title, items }: { title: string; items: string[] }) {
  if (items.length === 0) return null;
  return (
    <>
      <dt>{title}</dt>
      <dd>
        <ul className="plain-list">
          {items.map((item, i) => (
            <li key={i} className="selectable">
              {item}
            </li>
          ))}
        </ul>
      </dd>
    </>
  );
}

function PartView({ part }: { part: ContentPart }) {
  switch (part.type) {
    case "text":
      return <p className="prose selectable">{part.text}</p>;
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

function RunBody({ detail }: { detail: RunDetail }) {
  const r = detail.run;
  const n = detail.notes;
  return (
    <>
      <section className="panel">
        <div className="panel-body">
          <dl className="dl">
            <dt>{t("runs.status")}</dt>
            <dd>
              <AgentStatusMark status={r.status} /> {r.status_reason && <span className="muted selectable">{r.status_reason}</span>}
            </dd>
            <dt>{t("runs.employee")}</dt>
            <dd>
              <Link to={`/employees/${r.employee_id}`} className="link-btn">
                {r.employee_name}
              </Link>{" "}
              <span className="muted">{r.employee_title}</span>
            </dd>
            <dt>{t("runs.task")}</dt>
            <dd>
              {r.task_id ? (
                <Link to={`/tasks/${r.task_id}`} className="link-btn">
                  {r.task_title ?? t("runs.task")}
                </Link>
              ) : (
                <span className="muted">{t("runs.none")}</span>
              )}
            </dd>
            <dt>{t("runs.model")}</dt>
            <dd>
              {r.current_model ? (
                <>
                  <span className="mono">{r.current_model.model_id}</span> <span className="muted">({r.current_model.provider})</span>
                </>
              ) : (
                <span className="muted">{t("runs.notChosen")}</span>
              )}
              {r.model_switches > 0 && <span className="muted"> · {t("runs.switched", { count: r.model_switches })}</span>}
            </dd>
            <dt>{t("runs.steps")}</dt>
            <dd className="num">{r.steps}</dd>
            <dt>{t("runs.tokens")}</dt>
            <dd className="num">{t("runs.tokensValue", { input: formatTokens(r.input_tokens), output: formatTokens(r.output_tokens) })}</dd>
            <dt>{t("runs.finished")}</dt>
            <dd>{r.finished_at ? formatDateTime(r.finished_at) : <span className="muted">{t("runs.notFinished")}</span>}</dd>
          </dl>
        </div>
      </section>

      <div className="profile-grid">
        <Panel title={t("runs.objective")}>
          <p className="prose selectable">{detail.objective}</p>
        </Panel>
        <Panel title={runFinished(r.status) ? t("runs.result") : t("runs.resultSoFar")}>{detail.result ? <p className="prose selectable">{detail.result}</p> : <p className="muted">{t("runs.nothingHandedIn")}</p>}</Panel>
      </div>

      <Panel title={t("runs.ownNotes")}>
        {n.completed.length + n.decisions.length + n.findings.length + n.files_modified.length + n.blockers.length + n.pending.length === 0 && !n.next_action ? (
          <p className="muted">{t("runs.noNotes")}</p>
        ) : (
          <dl className="dl">
            <NoteList title={t("runs.done")} items={n.completed} />
            <NoteList title={t("runs.decisions")} items={n.decisions} />
            <NoteList title={t("runs.findings")} items={n.findings} />
            <NoteList title={t("runs.filesChanged")} items={n.files_modified} />
            <NoteList title={t("runs.blockers")} items={n.blockers} />
            <NoteList title={t("runs.stillToDo")} items={n.pending} />
            {n.next_action && (
              <>
                <dt>{t("runs.next")}</dt>
                <dd className="selectable">{n.next_action}</dd>
              </>
            )}
          </dl>
        )}
      </Panel>

      {detail.handovers.length > 0 && (
        <Panel title={t("runs.handovers")} flush>
          <ul className="fact-list">
            {detail.handovers.map((h) => (
              <li key={h.at}>
                <span className="selectable">
                  {handoverReasonText(h.reason)}
                  {h.from_model ? ` ${t("runs.wasOn", { model: h.from_model.model_id })}` : ""}
                  {h.next_recommended_action ? ` · ${t("runs.nextAction", { action: h.next_recommended_action })}` : ""}
                </span>
                <span className="faint num">
                  {t("runs.step", { count: h.steps_taken })} · {formatRelative(h.at)}
                </span>
              </li>
            ))}
          </ul>
        </Panel>
      )}

      <Panel title={t("runs.toolCalls")} flush>
        {detail.tool_calls.length === 0 && detail.executions.length === 0 ? (
          <EmptyState compact title={t("runs.noTools")} />
        ) : (
          <ul className="fact-list">
            {detail.tool_calls.map((c) => (
              <li key={c.id}>
                <span className="truncate">
                  <span className="mono">{c.tool}</span> <span className="muted selectable">{c.summary}</span>
                </span>
                <span className="faint">
                  {humanize(c.decision)} · {humanize(c.outcome)}
                  {c.error ? ` · ${c.error}` : ""} · {formatClock(c.at)}
                </span>
              </li>
            ))}
            {detail.executions
              .filter((x) => !detail.tool_calls.some((c) => c.tool === x.tool))
              .map((x) => (
                <li key={x.call_id}>
                  <span className="truncate">
                    <span className="mono">{x.tool}</span> <span className="muted selectable">{x.result?.content ?? ""}</span>
                  </span>
                  <span className="faint">
                    {humanize(x.status)} · {formatClock(x.started_at)}
                  </span>
                </li>
              ))}
          </ul>
        )}
      </Panel>

      <Panel title={t("runs.transcript")}>
        {detail.transcript.length === 0 ? (
          <p className="muted">{t("runs.noMessages")}</p>
        ) : (
          <ol className="transcript">
            {detail.transcript.map((m, i) => (
              <li key={i} className={`transcript-${m.role}`}>
                <div className="transcript-role">{m.role === "user" ? t("runs.givenToEmployee") : m.role === "assistant" ? r.employee_name : t("runs.tool")}</div>
                {m.content.map((part, j) => (
                  <PartView key={j} part={part} />
                ))}
              </li>
            ))}
          </ol>
        )}
      </Panel>
    </>
  );
}
