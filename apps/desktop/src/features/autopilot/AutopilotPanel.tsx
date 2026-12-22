import { useIsMutating, useMutation, useQueryClient } from "@tanstack/react-query";
import { Rocket, Square } from "lucide-react";
import { useState, type FormEvent } from "react";
import { Link, useNavigate } from "react-router";
import { Button, ErrorState, Field, Panel, Section, Status } from "@/components/ui";
import { autopilotApi, DEFAULT_MAX_HIRES, MAX_HIRES_CEILING, type AutopilotProgress, type AutopilotReport, type AutopilotState } from "@/lib/api-autopilot";
import { backendLine } from "@/lib/backendText";
import { queryKeys } from "@/lib/events";
import { formatRelative } from "@/lib/format";
import { useAutopilots } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { plural, useT } from "@/lib/i18n";
import type { WorkTone } from "@/lib/work";

export const AUTOPILOT_START_KEY = ["autopilot", "start"] as const;

const TONE: Record<AutopilotState, WorkTone> = {
  needs_answers: "warn",
  plan_failed: "danger",
  running: "accent",
  stopped: "neutral",
  finished: "ok",
};

/** What the person typed in the hires box: the number, or null when it is not a whole number from 0 to the ceiling. */
export function parseHires(text: string): number | null {
  const trimmed = text.trim();
  if (!/^\d+$/.test(trimmed)) return null;
  const value = Number(trimmed);
  return value <= MAX_HIRES_CEILING ? value : null;
}

/** One goal to the boss, and the company's goals on autopilot. */
export function AutopilotPanel({ companyId }: { companyId: string }) {
  return (
    <>
      <GoalForm companyId={companyId} />
      <AutopilotList companyId={companyId} />
    </>
  );
}

function GoalForm({ companyId }: { companyId: string }) {
  const t = useT();
  const client = useQueryClient();
  const navigate = useNavigate();
  const [goal, setGoal] = useState("");
  const [hiresText, setHiresText] = useState(String(DEFAULT_MAX_HIRES));
  const hires = parseHires(hiresText);
  const [submitted, setSubmitted] = useState(false);
  const [result, setResult] = useState<AutopilotReport | null>(null);
  const working = useIsMutating({ mutationKey: AUTOPILOT_START_KEY }) > 0;
  const start = useMutation({
    mutationKey: AUTOPILOT_START_KEY,
    mutationFn: ({ text, maxHires }: { text: string; maxHires: number }) => autopilotApi.start(companyId, text, maxHires),
    onSuccess: (report) => {
      setGoal("");
      setHiresText(String(DEFAULT_MAX_HIRES));
      setSubmitted(false);
      if (report.state === "needs_answers") {
        toast("info", t("autopilot.needsAnswersToast"), t("autopilot.needsAnswersBody"));
        navigate(`/planning/${report.session.id}`);
      } else if (report.state === "plan_failed") {
        toast("error", t("autopilot.planFailedToast"), report.session.failure_reason ? backendLine(report.session.failure_reason) : undefined);
        navigate(`/planning/${report.session.id}`);
      } else {
        setResult(report);
        toast("success", t("autopilot.startedToast"), plural("autopilot.startedBody", report.started.length));
      }
    },
    onSettled: () => void client.invalidateQueries({ queryKey: queryKeys.tasks }),
  });

  const submit = (e: FormEvent) => {
    e.preventDefault();
    setSubmitted(true);
    const text = goal.trim();
    if (text && hires !== null) start.mutate({ text, maxHires: hires });
  };

  return (
    <Panel title={t("autopilot.title")}>
      <form className="form" onSubmit={submit}>
        <p className="muted">{t("autopilot.intro")}</p>
        <Field label={t("autopilot.goalLabel")} hint={t("autopilot.goalHint")} error={submitted && !goal.trim() ? t("autopilot.goalRequired") : null}>
          {(p) => <textarea className="textarea" rows={4} value={goal} onChange={(e) => setGoal(e.target.value)} placeholder={t("autopilot.goalPlaceholder")} disabled={working} {...p} />}
        </Field>
        <Field label={t("autopilot.hiresLabel")} hint={t("autopilot.hiresHint", { max: MAX_HIRES_CEILING })} error={hires === null ? t("autopilot.hiresInvalid", { max: MAX_HIRES_CEILING }) : null}>
          {(p) => <input className="input" type="number" min={0} max={MAX_HIRES_CEILING} step={1} value={hiresText} onChange={(e) => setHiresText(e.target.value)} disabled={working} {...p} />}
        </Field>
        <p className="faint">{t("autopilot.safety")}</p>
        {start.error && <ErrorState error={start.error} title={t("autopilot.startFailed")} compact />}
        <div className="toolbar">
          {working && <span className="muted">{t("autopilot.workingNote")}</span>}
          <span className="toolbar-spacer" />
          <Button variant="primary" type="submit" icon={Rocket} busy={working} disabled={working}>
            {t("autopilot.start")}
          </Button>
        </div>
      </form>
      {result && <ReportView report={result} onClose={() => setResult(null)} />}
    </Panel>
  );
}

/** What one start did: who was hired, what is left for the owner, what started. */
export function ReportView({ report, onClose }: { report: AutopilotReport; onClose?: () => void }) {
  const t = useT();
  const hired = report.hires.filter((h) => !h.reused);
  const reused = report.hires.filter((h) => h.reused);
  return (
    <div className="form" role="status">
      <p className="list-label list-label-flush">{t("autopilot.reportTitle")}</p>
      <ul className="plain-list">
        {hired.map((h) => (
          <li key={`${h.employee_id}-${h.skill}`}>
            {t("autopilot.hired", { name: h.employee_name, job: h.job_title, skill: h.skill, model: h.model ?? "" })}
          </li>
        ))}
        {reused.map((h) => (
          <li key={`${h.employee_id}-${h.skill}`}>{t("autopilot.reused", { name: h.employee_name, skill: h.skill })}</li>
        ))}
        {report.hires.length === 0 && <li>{t(report.gaps_left.length > 0 ? "autopilot.nobodyHired" : "autopilot.noHires")}</li>}
        <li>{plural("autopilot.startedBody", report.started.length)}</li>
      </ul>
      {report.gaps_left.length > 0 && (
        <>
          <p className="list-label list-label-flush">{t("autopilot.gapsTitle")}</p>
          <ul className="plain-list">
            {report.gaps_left.map((g) => (
              <li key={g.skill}>{t("autopilot.gap", { skill: g.skill, reason: backendLine(g.reason) })}</li>
            ))}
          </ul>
        </>
      )}
      {report.not_started.length > 0 && (
        <>
          <p className="list-label list-label-flush">{t("autopilot.notStartedTitle")}</p>
          <ul className="plain-list">
            {report.not_started.map((n) => (
              <li key={n.task_id}>{t("autopilot.notStarted", { title: n.title, reason: backendLine(n.reason) })}</li>
            ))}
          </ul>
        </>
      )}
      <div className="toolbar">
        {report.project_id && (
          <Link className="btn btn-secondary" to={`/projects/${report.project_id}`}>
            {t("autopilot.openProject")}
          </Link>
        )}
        <span className="toolbar-spacer" />
        {onClose && <Button onClick={onClose}>{t("autopilot.dismiss")}</Button>}
      </div>
    </div>
  );
}

function AutopilotList({ companyId }: { companyId: string }) {
  const t = useT();
  const list = useAutopilots(companyId);
  if (list.error) return <ErrorState error={list.error} title={t("autopilot.listFailed")} onRetry={() => void list.refetch()} />;
  const rows = list.data ?? [];
  if (rows.length === 0) return null;
  return (
    <Section title={t("autopilot.listTitle")} count={rows.length}>
      <div className="stack">
        {rows.map((r) => (
          <AutopilotRow key={r.project_id} row={r} />
        ))}
      </div>
    </Section>
  );
}

function AutopilotRow({ row }: { row: AutopilotProgress }) {
  const t = useT();
  const client = useQueryClient();
  const stop = useMutation({
    mutationFn: () => autopilotApi.stop(row.project_id),
    onSuccess: () => toast("success", t("autopilot.stoppedToast"), t("autopilot.stoppedBody")),
    onSettled: () => void client.invalidateQueries({ queryKey: queryKeys.autopilot(row.company_id) }),
  });
  // The plan is already applied: handing it over again hires nobody and only switches autopilot on.
  const resume = useMutation({
    mutationFn: () => autopilotApi.handOver(row.session_id, 0),
    onSuccess: () => toast("success", t("autopilot.resumedToast")),
    onSettled: () => {
      void client.invalidateQueries({ queryKey: queryKeys.autopilot(row.company_id) });
      void client.invalidateQueries({ queryKey: queryKeys.tasks });
    },
  });
  return (
    <Panel>
      <div className="cell-stack">
        <div className="toolbar">
          <Link to={`/projects/${row.project_id}`} className="strong-link truncate">
            {row.goal}
          </Link>
          <span className="toolbar-spacer" />
          <Status tone={TONE[row.state]}>{t(`autopilot.state.${row.state}`)}</Status>
        </div>
        <small className="muted">
          {t("autopilot.progress", { done: row.tasks_done, total: row.tasks_total, working: row.tasks_working, waiting: row.tasks_waiting })}
          {row.tasks_failed > 0 && ` · ${plural("autopilot.failed", row.tasks_failed)}`}
        </small>
        {row.hires.some((h) => !h.reused) && (
          <small className="faint">
            {t("autopilot.hiredList", {
              names: row.hires
                .filter((h) => !h.reused)
                .map((h) => h.employee_name)
                .join(", "),
            })}
          </small>
        )}
        <div className="toolbar">
          <small className="faint">{row.finished_at ? t("autopilot.finishedAt", { when: formatRelative(row.finished_at) }) : t("autopilot.startedAt", { when: formatRelative(row.started_at) })}</small>
          <span className="toolbar-spacer" />
          <Link className="btn btn-sm btn-ghost" to={`/planning/${row.session_id}`}>
            {t("autopilot.openPlan")}
          </Link>
          {row.state === "running" && (
            <Button size="sm" variant="danger-quiet" icon={Square} onClick={() => stop.mutate()} busy={stop.isPending} title={t("autopilot.stopHint")}>
              {t("autopilot.stop")}
            </Button>
          )}
          {row.state === "stopped" && (
            <Button size="sm" icon={Rocket} onClick={() => resume.mutate()} busy={resume.isPending} title={t("autopilot.resumeHint")}>
              {t("autopilot.resume")}
            </Button>
          )}
        </div>
        {stop.error && <ErrorState error={stop.error} title={t("autopilot.stopFailed")} compact />}
        {resume.error && <ErrorState error={resume.error} title={t("autopilot.resumeFailed")} compact />}
      </div>
    </Panel>
  );
}
