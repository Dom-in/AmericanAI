import { useQuery } from "@tanstack/react-query";
import { Ban } from "lucide-react";
import { useState } from "react";
import { Disclosure } from "@/components/Disclosure";
import { LoadProblem } from "@/components/LoadProblem";
import { Button, EmptyState, Page, Panel, Skeleton, Status } from "@/components/ui";
import { CompanyGate, CompanyPicker } from "@/components/work";
import { companySettingsApi } from "@/lib/api-company-settings";
import { grantsApi } from "@/lib/api-grants";
import { GRANTS_KEY } from "@/lib/grants";
import { t, tr } from "@/lib/i18n";
import { EmployeeRules } from "./EmployeeRules";
import { ForbidStandingDialog } from "./ForbidStandingDialog";
import { GrantsPanel } from "./GrantsPanel";
import { GuardPanel } from "./GuardPanel";
import { PullRequestPermissions } from "./PullRequestPermissions";
import "./permissions.css";

/** What AI employees may do without asking each time, and what nobody can ever allow. */
export function PermissionsPage() {
  return (
    <Page title={t("permissions.title")} description={t("permissions.description")} actions={<CompanyPicker />}>
      <CompanyGate>
        {(companyId) => (
          <>
            <EmployeeRules companyId={companyId} />
            <GrantsPanel companyId={companyId} />
            <PullRequestPermissions />
            <StandingPolicy companyId={companyId} />
          </>
        )}
      </CompanyGate>
      <HardRefusedPanel />
      <Disclosure title={t("guard.title")} summary={t("companyScreens.guardHint")}>
        <GuardPanel />
      </Disclosure>
    </Page>
  );
}

function StandingPolicy({ companyId }: { companyId: string }) {
  const [forbid, setForbid] = useState<boolean | null>(null);
  // Under GRANTS_KEY, so the dialog's refresh after a change re-reads it.
  const current = useQuery({ queryKey: [...GRANTS_KEY, "safety", companyId], queryFn: () => companySettingsApi.safety(companyId) });
  return (
    <Panel
      title={t("permissions.standingTitle")}
      actions={
        <>
          <Button size="sm" variant="ghost" onClick={() => setForbid(false)}>
            {t("permissions.allowStanding")}
          </Button>
          <Button size="sm" variant="danger-quiet" onClick={() => setForbid(true)}>
            {t("permissions.forbidStanding")}
          </Button>
        </>
      }
    >
      <p>{t("permissions.standingBody")}</p>
      {current.error ? (
        <LoadProblem compact error={current.error} title={t("permissions.standingLoadFailed")} onRetry={() => void current.refetch()} />
      ) : !current.data ? (
        <Skeleton lines={1} />
      ) : (
        <p>
          {current.data.forbid_standing_grants ? <Status tone="warn">{t("permissions.standingNowForbidden")}</Status> : <Status tone="ok">{t("permissions.standingNowAllowed")}</Status>}
        </p>
      )}
      {forbid !== null && <ForbidStandingDialog companyId={companyId} forbid={forbid} onClose={() => setForbid(null)} />}
    </Panel>
  );
}

function HardRefusedPanel() {
  const list = useQuery({ queryKey: [...GRANTS_KEY, "hard-refused"], queryFn: grantsApi.hardRefused, staleTime: Infinity });
  return (
    <Panel title={t("permissions.hardRefused")}>
      <p className="muted">{t("permissions.hardRefusedBody")}</p>
      {list.error ? (
        <LoadProblem compact error={list.error} title={t("permissions.loadFailed")} onRetry={() => void list.refetch()} />
      ) : list.isPending ? (
        <Skeleton lines={3} />
      ) : list.data.length === 0 ? (
        <EmptyState icon={Ban} title={t("permissions.noneListed")} compact />
      ) : (
        <ul className="plain-list">
          {list.data.map((r) => (
            <li key={r.id} className="refused-row">
              <Ban size={14} aria-hidden />
              {/* Translated by id; a refusal this build does not know keeps the backend's English. */}
              <span title={r.id}>{tr(`permissions.refused.${r.id}`, r.description)}</span>
            </li>
          ))}
        </ul>
      )}
    </Panel>
  );
}
