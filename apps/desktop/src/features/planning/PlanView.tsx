import { AlertTriangle, Flag, HelpCircle, ShieldAlert, Users } from "lucide-react";
import { Badge, Panel } from "@/components/ui";
import type { Plan, PlanTask, Revision } from "@/lib/api-planning";
import { SEVERITY_TONE, describeEstimate } from "@/lib/planning";
import { rich } from "@/components/RichText";
import { plural, useT } from "@/lib/i18n";

/** The CEO's plan, read-only: what approving it would create. */
export function PlanView({ revision, names }: { revision: Revision; names: Map<string, string> }) {
  const t = useT();
  const { plan } = revision;
  const titles = new Map(plan.tasks.map((t) => [t.key, t.title]));
  return (
    <>
      <Panel title={plan.project_name}>
        <div className="stack">
          <p className="prose selectable">{plan.summary}</p>
          {plan.assumptions.length > 0 && (
            <>
              <p className="list-label list-label-flush">{t("planning.assumptions")}</p>
              <ul className="plain-list selectable">
                {plan.assumptions.map((a) => (
                  <li key={a}>{a}</li>
                ))}
              </ul>
            </>
          )}
        </div>
      </Panel>

      {plan.milestones.map((m) => {
        const tasks = plan.tasks.filter((task) => task.milestone === m.key);
        return (
          <Panel key={m.key} title={<span className="integrity-line"><Flag size={14} aria-hidden /> {m.title}</span>} flush>
            <div className="panel-body stack">
              {m.description && <p className="prose selectable">{m.description}</p>}
              <p className="list-label list-label-flush">{t("planning.reachedWhen")}</p>
              <ul className="plain-list selectable">
                {m.exit_criteria.map((c) => (
                  <li key={c}>{c}</li>
                ))}
              </ul>
            </div>
            <TaskTable tasks={tasks} titles={titles} names={names} />
          </Panel>
        );
      })}
      {(() => {
        const loose = plan.tasks.filter((task) => !plan.milestones.some((m) => m.key === task.milestone));
        return loose.length > 0 ? (
          <Panel title={t("planning.looseTasks")} flush>
            <TaskTable tasks={loose} titles={titles} names={names} />
          </Panel>
        ) : null;
      })()}

      <PlanConcerns plan={plan} revision={revision} />
    </>
  );
}

function TaskTable({ tasks, titles, names }: { tasks: PlanTask[]; titles: Map<string, string>; names: Map<string, string> }) {
  const t = useT();
  if (tasks.length === 0) return <p className="panel-note muted">{t("planning.noTasksInMilestone")}</p>;
  return (
    <div className="table-wrap">
      <table aria-label={t("planning.tasks")} className="table">
        <thead>
          <tr>
            <th scope="col">{t("planning.col.task")}</th>
            <th scope="col">{t("planning.col.estimate")}</th>
            <th scope="col">{t("planning.col.after")}</th>
            <th scope="col">{t("planning.col.owner")}</th>
          </tr>
        </thead>
        <tbody>
          {tasks.map((task) => (
            <tr key={task.key}>
              <td>
                <details>
                  <summary className="strong-link">{task.title}</summary>
                  <div className="stack selectable">
                    <p className="prose">{task.description}</p>
                    <small className="muted">
                      {t("planning.col.kind")}: {t(`tasks.category.${task.kind}`)} · {t("planning.col.priority")}: {t(`lib.priority.${task.priority}.label`)}
                    </small>
                    <p className="list-label list-label-flush">{t("planning.doneWhen")}</p>
                    <ul className="plain-list">
                      {task.acceptance_criteria.map((c) => (
                        <li key={c}>{c}</li>
                      ))}
                    </ul>
                    {(task.required_skills.length > 0 || task.required_tools.length > 0) && (
                      <div className="chip-row">
                        {task.required_skills.map((s) => (
                          <span key={`s-${s}`} className="tag">{s}</span>
                        ))}
                        {task.required_tools.map((s) => (
                          <span key={`t-${s}`} className="tag">{t("planning.toolTag", { name: s })}</span>
                        ))}
                      </div>
                    )}
                    {task.estimate && <small className="muted">{t("planning.estimateBasis", { basis: task.estimate.basis })}</small>}
                  </div>
                </details>
                {task.needs_human_approval && (
                  <Badge tone="warn" title={task.approval_reason ?? undefined}>
                    {t("planning.needsApproval")}
                  </Badge>
                )}
              </td>
              <td>{describeEstimate(task.estimate)}</td>
              <td>{task.depends_on.length === 0 ? <span className="muted">{t("planning.nothing")}</span> : task.depends_on.map((k) => titles.get(k) ?? k).join(", ")}</td>
              <td>
                {task.suggested_owner?.employee_id ? (
                  names.get(task.suggested_owner.employee_id) ?? <span className="muted">{t("planning.unknownEmployee")}</span>
                ) : task.suggested_owner?.role ? (
                  <span className="muted">{t("planning.roleOwner", { role: task.suggested_owner.role })}</span>
                ) : (
                  <span className="muted">{t("planning.unassigned")}</span>
                )}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function PlanConcerns({ plan, revision }: { plan: Plan; revision: Revision }) {
  const t = useT();
  const critique = revision.critique;
  const findings = critique.outcome === "completed" ? critique.critique.findings : [];
  const hasAny = plan.risks.length + plan.staffing_gaps.length + findings.length + revision.warnings.length > 0 || critique.outcome === "unavailable" || critique.outcome === "skipped";
  if (!hasAny) return null;
  return (
    <Panel title={t("planning.concerns")}>
      <div className="stack selectable">
        {plan.risks.length > 0 && (
          <>
            <p className="list-label list-label-flush integrity-line"><AlertTriangle size={14} aria-hidden /> {t("planning.risks")}</p>
            <ul className="plain-list">
              {plan.risks.map((r) => (
                <li key={r.description}>
                  <Badge tone={SEVERITY_TONE[r.severity]}>{t(`planning.severity.${r.severity}`)}</Badge> {r.description}
                  {r.mitigation && <span className="muted"> {t("planning.mitigation", { text: r.mitigation })}</span>}
                </li>
              ))}
            </ul>
          </>
        )}
        {plan.staffing_gaps.length > 0 && (
          <>
            <p className="list-label list-label-flush integrity-line"><Users size={14} aria-hidden /> {t("planning.staffingGaps")}</p>
            <ul className="plain-list">
              {plan.staffing_gaps.map((g) => (
                <li key={g.skill}>
                  {rich(g.needed_by.length > 0 ? plural("planning.nobodyHasNeeded", g.needed_by.length) : t("planning.nobodyHas"), { skill: <strong>{g.skill}</strong> })} {g.suggestion}
                </li>
              ))}
            </ul>
          </>
        )}
        {critique.outcome === "completed" && findings.length > 0 && (
          <>
            <p className="list-label list-label-flush integrity-line"><HelpCircle size={14} aria-hidden /> {t("planning.ceoReview")}</p>
            <ul className="plain-list">
              {findings.map((f, i) => (
                <li key={`${f.check}-${i}`}>
                  <Badge tone={SEVERITY_TONE[f.severity]}>{t(`planning.severity.${f.severity}`)}</Badge> {f.message}
                </li>
              ))}
            </ul>
          </>
        )}
        {critique.outcome === "unavailable" && <p className="muted">{t("planning.critiqueUnavailable", { reason: critique.reason })}</p>}
        {critique.outcome === "skipped" && <p className="muted">{t("planning.critiqueSkipped", { reason: critique.reason })}</p>}
        {revision.warnings.length > 0 && (
          <>
            <p className="list-label list-label-flush integrity-line"><ShieldAlert size={14} aria-hidden /> {t("planning.warnings")}</p>
            <ul className="plain-list">
              {revision.warnings.map((w, i) => (
                <li key={`${w.code}-${i}`}>
                  {w.subject}: {w.message}
                </li>
              ))}
            </ul>
          </>
        )}
      </div>
    </Panel>
  );
}
