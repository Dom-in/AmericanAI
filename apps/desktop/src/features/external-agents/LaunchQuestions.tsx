import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { RawDetail } from "@/components/BackendReason";
import { Button, Panel } from "@/components/ui";
import { extAgentsApi, type ExtApproval } from "@/lib/api-ext-agents";
import { queryKeys } from "@/lib/events";
import { formatRelative } from "@/lib/format";
import { t } from "@/lib/i18n";
import { useCompanies, useOrgView } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { appName } from "./logic";
import { launchKind } from "./waitingLaunches";
import "./external-agents.css";

const TEXT = { first: "externalAgents.launchFirst", chat: "externalAgents.launchChat", once: "externalAgents.launchOnce" } as const;

/** One question as the owner reads it: who, which app, what a yes means. */
export function LaunchQuestion({ question: q, name, company, app, onAnswer, busy }: { question: ExtApproval; name: string; company: string; app: string; onAnswer: (yes: boolean) => void; busy: boolean | null }) {
  return (
    <li className="ext-agent">
      <div className="ext-agent-head">
        <strong>{t("externalAgents.launchTitle", { name, app })}</strong>
        <span className="muted">{formatRelative(q.created_at)}</span>
      </div>
      <p>
        {t(TEXT[launchKind(q)], { company, app })}
        <RawDetail detail={q.reason} />
      </p>
      <div className="ext-agent-actions">
        <Button size="sm" variant="primary" onClick={() => onAnswer(true)} busy={busy === true}>
          {t("externalAgents.approve")}
        </Button>
        <Button size="sm" onClick={() => onAnswer(false)} busy={busy === false}>
          {t("externalAgents.reject")}
        </Button>
      </div>
    </li>
  );
}

function Row({ question: q }: { question: ExtApproval }) {
  const client = useQueryClient();
  const companies = useCompanies();
  const org = useOrgView(q.company_id, true);
  const agents = useQuery({ queryKey: queryKeys.extAgents, queryFn: extAgentsApi.list });
  const decide = useMutation({
    mutationFn: (yes: boolean) => extAgentsApi.decide(q.id, yes),
    onSettled: () => {
      for (const queryKey of [queryKeys.approvals, queryKeys.extAgents, queryKeys.tasks, queryKeys.work]) void client.invalidateQueries({ queryKey });
    },
    onError: (e: Error) => toast("error", t("externalAgents.decideFailed"), e),
  });
  const spec = agents.data?.find((a) => a.spec.id === q.spec_id)?.spec;
  return (
    <LaunchQuestion
      question={q}
      name={org.data?.employees.find((r) => r.employee.id === q.employee_id)?.employee.name ?? t("externalAgents.launchSomeone")}
      company={companies.data?.find((c) => c.id === q.company_id)?.name ?? ""}
      app={spec ? appName(spec.display_name) : q.spec_id}
      onAnswer={(yes) => decide.mutate(yes)}
      busy={decide.isPending ? decide.variables : null}
    />
  );
}

/** The questions with yes and no; nothing when there are none. The same command and checks everywhere. */
export function LaunchQuestions({ questions }: { questions: readonly ExtApproval[] }) {
  if (questions.length === 0) return null;
  return (
    <Panel title={t("externalAgents.waiting")}>
      <ul className="ext-agent-list">
        {questions.map((q) => (
          <Row key={q.id} question={q} />
        ))}
      </ul>
    </Panel>
  );
}
