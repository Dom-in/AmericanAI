import { useMutation, useQueryClient } from "@tanstack/react-query";
import { CircleAlert, CircleCheck, Circle, Pause, Play, SlidersHorizontal, Square } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router";
import { ConfirmDialog } from "@/components/Dialog";
import { LoadProblem } from "@/components/LoadProblem";
import { Button, Status } from "@/components/ui";
import { outcomesApi, type CriterionView, type OutcomeCheckIn, type OutcomeLimits, type OutcomeStart, type OutcomeView } from "@/lib/api-outcomes";
import { formatUnits } from "@/lib/budget";
import { formatDate, formatDateTime, formatRelative } from "@/lib/format";
import { formatList, plural, useT } from "@/lib/i18n";
import { ASK_FIRST, SITUATION_TONE, nextStep, outcomesKey, situationOf } from "@/lib/outcomes";
import { LimitsDialog } from "./LimitsDialog";

type Step = { kind: "start" | "pause" | "resume" | "stop" } | { kind: "limits"; limits: OutcomeLimits };

function run(id: string, step: Step): Promise<OutcomeView | OutcomeStart> {
  return step.kind === "limits" ? outcomesApi.limits(id, step.limits) : outcomesApi[step.kind](id);
}

const CRITERION_ICON = { met: CircleCheck, no_proof: Circle, failing: CircleAlert } as const;

/** One job: what is proven, what it cost, and the one next step. */
export function OutcomeCard({ job }: { job: OutcomeView }) {
  const t = useT();
  const client = useQueryClient();
  const [editing, setEditing] = useState(false);
  const [stopping, setStopping] = useState(false);
  const [notStarted, setNotStarted] = useState<string | null>(null);
  const act = useMutation({
    mutationFn: (step: Step) => run(job.id, step),
    onSuccess: (answer) => setNotStarted("not_started" in answer ? answer.not_started : null),
    onSettled: () => void client.invalidateQueries({ queryKey: outcomesKey(job.company_id) }),
  });
  const situation = situationOf(job);
  const next = nextStep(job);
  const ended = job.status === "done" || job.status === "stopped";
  const spent = formatUnits("money", job.spent_micros);
  const cap = formatUnits("money", job.cap_micros);
  return (
    <li className="outcome">
      <header className="outcome-head">
        <h3 className="outcome-title">{job.task_id ? <Link to={`/tasks/${job.task_id}`}>{job.result}</Link> : job.result}</h3>
        <Status tone={SITUATION_TONE[situation]}>{t(`outcomes.situation.${situation}`)}</Status>
      </header>
      <p className="outcome-facts">
        <span>{job.employee_name}</span>
        <span title={formatDateTime(job.deadline)}>{t("outcomes.due", { date: formatDate(job.deadline) })}</span>
        <span>{t("outcomes.spent", { spent, cap })}</span>
      </p>
      {job.unpriced_requests > 0 && <p className="field-hint">{plural("outcomes.unpriced", job.unpriced_requests)}</p>}
      <div>
        <p className="outcome-met">{t("outcomes.met", { met: job.met, total: job.total })}</p>
        <ul className="outcome-criteria">
          {job.criteria_state.map((c, i) => (
            <Criterion key={i} criterion={c} />
          ))}
        </ul>
      </div>
      {job.status === "active" && job.limit_hit && <p className="outcome-note">{job.limit_hit}</p>}
      {notStarted && !job.working && <p className="outcome-note">{t("outcomes.notStarted", { reason: notStarted })}</p>}
      {act.error && <LoadProblem compact error={act.error} title={t("outcomes.actionFailed")} />}
      {!ended && (
        <div className="outcome-actions">
          {next === "start" && (
            <Button variant="primary" icon={Play} busy={act.isPending} onClick={() => act.mutate({ kind: "start" })}>
              {t("outcomes.start")}
            </Button>
          )}
          {next === "continue" && (
            <Button variant="primary" icon={Play} busy={act.isPending} onClick={() => act.mutate({ kind: "resume" })}>
              {t("outcomes.continue")}
            </Button>
          )}
          {next === "review" && (
            <Link to="/reviews" className="btn btn-primary">
              <span>{plural("outcomes.answer", job.waiting_approvals)}</span>
            </Link>
          )}
          <Button variant={next === "limits" ? "primary" : "ghost"} icon={SlidersHorizontal} disabled={act.isPending} onClick={() => setEditing(true)}>
            {t("outcomes.changeLimits")}
          </Button>
          {job.status === "active" && (
            <Button variant="ghost" icon={Pause} disabled={act.isPending} onClick={() => act.mutate({ kind: "pause" })}>
              {t("outcomes.pause")}
            </Button>
          )}
          <Button variant="danger-quiet" icon={Square} disabled={act.isPending} onClick={() => setStopping(true)}>
            {t("outcomes.stop")}
          </Button>
        </div>
      )}
      {job.status === "draft" && <p className="field-hint">{t("outcomes.startHint", { cap })}</p>}
      <details className="outcome-more">
        <summary>{t("outcomes.rules")}</summary>
        <Rules job={job} />
      </details>
      {editing && (
        <LimitsDialog
          job={job}
          onClose={() => setEditing(false)}
          onSave={(limits) => {
            setEditing(false);
            act.mutate({ kind: "limits", limits });
          }}
        />
      )}
      <ConfirmDialog
        open={stopping}
        danger
        title={t("outcomes.stopTitle")}
        confirmLabel={t("outcomes.stop")}
        onClose={() => setStopping(false)}
        onConfirm={() => {
          setStopping(false);
          act.mutate({ kind: "stop" });
        }}
      >
        <p>{t("outcomes.stopBody")}</p>
      </ConfirmDialog>
    </li>
  );
}

function Criterion({ criterion }: { criterion: CriterionView }) {
  const t = useT();
  const Icon = CRITERION_ICON[criterion.state];
  return (
    <li className={`outcome-criterion is-${criterion.state}`}>
      <Icon size={16} aria-hidden />
      <span>
        {criterion.text} <small className="faint">{t(`outcomes.criterion.${criterion.state}`)}</small>
        {criterion.proof.map((p, i) => (
          <small key={i} className="outcome-proof">
            {p.description}
            {p.reference && ` (${p.reference})`}
          </small>
        ))}
      </span>
    </li>
  );
}

function Rules({ job }: { job: OutcomeView }) {
  const t = useT();
  const asks = ASK_FIRST.filter((a) => job.must_ask.includes(a)).map((a) => t(`outcomes.ask.${a}`));
  return (
    <div className="outcome-rules">
      <p>{asks.length > 0 ? t("outcomes.asksFirst", { list: formatList(asks) }) : t("outcomes.asksNothing")}</p>
      <p>{t("outcomes.alone")}</p>
      <p>
        {t("outcomes.field.checkIn")}: {job.check_in_hours === null ? t("outcomes.checkIn.none") : t("outcomes.checkIn.every", { hours: job.check_in_hours })}
      </p>
      {job.check_ins.length > 0 && (
        <>
          <h4 className="field-label">{t("outcomes.checkIns")}</h4>
          <ul className="outcome-checkins">
            {job.check_ins.map((c) => (
              <CheckInRow key={c.at} entry={c} />
            ))}
          </ul>
        </>
      )}
    </div>
  );
}

function CheckInRow({ entry }: { entry: OutcomeCheckIn }) {
  const t = useT();
  return (
    <li>
      <time dateTime={entry.at} title={formatDateTime(entry.at)} className="faint">
        {formatRelative(entry.at)}
      </time>{" "}
      {t("outcomes.met", { met: entry.met, total: entry.total })}, {formatUnits("money", entry.spent_micros)}
      {entry.kind !== "routine" && ` · ${t(`outcomes.checkInKind.${entry.kind}`)}`}
    </li>
  );
}
