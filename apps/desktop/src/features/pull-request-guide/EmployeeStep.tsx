/** Who may work on the repository. Every permission here is a button of its own that says what it gives. */
import { Disclosure } from "@/components/Disclosure";
import { Button, Status } from "@/components/ui";
import { allowAgentApps } from "@/features/external-agents/allow";
import { appName } from "@/features/external-agents/logic";
import { extAgentsApi } from "@/lib/api-ext-agents";
import type { GuideBlocker, GuideEmployee, GuideRepository, GuideStep, PullRequestGuide } from "@/lib/api-pull-request-guide";
import { repositoriesApi } from "@/lib/api-repositories";
import { useT } from "@/lib/i18n";
import { useCurrentCompany } from "@/lib/company";
import { GoTo, Step } from "./Step";
import { useAct } from "./useAct";

/** Employees shown at once; the rest are one click away. */
const SHOWN = 3;

interface Props {
  step: GuideStep;
  guide: PullRequestGuide;
  repo: GuideRepository;
  onRefresh: () => Promise<void>;
}

export function EmployeeStep({ step, guide, repo, onRefresh }: Props) {
  const t = useT();
  const act = useAct(onRefresh);
  const { select } = useCurrentCompany();
  // The screens linked to show the company that is picked.
  const pick = () => {
    if (repo.company_id) select(repo.company_id);
  };
  if (step.problem === "nobody_hired")
    return (
      <Step why={t("prGuide.why.nobody_hired")}>
        <GoTo to="/employees" onGo={pick}>{t("prGuide.do.hire")}</GoTo>
      </Step>
    );
  if (step.problem === "closed_to_employees" || step.problem === "no_new_branches") {
    const closed = step.problem === "closed_to_employees";
    return (
      <Step why={t(closed ? "prGuide.why.closed_to_employees" : "prGuide.why.no_new_branches", { name: repo.name })}>
        <div className="guide-actions">
          <Button variant="primary" busy={act.busy} onClick={() => act.run(() => repositoriesApi.setSettings(repo.id, closed ? { selected_for_agents: true } : { allow_new_branches: true }))}>
            {t(closed ? "prGuide.do.letWork" : "prGuide.do.letBranch")}
          </Button>
        </div>
        {act.problem}
      </Step>
    );
  }
  const [near, rest] = [guide.employees.slice(0, SHOWN), guide.employees.slice(SHOWN)];
  return (
    <Step why={t("prGuide.why.nobody_ready")}>
      <ul className="plain-list guide-people">
        {near.map((e, i) => (
          <Blocked key={e.id} employee={e} repo={repo} first={i === 0} onRefresh={onRefresh} onGo={pick} />
        ))}
      </ul>
      {rest.length > 0 && (
        <Disclosure inline title={t("prGuide.others")}>
          <ul className="plain-list guide-people">
            {rest.map((e) => (
              <Blocked key={e.id} employee={e} repo={repo} first={false} onRefresh={onRefresh} onGo={pick} />
            ))}
          </ul>
        </Disclosure>
      )}
    </Step>
  );
}

/** Where the way out is on another screen. */
const LINKS: Partial<Record<GuideBlocker, (e: GuideEmployee) => string>> = {
  paused: (e) => `/employees/${e.id}`,
  no_ai: (e) => `/connect-ai/${e.id}`,
  // Where each employee's tools are switched on and off.
  no_code_tools: (e) => `/permissions?employee=${e.id}`,
  app_missing: () => "/external-agents",
  app_signed_out: () => "/external-agents",
  app_off: () => "/external-agents",
};

/** What is given here, each with a button of its own that says what it gives. */
const GIVE: Partial<Record<GuideBlocker, (company: string, employee: string, repo: string) => Promise<unknown>>> = {
  app_not_allowed: (company, employee) => allowAgentApps(company, employee),
  files_not_allowed: (_, employee) => extAgentsApi.allowFiles(employee),
  repository_not_trusted: (company, _, repo) => extAgentsApi.setRepoTrusted(company, repo, true),
};

/** One employee who cannot do it yet: why, and what helps. */
function Blocked({ employee, repo, first, onRefresh, onGo }: { employee: GuideEmployee; repo: GuideRepository; first: boolean; onRefresh: () => Promise<void>; onGo: () => void }) {
  const t = useT();
  const act = useAct(onRefresh);
  const { blocker, name } = employee;
  const company = repo.company_id;
  if (!blocker || !company) return null;
  const words = { name, app: appName(employee.app ?? ""), repo: repo.name };
  const link = LINKS[blocker]?.(employee);
  const give = GIVE[blocker];
  return (
    <li className="guide-form">
      <span>
        <strong>{name}</strong> <span className="muted">{employee.title}</span>
      </span>
      <Status tone="warn">{t(`prGuide.blocker.${blocker}`, words)}</Status>
      {link ? (
        <GoTo to={link} primary={first} onGo={onGo}>
          {t(`prGuide.unblock.${blocker}`, words)}
        </GoTo>
      ) : (
        <>
          <p className="muted">{t(`prGuide.gives.${blocker}`, words)}</p>
          <div className="guide-actions">
            <Button variant={first ? "primary" : "secondary"} busy={act.busy} onClick={() => give && act.run(() => give(company, employee.id, repo.id))}>
              {t(`prGuide.unblock.${blocker}`, words)}
            </Button>
          </div>
        </>
      )}
      {act.problem}
    </li>
  );
}
