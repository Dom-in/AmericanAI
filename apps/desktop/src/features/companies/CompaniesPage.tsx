import { GuideLink } from "@/features/onboarding/GuideEntry";
import { Building2, FileUp, Plus, UserCog } from "lucide-react";
import { useEffect, useState } from "react";
import { useNavigate, useSearchParams } from "react-router";
import { Avatar } from "@/components/work";
import { Button, EmptyState, ErrorState, Page, Skeleton, cx } from "@/components/ui";
import type { Company } from "@/lib/api";
import { useCurrentCompany } from "@/lib/company";
import { useBriefing } from "@/lib/queries";
import { t as tt } from "@/lib/i18n";
import { CompanyOverviewPanel } from "./CompanyOverviewPanel";
import { CreateCompanyDialog } from "./CreateCompanyDialog";
import { EditCompanyDialog } from "./EditCompanyDialog";
import { ImportSetupDialog } from "./ImportSetupDialog";

export { TaskBriefRow } from "./TaskBriefRow";

export function CompaniesPage() {
  const { companies, list, company, select } = useCurrentCompany();
  const briefing = useBriefing();
  const [params, setParams] = useSearchParams();
  const [creating, setCreating] = useState(false);
  const [editing, setEditing] = useState<Company | null>(null);
  const [importing, setImporting] = useState(false);
  const navigate = useNavigate();

  useEffect(() => {
    if (params.get("new") === "1") {
      setCreating(true);
      setParams({}, { replace: true });
    }
  }, [params, setParams]);

  const briefOf = (id: string) => briefing.data?.companies.find((c) => c.id === id);

  return (
    <Page
      title={tt("companies.title")}
      description={tt("companies.description")}
      actions={
        <>
          <Button icon={FileUp} onClick={() => setImporting(true)}>
            {tt("bundleImport.open")}
          </Button>
          <Button icon={UserCog} onClick={() => void navigate("/companies/new")}>
            {tt("companies.withBoss")}
          </Button>
          <Button variant="primary" icon={Plus} onClick={() => setCreating(true)}>
            {tt("companies.newCompany")}
          </Button>
        </>
      }
    >
      {companies.error && <ErrorState error={companies.error} title={tt("companies.loadFailed")} onRetry={() => void companies.refetch()} />}
      {companies.isPending && (
        <div className="panel">
          <Skeleton />
        </div>
      )}
      {companies.data && list.length === 0 && (
        <div className="panel">
          <EmptyState
            icon={Building2}
            title={tt("companies.emptyTitle")}
            actions={
              <>
                <Button variant="primary" icon={Plus} onClick={() => setCreating(true)}>
                  {tt("companies.createCompany")}
                </Button>
                <GuideLink />
              </>
            }
          >
            <p>{tt("companies.emptyBody")}</p>
          </EmptyState>
        </div>
      )}

      {list.length > 0 && (
        <div className="company-layout">
          <ul className="company-list" aria-label={tt("companies.title")}>
            {list.map((c) => {
              const brief = briefOf(c.id);
              return (
                <li key={c.id}>
                  <button type="button" className={cx("company-card", company?.id === c.id && "is-selected")} aria-current={company?.id === c.id ? "true" : undefined} onClick={() => select(c.id)}>
                    <Avatar name={c.name} square />
                    <span className="company-card-text">
                      <strong className="truncate">{c.name}</strong>
                      <small className="truncate">{brief ? `${tt("org.nEmployees", { count: brief.headcount })} · ${tt("companies.nOpenTasks", { count: brief.open_tasks })}` : "…"}</small>
                    </span>
                  </button>
                </li>
              );
            })}
          </ul>
          {company && <CompanyOverviewPanel company={company} onEdit={() => setEditing(company)} />}
        </div>
      )}

      {creating && (
        <CreateCompanyDialog
          onClose={() => setCreating(false)}
          onCreated={(c) => {
            select(c.id);
            setCreating(false);
          }}
        />
      )}
      {editing && <EditCompanyDialog company={editing} onClose={() => setEditing(null)} />}
      {importing && (
        <ImportSetupDialog
          onClose={() => setImporting(false)}
          onImported={(report) => {
            select(report.company_id);
            setImporting(false);
          }}
        />
      )}
    </Page>
  );
}
