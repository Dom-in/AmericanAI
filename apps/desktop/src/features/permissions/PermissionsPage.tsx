import { useQuery } from "@tanstack/react-query";
import { Ban } from "lucide-react";
import { useState } from "react";
import { LoadProblem } from "@/components/LoadProblem";
import { Button, EmptyState, Page, Panel, Skeleton } from "@/components/ui";
import { CompanyGate, CompanyPicker } from "@/components/work";
import { grantsApi } from "@/lib/api-grants";
import { GRANTS_KEY } from "@/lib/grants";
import { t, tr } from "@/lib/i18n";
import { ForbidStandingDialog } from "./ForbidStandingDialog";
import { GrantsPanel } from "./GrantsPanel";


/** What AI employees may do without asking each time, and what nobody can ever allow. */
export function PermissionsPage() {
  return (
    <Page wide title={t("permissions.title")} description={t("permissions.description")} actions={<CompanyPicker />}>
      <CompanyGate>
        {(companyId) => (
          <>
            <GrantsPanel companyId={companyId} />
            <StandingPolicy companyId={companyId} />
          </>
        )}
      </CompanyGate>
      <HardRefusedPanel />
    </Page>
  );
}

function StandingPolicy({ companyId }: { companyId: string }) {
  const [forbid, setForbid] = useState<boolean | null>(null);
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
            <li key={r.id} className="row-actions">
              <Ban size={14} aria-hidden />
              {/* Translated by id; a refusal this build does not know keeps the backend's English. */}
              <span>{tr(`permissions.refused.${r.id}`, r.description)}</span>
              <span className="faint mono">{r.id}</span>
            </li>
          ))}
        </ul>
      )}
    </Panel>
  );
}
