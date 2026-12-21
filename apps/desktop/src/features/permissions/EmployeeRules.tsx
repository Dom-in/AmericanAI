/**
 * What one employee does alone, asks for and may never do. The answers come from the gatekeeper
 * that decides the real actions (aai-app unasked); nothing is worked out here.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AppWindow, Coins, FileDown, FilePen, FileText, GitPullRequest, Globe, ListChecks, MessageSquare, SquareTerminal, UserPlus, Wrench, type LucideIcon } from "lucide-react";
import { useState } from "react";
import { Link, useSearchParams } from "react-router";
import { Disclosure } from "@/components/Disclosure";
import { LoadProblem, failText } from "@/components/LoadProblem";
import { ApplySelect, Button, EmptyState, Field, Panel, Skeleton, Status } from "@/components/ui";
import { api, type ApprovalPolicy } from "@/lib/api";
import { unaskedApi, type GroupAnswer, type LineAnswer, type RuleGroup, type UnaskedView } from "@/lib/api-unasked";
import { queryKeys } from "@/lib/events";
import { GRANTS_KEY } from "@/lib/grants";
import { t } from "@/lib/i18n";
import { useCompanies, useOrgView } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { ChangeAbilitiesDialog } from "./ChangeAbilitiesDialog";
import { ANSWER_TONE, POLICIES, byAnswer, exportTexts, lineText, ruleChoices } from "./rules";

const ICONS: Record<RuleGroup | "money", LucideIcon> = {
  files_read: FileText,
  files_change: FilePen,
  programs: SquareTerminal,
  internet: Globe,
  messages: MessageSquare,
  git: GitPullRequest,
  money: Coins,
  apps: AppWindow,
  own_work: ListChecks,
  other: Wrench,
};

export function EmployeeRules({ companyId }: { companyId: string }) {
  const [params, setParams] = useSearchParams();
  const org = useOrgView(companyId, false);
  const people = (org.data?.employees ?? []).map((r) => r.employee);
  const wanted = params.get("employee");
  const chosen = people.find((e) => e.id === wanted) ?? people[0];
  const save = useMutation({
    mutationFn: () => unaskedApi.save(companyId, exportTexts()),
    onSuccess: (file) => {
      if (file) toast("success", t("saveAs.saved", { name: file.name }));
    },
    onError: (e) => toast("error", t("unasked.saveFailed"), failText(e)),
  });

  return (
    <Panel
      title={t("unasked.title")}
      actions={
        chosen && (
          <Button size="sm" variant="ghost" icon={FileDown} busy={save.isPending} onClick={() => save.mutate()}>
            {t("unasked.save")}
          </Button>
        )
      }
    >
      {org.error ? (
        <LoadProblem error={org.error} title={t("unasked.loadFailed")} onRetry={() => void org.refetch()} />
      ) : org.isPending ? (
        <Skeleton lines={5} />
      ) : !chosen ? (
        <EmptyState
          icon={UserPlus}
          title={t("unasked.noEmployees")}
          actions={
            <Link to="/employees" className="btn btn-primary">
              <span>{t("unasked.hire")}</span>
            </Link>
          }
        >
          <p>{t("unasked.noEmployeesBody")}</p>
        </EmptyState>
      ) : (
        <div className="stack">
          <div className="rule-employee">
            <Field label={t("unasked.employee")}>
              {(p) => (
                <select
                  className="select"
                  value={chosen.id}
                  onChange={(e) =>
                    setParams(
                      (old) => {
                        old.set("employee", e.target.value);
                        return old;
                      },
                      { replace: true },
                    )
                  }
                  {...p}
                >
                  {people.map((e) => (
                    <option key={e.id} value={e.id}>
                      {e.name}
                    </option>
                  ))}
                </select>
              )}
            </Field>
          </div>
          <Rules key={chosen.id} employeeId={chosen.id} />
        </div>
      )}
    </Panel>
  );
}

function Rules({ employeeId }: { employeeId: string }) {
  const [changing, setChanging] = useState<RuleGroup | null>(null);
  const view = useQuery({ queryKey: [...GRANTS_KEY, "unasked", employeeId], queryFn: () => unaskedApi.view(employeeId) });
  if (view.error) return <LoadProblem error={view.error} title={t("unasked.loadFailed")} onRetry={() => void view.refetch()} />;
  if (!view.data) return <Skeleton lines={6} />;
  const v = view.data;
  const group = v.groups.find((g) => g.group === changing);
  const list = <RuleList view={v} onChange={setChanging} />;
  return (
    <>
      <Notices view={v} />
      {v.outside_agent ? <Disclosure title={t("unasked.outsideList", { name: v.name, agent: v.outside_agent.name })}>{list}</Disclosure> : list}
      <OwnRule view={v} />
      <AskSetting view={v} />
      <Disclosure inline title={t("unasked.notesTitle")}>
        <ul className="rule-notes">
          <li>{t("unasked.noteAutomation")}</li>
          <li>{t("unasked.notePlan")}</li>
          <li>{t("unasked.noteJob")}</li>
          <li>{t("unasked.noteSkill")}</li>
        </ul>
      </Disclosure>
      <p className="faint">{t("unasked.about")}</p>
      {group && <ChangeAbilitiesDialog view={v} group={group} onClose={() => setChanging(null)} />}
    </>
  );
}

function Notices({ view: v }: { view: UnaskedView }) {
  return (
    <>
      {v.outside_agent && (
        <div className="rule-outside">
          <h3>{t("unasked.outsideTitle", { name: v.name, agent: v.outside_agent.name })}</h3>
          <p>{t("unasked.outsideBody", { agent: v.outside_agent.name })}</p>
        </div>
      )}
      {v.standing !== "employed" && (
        <p>
          <Status tone="warn">{t(`unasked.standing.${v.standing}`)}</Status>
        </p>
      )}
      {v.stopped && (
        <p>
          <Status tone="danger">{t("unasked.stopped")}</Status>
        </p>
      )}
      {v.plan_first && (
        <p>
          <Status tone="accent">{t("unasked.planFirst")}</Status>
        </p>
      )}
    </>
  );
}

function RuleList({ view, onChange }: { view: UnaskedView; onChange: (group: RuleGroup) => void }) {
  const hasApps = view.groups.some((g) => g.group === "apps");
  // Money is no tool group: it is said here because people look for it.
  const at = view.groups.findIndex((g) => g.group === "apps" || g.group === "own_work" || g.group === "other");
  const split = at < 0 ? view.groups.length : at;
  const row = (g: GroupAnswer) => <GroupRow key={g.group} view={view} group={g} onChange={() => onChange(g.group)} />;
  return (
    <ul className="rule-list" aria-label={t("unasked.title")}>
      {view.groups.slice(0, split).map(row)}
      <li className="rule">
        <Coins size={16} aria-hidden className="rule-icon" />
        <div className="rule-main">
          <div className="rule-head">
            <h3>{t("unasked.group.money")}</h3>
            <Status tone={ANSWER_TONE[hasApps ? "depends" : "never"]}>{t(`unasked.answer.${hasApps ? "depends" : "never"}`)}</Status>
          </div>
          <p className="muted">{t("unasked.moneyBody")}</p>
        </div>
        <Link to="/budgets" className="btn btn-ghost btn-sm">
          <span>{t("unasked.budgets")}</span>
        </Link>
      </li>
      {view.groups.slice(split).map(row)}
      <li className="rule">
        <span className="rule-icon" />
        <div className="rule-main">
          <div className="rule-head">
            <h3>{t("unasked.forEveryone")}</h3>
          </div>
          <p>{view.for_everyone.map(lineText).join(" · ")}</p>
        </div>
      </li>
    </ul>
  );
}

function GroupRow({ view, group: g, onChange }: { view: UnaskedView; group: GroupAnswer; onChange: () => void }) {
  const Icon = ICONS[g.group];
  const name = t(`unasked.group.${g.group}`);
  return (
    <li className="rule">
      <Icon size={16} aria-hidden className="rule-icon" />
      <div className="rule-main">
        <div className="rule-head">
          <h3>{name}</h3>
          <Status tone={ANSWER_TONE[g.answer]}>{t(`unasked.answer.${g.answer}`)}</Status>
        </div>
        <Parts lines={g.lines} lead={g.answer === "depends"} />
        <Disclosure inline title={t("unasked.why")}>
          <ul className="rule-why">
            {g.lines.map((l) => (
              <li key={`${l.key}-${l.app}-${l.tool_name}`}>
                <strong>{lineText(l)}</strong>: {t(`unasked.answer.${l.answer}`)}. <span className="muted">{t(`unasked.reason.${l.reason}`)}</span>
              </li>
            ))}
          </ul>
        </Disclosure>
      </div>
      {g.abilities.length > 0 ? (
        <Button size="sm" onClick={onChange} aria-label={`${t("unasked.change")}: ${name}`}>
          {t("unasked.change")}
        </Button>
      ) : (
        g.group === "apps" && (
          <Link to={`/employees/${view.employee}`} className="btn btn-secondary btn-sm">
            <span>{t("unasked.apps")}</span>
          </Link>
        )
      )}
    </li>
  );
}

/** What is done alone, asked for and never done; without the lead when all of it is the same. */
function Parts({ lines, lead }: { lines: readonly LineAnswer[]; lead: boolean }) {
  return (
    <>
      {byAnswer(lines).map((part) => (
        <p key={part.answer}>
          {lead && <strong>{t(`unasked.answer.${part.answer}`)}: </strong>}
          {part.lines.map(lineText).join(" · ")}
        </p>
      ))}
    </>
  );
}

/** When this one employee asks: as the company, or stricter. */
function OwnRule({ view }: { view: UnaskedView }) {
  const client = useQueryClient();
  const save = useMutation({
    mutationFn: (rule: ApprovalPolicy | null) => unaskedApi.setRule(view.employee, rule),
    onSuccess: () => toast("success", t("unasked.ruleSaved", { name: view.name })),
    onError: (e) => toast("error", t("unasked.changeFailed"), failText(e)),
    onSettled: () => Promise.all([GRANTS_KEY, queryKeys.org].map((queryKey) => client.invalidateQueries({ queryKey }))),
  });
  const title = t("unasked.ruleTitle", { name: view.name });
  return (
    <div className="rule-ask">
      <h3>{title}</h3>
      <ApplySelect className="select" label={title} value={view.own_policy ?? ""} busy={save.isPending} onApply={(value) => save.mutate(value === "" ? null : (value as ApprovalPolicy))}>
        <option value="">{t("unasked.ruleCompany")}</option>
        {ruleChoices(view.company_policy, view.own_policy).map((p) => (
          <option key={p} value={p}>
            {t(`companies.policy.${p}`)}
          </option>
        ))}
      </ApplySelect>
      <p className="faint">{t("unasked.ruleHint")}</p>
    </div>
  );
}

/** How often employees of the company ask. One setting for all of them. */
function AskSetting({ view }: { view: UnaskedView }) {
  const client = useQueryClient();
  const companies = useCompanies();
  const company = companies.data?.find((c) => c.id === view.company);
  const save = useMutation({
    mutationFn: async (policy: ApprovalPolicy) => {
      // The whole policy is replaced: start from what is stored now, not from what this screen loaded.
      const now = (await api.companiesList()).find((c) => c.id === view.company);
      if (!now) throw new Error(t("unasked.changeFailed"));
      return api.companyUpdate(now.id, { policy: { ...now.policy, approval_policy: policy } });
    },
    onSuccess: () => toast("success", t("unasked.askSaved")),
    onError: (e) => toast("error", t("unasked.changeFailed"), failText(e)),
    onSettled: () => Promise.all([GRANTS_KEY, queryKeys.companies].map((queryKey) => client.invalidateQueries({ queryKey }))),
  });
  return (
    <div className="rule-ask">
      <h3>{t("unasked.askTitle")}</h3>
      <ApplySelect className="select" label={t("unasked.askTitle")} value={view.company_policy} busy={save.isPending} disabled={!company} onApply={(value) => save.mutate(value as ApprovalPolicy)}>
        {POLICIES.map((p) => (
          <option key={p} value={p}>
            {t(`companies.policy.${p}`)}
          </option>
        ))}
      </ApplySelect>
      <p className="faint">{t("unasked.askHint")}</p>
    </div>
  );
}
