import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, RotateCw, Users } from "lucide-react";
import { useState } from "react";
import { Link, useParams } from "react-router";
import { AgentStatusMark, RunRow } from "@/components/work";
import { Button, EmptyState, ErrorState, Page, Panel, Skeleton } from "@/components/ui";
import { AGENT_STATUSES, api, type ContentPart, type RunDetail, type RunSummary } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { formatClock, formatDateTime, formatRelative, formatTokens, humanize, plural } from "@/lib/format";
import { useAgentRuns, useEmergencyStop, useRun } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { AGENT_STATUS, handoverReasonText, prettyArguments, runFinished } from "@/lib/work";

export function AgentsPage() {
  const client = useQueryClient();
  const runs = useAgentRuns(null);
  const stopState = useEmergencyStop();
  const [showKey, setShowKey] = useState(false);
  const stop = useMutation({
    mutationFn: (runId: string) => api.workStop(runId),
    onSuccess: () => void client.invalidateQueries({ queryKey: queryKeys.work }),
    onError: (e) => toast("error", "The run could not be stopped", e.message),
  });
  const resume = useMutation({
    mutationFn: api.workResumeWaiting,
    onSuccess: (attempts) => {
      void client.invalidateQueries({ queryKey: queryKeys.work });
      const started = attempts.filter((a) => a.started).length;
      const failed = attempts.filter((a) => !a.started);
      if (attempts.length === 0) toast("info", "Nothing to retry", "No run is waiting for a model.");
      else if (failed.length === 0) toast("success", `${plural(started, "run")} continued`);
      else toast("error", `${started} continued, ${failed.length} could not`, failed.map((f) => f.error ?? "unknown reason").join(" · "));
    },
    onError: (e) => toast("error", "Waiting runs could not be retried", e.message),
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
      title="Agents"
      description="Every run across your companies: who is working, on which model, and who is held up and why."
      actions={
        <Button onClick={() => setShowKey((s) => !s)} aria-expanded={showKey}>
          {showKey ? "Hide status key" : "Status key"}
        </Button>
      }
    >
      {runs.error && <ErrorState error={runs.error} title="Runs could not be loaded" onRetry={() => void runs.refetch()} />}
      {showKey && (
        <Panel title="What each status means">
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
          <EmptyState icon={Users} title="No runs yet">
            <p>A run is one employee working on one task. Open a task and choose Start work to begin one.</p>
          </EmptyState>
        </div>
      )}
      {runs.data && all.length > 0 && (
        <>
          <Panel title={`Working now · ${working.length}`} flush>
            {working.length === 0 ? <EmptyState compact title="Nobody is working right now" /> : list(working)}
          </Panel>
          <Panel
            title={`Held up · ${held.length}`}
            flush
            actions={
              waitingForModel.length > 0 ? (
                <Button size="sm" icon={RotateCw} onClick={() => resume.mutate()} busy={resume.isPending} disabled={stopState.data?.engaged} title={stopState.data?.engaged ? "Release the emergency stop first" : undefined}>
                  Retry {plural(waitingForModel.length, "run")} waiting for a model
                </Button>
              ) : undefined
            }
          >
            {held.length === 0 ? (
              <EmptyState compact title="Nothing is held up" />
            ) : (
              <>
                {waitingForModel.length > 0 && (
                  <p className="panel-note muted">Runs waiting for a model are retried automatically when an account becomes usable again. Retry now if you have just fixed an account.</p>
                )}
                {list(held)}
              </>
            )}
          </Panel>
          {finished.length > 0 && (
            <Panel title="Recently finished" flush>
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
      title={d ? `${d.run.employee_name}: ${d.run.task_title ?? "run"}` : "Run"}
      description={d ? `Started ${formatDateTime(d.run.created_at)}` : undefined}
      actions={
        <Link to="/agents" className="btn btn-ghost">
          <ArrowLeft size={14} aria-hidden />
          <span>All runs</span>
        </Link>
      }
    >
      {run.error && <ErrorState error={run.error} title="This run could not be loaded" onRetry={() => void run.refetch()} />}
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
          <span className="faint">Calls</span> <span className="mono">{part.name}</span>
          <pre className="code-plain selectable">{prettyArguments(part.arguments)}</pre>
        </div>
      );
    case "tool_result":
      return (
        <div className="transcript-tool">
          <span className={part.is_error ? "tone-danger" : "faint"}>{part.is_error ? "Tool error" : "Tool result"}</span>
          <pre className="code-plain selectable">{part.content}</pre>
        </div>
      );
    case "image":
      return <p className="muted">[image, {part.media_type}]</p>;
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
            <dt>Status</dt>
            <dd>
              <AgentStatusMark status={r.status} /> {r.status_reason && <span className="muted selectable">{r.status_reason}</span>}
            </dd>
            <dt>Employee</dt>
            <dd>
              <Link to={`/employees/${r.employee_id}`} className="link-btn">
                {r.employee_name}
              </Link>{" "}
              <span className="muted">{r.employee_title}</span>
            </dd>
            <dt>Task</dt>
            <dd>
              {r.task_id ? (
                <Link to={`/tasks/${r.task_id}`} className="link-btn">
                  {r.task_title ?? "Task"}
                </Link>
              ) : (
                <span className="muted">None</span>
              )}
            </dd>
            <dt>Model</dt>
            <dd>
              {r.current_model ? (
                <>
                  <span className="mono">{r.current_model.model_id}</span> <span className="muted">({r.current_model.provider})</span>
                </>
              ) : (
                <span className="muted">Not chosen yet</span>
              )}
              {r.model_switches > 0 && <span className="muted"> · switched {plural(r.model_switches, "time")}</span>}
            </dd>
            <dt>Steps</dt>
            <dd className="num">{r.steps}</dd>
            <dt>Tokens</dt>
            <dd className="num">
              {formatTokens(r.input_tokens)} in · {formatTokens(r.output_tokens)} out, as reported by the provider
            </dd>
            <dt>Finished</dt>
            <dd>{r.finished_at ? formatDateTime(r.finished_at) : <span className="muted">Not finished</span>}</dd>
          </dl>
        </div>
      </section>

      <div className="profile-grid">
        <Panel title="Objective">
          <p className="prose selectable">{detail.objective}</p>
        </Panel>
        <Panel title={runFinished(r.status) ? "Result" : "Result so far"}>{detail.result ? <p className="prose selectable">{detail.result}</p> : <p className="muted">Nothing handed in yet.</p>}</Panel>
      </div>

      <Panel title="The employee's own notes">
        {n.completed.length + n.decisions.length + n.findings.length + n.files_modified.length + n.blockers.length + n.pending.length === 0 && !n.next_action ? (
          <p className="muted">No notes recorded. Notes are what the employee reports about its own progress; they are claims, not verified evidence.</p>
        ) : (
          <dl className="dl">
            <NoteList title="Done" items={n.completed} />
            <NoteList title="Decisions" items={n.decisions} />
            <NoteList title="Findings" items={n.findings} />
            <NoteList title="Files changed" items={n.files_modified} />
            <NoteList title="Blockers" items={n.blockers} />
            <NoteList title="Still to do" items={n.pending} />
            {n.next_action && (
              <>
                <dt>Next</dt>
                <dd className="selectable">{n.next_action}</dd>
              </>
            )}
          </dl>
        )}
      </Panel>

      {detail.handovers.length > 0 && (
        <Panel title="Model switches and handovers" flush>
          <ul className="fact-list">
            {detail.handovers.map((h) => (
              <li key={h.at}>
                <span className="selectable">
                  {handoverReasonText(h.reason)}
                  {h.from_model ? ` (was on ${h.from_model.model_id})` : ""}
                  {h.next_recommended_action ? ` · next: ${h.next_recommended_action}` : ""}
                </span>
                <span className="faint num">
                  step {h.steps_taken} · {formatRelative(h.at)}
                </span>
              </li>
            ))}
          </ul>
        </Panel>
      )}

      <Panel title="Tool calls" flush>
        {detail.tool_calls.length === 0 && detail.executions.length === 0 ? (
          <EmptyState compact title="No tools were used" />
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

      <Panel title="Transcript">
        {detail.transcript.length === 0 ? (
          <p className="muted">The run has not exchanged any messages with a model yet.</p>
        ) : (
          <ol className="transcript">
            {detail.transcript.map((m, i) => (
              <li key={i} className={`transcript-${m.role}`}>
                <div className="transcript-role">{m.role === "user" ? "Given to the employee" : m.role === "assistant" ? r.employee_name : "Tool"}</div>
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
