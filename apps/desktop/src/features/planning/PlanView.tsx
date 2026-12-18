import { AlertTriangle, Flag, HelpCircle, ShieldAlert, Users } from "lucide-react";
import { Badge, Panel } from "@/components/ui";
import type { Plan, PlanTask, Revision } from "@/lib/api-planning";
import { plural } from "@/lib/format";
import { SEVERITY_TONE, describeEstimate } from "@/lib/planning";

/** The CEO's plan, read-only: what approving it would create. */
export function PlanView({ revision, names }: { revision: Revision; names: Map<string, string> }) {
  const { plan } = revision;
  const titles = new Map(plan.tasks.map((t) => [t.key, t.title]));
  return (
    <>
      <Panel title={plan.project_name}>
        <div className="stack">
          <p className="prose selectable">{plan.summary}</p>
          {plan.assumptions.length > 0 && (
            <>
              <p className="list-label">Assumptions</p>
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
        const tasks = plan.tasks.filter((t) => t.milestone === m.key);
        return (
          <Panel key={m.key} title={<span className="integrity-line"><Flag size={14} aria-hidden /> {m.title}</span>} flush>
            <div className="panel-body stack">
              {m.description && <p className="prose selectable">{m.description}</p>}
              <p className="list-label list-label-flush">Reached when</p>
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
        const loose = plan.tasks.filter((t) => !plan.milestones.some((m) => m.key === t.milestone));
        return loose.length > 0 ? (
          <Panel title="Tasks outside a milestone" flush>
            <TaskTable tasks={loose} titles={titles} names={names} />
          </Panel>
        ) : null;
      })()}

      <PlanConcerns plan={plan} revision={revision} />
    </>
  );
}

function TaskTable({ tasks, titles, names }: { tasks: PlanTask[]; titles: Map<string, string>; names: Map<string, string> }) {
  if (tasks.length === 0) return <p className="panel-note muted">No tasks in this milestone.</p>;
  return (
    <div className="table-wrap">
      <table className="table">
        <thead>
          <tr>
            <th>Task</th>
            <th>Kind</th>
            <th>Priority</th>
            <th>Estimate</th>
            <th>After</th>
            <th>Suggested owner</th>
          </tr>
        </thead>
        <tbody>
          {tasks.map((t) => (
            <tr key={t.key}>
              <td>
                <details>
                  <summary className="strong-link">{t.title}</summary>
                  <div className="stack selectable">
                    <p className="prose">{t.description}</p>
                    <p className="list-label list-label-flush">Done when</p>
                    <ul className="plain-list">
                      {t.acceptance_criteria.map((c) => (
                        <li key={c}>{c}</li>
                      ))}
                    </ul>
                    {(t.required_skills.length > 0 || t.required_tools.length > 0) && (
                      <div className="chip-row">
                        {t.required_skills.map((s) => (
                          <span key={`s-${s}`} className="tag">{s}</span>
                        ))}
                        {t.required_tools.map((s) => (
                          <span key={`t-${s}`} className="tag">tool: {s}</span>
                        ))}
                      </div>
                    )}
                    {t.estimate && <small className="muted">Estimate basis: {t.estimate.basis}</small>}
                  </div>
                </details>
                {t.needs_human_approval && (
                  <Badge tone="warn" title={t.approval_reason ?? undefined}>
                    Needs your approval to run
                  </Badge>
                )}
              </td>
              <td>{t.kind.replace("_", " ")}</td>
              <td>{t.priority}</td>
              <td>{describeEstimate(t.estimate)}</td>
              <td>{t.depends_on.length === 0 ? <span className="muted">Nothing</span> : t.depends_on.map((k) => titles.get(k) ?? k).join(", ")}</td>
              <td>
                {t.suggested_owner?.employee_id ? (
                  names.get(t.suggested_owner.employee_id) ?? <span className="muted">Unknown employee</span>
                ) : t.suggested_owner?.role ? (
                  <span className="muted">A {t.suggested_owner.role}</span>
                ) : (
                  <span className="muted">Unassigned</span>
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
  const critique = revision.critique;
  const findings = critique.outcome === "completed" ? critique.critique.findings : [];
  const hasAny = plan.risks.length + plan.staffing_gaps.length + findings.length + revision.warnings.length > 0 || critique.outcome === "unavailable";
  if (!hasAny) return null;
  return (
    <Panel title="Things to weigh before approving">
      <div className="stack selectable">
        {plan.risks.length > 0 && (
          <>
            <p className="list-label list-label-flush integrity-line"><AlertTriangle size={14} aria-hidden /> Risks</p>
            <ul className="plain-list">
              {plan.risks.map((r) => (
                <li key={r.description}>
                  <Badge tone={SEVERITY_TONE[r.severity]}>{r.severity}</Badge> {r.description}
                  {r.mitigation && <span className="muted"> Mitigation: {r.mitigation}</span>}
                </li>
              ))}
            </ul>
          </>
        )}
        {plan.staffing_gaps.length > 0 && (
          <>
            <p className="list-label list-label-flush integrity-line"><Users size={14} aria-hidden /> Staffing gaps</p>
            <ul className="plain-list">
              {plan.staffing_gaps.map((g) => (
                <li key={g.skill}>
                  Nobody has <strong>{g.skill}</strong>{g.needed_by.length > 0 && ` (needed by ${plural(g.needed_by.length, "task")})`}. {g.suggestion}
                </li>
              ))}
            </ul>
          </>
        )}
        {critique.outcome === "completed" && findings.length > 0 && (
          <>
            <p className="list-label list-label-flush integrity-line"><HelpCircle size={14} aria-hidden /> The CEO's own review of this draft</p>
            <ul className="plain-list">
              {findings.map((f, i) => (
                <li key={`${f.check}-${i}`}>
                  <Badge tone={SEVERITY_TONE[f.severity]}>{f.severity}</Badge> {f.message}
                </li>
              ))}
            </ul>
          </>
        )}
        {critique.outcome === "unavailable" && <p className="muted">The self-review pass did not produce a usable result: {critique.reason}</p>}
        {revision.warnings.length > 0 && (
          <>
            <p className="list-label list-label-flush integrity-line"><ShieldAlert size={14} aria-hidden /> Checks the plan did not fully pass</p>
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
