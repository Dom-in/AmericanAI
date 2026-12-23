import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { RawDetail } from "@/components/BackendReason";
import { Button, Panel } from "@/components/ui";
import { extAgentsApi, type ExtAgentView, type ExtApproval } from "@/lib/api-ext-agents";
import { queryKeys } from "@/lib/events";
import { formatRelative } from "@/lib/format";
import { t } from "@/lib/i18n";
import { useCompanies, useOrgView } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { appName } from "./logic";
import { launchKind, launchWarnings } from "./waitingLaunches";
import "./external-agents.css";

const TEXT = { first: "externalAgents.launchFirst", chat: "externalAgents.launchChat", once: "externalAgents.launchOnce" } as const;

/** One question as the owner reads it: who, which app, what a yes means. */
export function LaunchQuestion({ question: q, name, company, app, agent, onAnswer, busy }: { question: ExtApproval; name: string; company: string; app: string; agent?: Pick<ExtAgentView, "file_work" | "warnings">; onAnswer: (yes: boolean) => void; busy: boolean | null }) {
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
      {launchWarnings(q, agent).map((w) => (
        <p key={w} className={w === "launchOutside" || w === "launchLimited" ? undefined : "tone-warn"}>
          {t(`externalAgents.${w}`, { app })}
        </p>
      ))}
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

/** The company and the app a question is about, by name. */
function useNames(q: ExtApproval) {
  const companies = useCompanies();
  const agents = useQuery({ queryKey: queryKeys.extAgents, queryFn: extAgentsApi.list });
  const agent = agents.data?.find((a) => a.spec.id === q.spec_id);
  return { company: companies.data?.find((c) => c.id === q.company_id)?.name ?? "", app: agent ? appName(agent.spec.display_name, agent.preset) : q.spec_id, agent };
}

function Row({ question: q }: { question: ExtApproval }) {
  const client = useQueryClient();
  const names = useNames(q);
  const org = useOrgView(q.company_id, true);
  const decide = useMutation({
    mutationFn: (yes: boolean) => extAgentsApi.decide(q.id, yes),
    onSettled: () => {
      for (const queryKey of [queryKeys.approvals, queryKeys.extAgents, queryKeys.tasks, queryKeys.work]) void client.invalidateQueries({ queryKey });
    },
    onError: (e: Error) => toast("error", t("externalAgents.decideFailed"), e),
  });
  return (
    <LaunchQuestion
      question={q}
      name={org.data?.employees.find((r) => r.employee.id === q.employee_id)?.employee.name ?? t("externalAgents.launchSomeone")}
      {...names}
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

function RefusedRow({ refused: q }: { refused: ExtApproval }) {
  const client = useQueryClient();
  const { company, app } = useNames(q);
  const again = useMutation({
    mutationFn: () => extAgentsApi.askAgain(q.id),
    onSettled: () => void client.invalidateQueries({ queryKey: queryKeys.approvals }),
    onError: (e: Error) => toast("error", t("externalAgents.askAgainFailed"), e),
  });
  return (
    <li className="ext-agent">
      <p>{t(launchKind(q) === "chat" ? "externalAgents.refusedChat" : "externalAgents.refusedFirst", { company, app })}</p>
      <div className="ext-agent-actions">
        <Button size="sm" onClick={() => again.mutate()} busy={again.isPending}>
          {t("externalAgents.askAgain")}
        </Button>
      </div>
    </li>
  );
}

/** What the owner said no to, each with the way to be asked again. */
export function RefusedLaunches({ refused }: { refused: readonly ExtApproval[] }) {
  if (refused.length === 0) return null;
  return (
    <Panel title={t("externalAgents.refused")}>
      <ul className="ext-agent-list">
        {refused.map((q) => (
          <RefusedRow key={q.id} refused={q} />
        ))}
      </ul>
    </Panel>
  );
}
