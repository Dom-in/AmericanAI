import { GuideLink } from "@/features/onboarding/GuideEntry";
import { Building2, FileUp, Plus, Trash2, UserCog } from "lucide-react";
import { useEffect, useState } from "react";
import { useNavigate, useSearchParams } from "react-router";
import { Avatar } from "@/components/work";
import { Button, EmptyState, ErrorState, IconButton, Page, Skeleton, cx } from "@/components/ui";
import type { Company } from "@/lib/api";
import { useCurrentCompany } from "@/lib/company";
import { useBriefing } from "@/lib/queries";
import { t as tt } from "@/lib/i18n";
import { CompanyOverviewPanel } from "./CompanyOverviewPanel";
import { CreateCompanyDialog } from "./CreateCompanyDialog";
import { DeleteCompanyDialog } from "./DeleteCompanyDialog";
import { EditCompanyDialog } from "./EditCompanyDialog";
import { ImportSetupDialog } from "./ImportSetupDialog";
import "./companies.css";

export { TaskBriefRow } from "./TaskBriefRow";

export function CompaniesPage() {
  const { companies, list, company, select } = useCurrentCompany();
  const briefing = useBriefing();
  const [params, setParams] = useSearchParams();
  const [creating, setCreating] = useState(false);
  const [editing, setEditing] = useState<Company | null>(null);
  const [deleting, setDeleting] = useState<Company | null>(null);
  const [atLimits, setAtLimits] = useState(false);
  const [importing, setImporting] = useState(false);
  const navigate = useNavigate();

  useEffect(() => {
    if (params.get("new") === "1") {
      setCreating(true);
      setParams({}, { replace: true });
    } else if (params.get("edit") === "limits" && company) {
      setEditing(company);
      setAtLimits(true);
      setParams({}, { replace: true });
    }
  }, [params, setParams, company]);

  const briefOf = (id: string) => briefing.data?.companies.find((c) => c.id === id);

  return (
    <Page
      title={tt("companies.title")}
      description={tt("companies.description")}
      actions={
        <Button variant={list.length > 0 ? "secondary" : "primary"} icon={Plus} onClick={() => setCreating(true)}>
          {tt("companies.newCompany")}
        </Button>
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
        <div className={cx("company-layout", list.length === 1 && "company-layout-one")}>
          {list.length > 1 && <ul className="company-list" aria-label={tt("companies.title")}>
            {list.map((c) => {
              const brief = briefOf(c.id);
              return (
                <li key={c.id} className="company-row">
                  <button type="button" className={cx("company-card", company?.id === c.id && "is-selected")} aria-current={company?.id === c.id ? "true" : undefined} onClick={() => select(c.id)}>
                    <Avatar id={c.id} name={c.name} square />
                    <span className="company-card-text">
                      <strong className="truncate">{c.name}</strong>
                      <small className="truncate">{brief ? `${tt("org.nEmployees", { count: brief.headcount })} · ${tt("companies.nOpenTasks", { count: brief.open_tasks })}` : "…"}</small>
                    </span>
                  </button>
                  <IconButton icon={Trash2} label={tt("companyDelete.openOf", { name: c.name })} onClick={() => setDeleting(c)} />
                </li>
              );
            })}
          </ul>}
          {company && <CompanyOverviewPanel key={company.id} company={company} onEdit={() => {
            setAtLimits(false);
            setEditing(company);
          }} onDelete={() => setDeleting(company)} />}
        </div>
      )}

      {companies.data && (
        <p className="company-other-ways">
          <span className="muted">{tt("companyScreens.otherWays")}</span>
          <Button size="sm" variant="ghost" icon={UserCog} onClick={() => void navigate("/companies/new")}>
            {tt("companies.withBoss")}
          </Button>
          <Button size="sm" variant="ghost" icon={FileUp} onClick={() => setImporting(true)}>
            {tt("bundleImport.open")}
          </Button>
        </p>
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
      {editing && <EditCompanyDialog company={editing} atLimits={atLimits} onClose={() => setEditing(null)} />}
      {deleting && <DeleteCompanyDialog company={deleting} onClose={() => setDeleting(null)} />}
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
