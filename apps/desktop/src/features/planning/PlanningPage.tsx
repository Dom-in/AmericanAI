import { useIsMutating, useMutation, useQueryClient } from "@tanstack/react-query";
import { Compass, Send } from "lucide-react";
import { useState, type FormEvent } from "react";
import { Link, useNavigate } from "react-router";
import { CompanyGate, CompanyPicker } from "@/components/work";
import { Button, EmptyState, ErrorState, Field, Page, Panel, Skeleton, Status } from "@/components/ui";
import { planningApi } from "@/lib/api-planning";
import { queryKeys } from "@/lib/events";
import { formatRelative, plural } from "@/lib/format";
import { SESSION_STATUS, latestRevision, sortSessions } from "@/lib/planning";
import { usePlanningSessions } from "@/lib/queries";
import { toast } from "@/lib/toast";

export const PLAN_START_KEY = ["planning", "start"] as const;

export function PlanningPage() {
  return (
    <Page
      wide
      title="Planning"
      description="Give the CEO an objective. It drafts a plan from your company's real roster and open work; nothing is created until you approve it."
      actions={<CompanyPicker />}
    >
      <CompanyGate>{(companyId) => <PlanningBody companyId={companyId} />}</CompanyGate>
    </Page>
  );
}

function PlanningBody({ companyId }: { companyId: string }) {
  const sessions = usePlanningSessions(companyId);
  const navigate = useNavigate();
  const rows = sortSessions(sessions.data ?? []);
  return (
    <>
      <ObjectiveForm companyId={companyId} />
      {sessions.error && <ErrorState error={sessions.error} title="Planning sessions could not be loaded" onRetry={() => void sessions.refetch()} />}
      <Panel title="Plans" flush>
        {sessions.isPending ? (
          <Skeleton lines={3} />
        ) : rows.length === 0 ? (
          <EmptyState icon={Compass} title="No plans yet" compact>
            <p>Write an objective above. The CEO's draft appears here for your review.</p>
          </EmptyState>
        ) : (
          <div className="table-wrap">
            <table className="table">
              <thead>
                <tr>
                  <th>Objective</th>
                  <th>Status</th>
                  <th>Draft</th>
                  <th>Updated</th>
                </tr>
              </thead>
              <tbody>
                {rows.map((s) => {
                  const rev = latestRevision(s);
                  return (
                    <tr key={s.id} className="is-clickable" onClick={() => navigate(`/planning/${s.id}`)}>
                      <td>
                        <div className="cell-stack">
                          <Link to={`/planning/${s.id}`} className="strong-link truncate" onClick={(e) => e.stopPropagation()}>
                            {rev ? rev.plan.project_name : s.objective}
                          </Link>
                          {rev && <small className="truncate">{s.objective}</small>}
                        </div>
                      </td>
                      <td>
                        <Status tone={SESSION_STATUS[s.status].tone}>{SESSION_STATUS[s.status].label}</Status>
                      </td>
                      <td>{rev ? `Revision ${rev.number} · ${plural(rev.plan.tasks.length, "task")}` : <span className="muted">No draft yet</span>}</td>
                      <td className="faint">{formatRelative(s.updated_at)}</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
      </Panel>
    </>
  );
}

function ObjectiveForm({ companyId }: { companyId: string }) {
  const client = useQueryClient();
  const navigate = useNavigate();
  const [objective, setObjective] = useState("");
  const [submitted, setSubmitted] = useState(false);
  const drafting = useIsMutating({ mutationKey: PLAN_START_KEY }) > 0;
  const start = useMutation({
    mutationKey: PLAN_START_KEY,
    mutationFn: (text: string) => planningApi.start(companyId, text),
    onSuccess: (session) => {
      if (session.status === "failed") toast("error", "The CEO could not draft a plan", session.failure_reason ?? "See the session for details.");
      else toast("success", "The CEO's draft is ready", "Review it before anything is created.");
    },
    // Errors (no CEO, emergency stop, refused) show inline; a failed session above is a normal outcome.
    onSettled: () => void client.invalidateQueries({ queryKey: queryKeys.tasks }),
  });

  const submit = (e: FormEvent) => {
    e.preventDefault();
    setSubmitted(true);
    const text = objective.trim();
    if (!text) return;
    start.mutate(text, {
      onSuccess: (session) => {
        setObjective("");
        setSubmitted(false);
        navigate(`/planning/${session.id}`);
      },
    });
  };

  return (
    <Panel title="New objective">
      <form className="form" onSubmit={submit}>
        <Field
          label="What should the company achieve?"
          hint="Be specific about the outcome. The CEO may come back with questions before the plan is ready."
          error={submitted && !objective.trim() ? "Write the objective first." : null}
        >
          {(p) => <textarea className="textarea" rows={3} value={objective} onChange={(e) => setObjective(e.target.value)} disabled={drafting} {...p} />}
        </Field>
        {start.error && <ErrorState error={start.error} title="The CEO could not start planning" compact />}
        <div className="toolbar">
          {drafting && <span className="muted">The CEO is drafting. This uses your AI accounts and can take a minute or more; you can leave this screen.</span>}
          <span className="toolbar-spacer" />
          <Button variant="primary" type="submit" icon={Send} busy={drafting} disabled={drafting}>
            Ask the CEO for a plan
          </Button>
        </div>
      </form>
    </Panel>
  );
}
