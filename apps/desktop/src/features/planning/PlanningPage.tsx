import { useIsMutating, useMutation, useQueryClient } from "@tanstack/react-query";
import { Send } from "lucide-react";
import { useState, type FormEvent } from "react";
import { Link, useNavigate } from "react-router";
import { CompanyGate, CompanyPicker } from "@/components/work";
import { Button, ErrorState, Field, Page, Panel, Section, Skeleton, Status } from "@/components/ui";
import { planningApi } from "@/lib/api-planning";
import { AutopilotPanel } from "@/features/autopilot/AutopilotPanel";
import { queryKeys } from "@/lib/events";
import { backendLine } from "@/lib/backendText";
import { formatRelative } from "@/lib/format";
import { SESSION_STATUS, latestRevision, sortSessions } from "@/lib/planning";
import { usePlanningSessions } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { plural, useT } from "@/lib/i18n";

export const PLAN_START_KEY = ["planning", "start"] as const;

export function PlanningPage() {
  const t = useT();
  return (
    <Page
      wide
      title={t("planning.title")}
      description={t("planning.description")}
      actions={<CompanyPicker />}
    >
      <CompanyGate>{(companyId) => <PlanningBody companyId={companyId} />}</CompanyGate>
    </Page>
  );
}

function PlanningBody({ companyId }: { companyId: string }) {
  const t = useT();
  const sessions = usePlanningSessions(companyId);
  const navigate = useNavigate();
  const rows = sortSessions(sessions.data ?? []);
  return (
    <>
      <AutopilotPanel companyId={companyId} />
      <ObjectiveForm companyId={companyId} />
      {sessions.error && <ErrorState error={sessions.error} title={t("planning.sessionsLoadFailed")} onRetry={() => void sessions.refetch()} />}
      {sessions.isPending && <Skeleton lines={3} />}
      {rows.length > 0 && (
        <Section title={t("planning.plans")} className="task-list">
          <div className="table-wrap">
            <table aria-label={t("planning.plans")} className="table">
              <thead>
                <tr>
                  <th scope="col">{t("planning.col.objective")}</th>
                  <th scope="col">{t("planning.col.status")}</th>
                  <th scope="col">{t("planning.col.draft")}</th>
                  <th scope="col">{t("planning.col.updated")}</th>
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
                      <td>{rev ? plural("planning.revisionTasks", rev.plan.tasks.length, { number: rev.number }) : <span className="muted">{t("planning.noDraftYet")}</span>}</td>
                      <td className="faint">{formatRelative(s.updated_at)}</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        </Section>
      )}
    </>
  );
}

function ObjectiveForm({ companyId }: { companyId: string }) {
  const t = useT();
  const client = useQueryClient();
  const navigate = useNavigate();
  const [objective, setObjective] = useState("");
  const [submitted, setSubmitted] = useState(false);
  const drafting = useIsMutating({ mutationKey: PLAN_START_KEY }) > 0;
  const start = useMutation({
    mutationKey: PLAN_START_KEY,
    mutationFn: (text: string) => planningApi.start(companyId, text),
    onSuccess: (session) => {
      if (session.status === "failed") toast("error", t("planning.startFailedToast"), session.failure_reason ? backendLine(session.failure_reason) : t("planning.seeSession"));
      else toast("success", t("planning.draftReady"), t("planning.draftReadyBody"));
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
    <Panel title={t("autopilot.reviewFirst")}>
      <form className="form" onSubmit={submit}>
        <Field
          label={t("planning.objectiveLabel")}
          hint={t("planning.objectiveHint")}
          error={submitted && !objective.trim() ? t("planning.objectiveRequired") : null}
        >
          {(p) => <textarea className="textarea" rows={3} value={objective} onChange={(e) => setObjective(e.target.value)} placeholder={t("planning.objectivePlaceholder")} disabled={drafting} {...p} />}
        </Field>
        {start.error && <ErrorState error={start.error} title={t("planning.startFailed")} compact />}
        <div className="toolbar">
          {drafting && <span className="muted">{t("planning.draftingNote")}</span>}
          <span className="toolbar-spacer" />
          <Button variant="primary" type="submit" icon={Send} busy={drafting} disabled={drafting}>
            {t("planning.askForPlan")}
          </Button>
        </div>
      </form>
    </Panel>
  );
}
