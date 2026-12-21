/** Presentation of companies, employees, tasks and runs shared by the work screens. */
import {
  ArrowLeftRight,
  Ban,
  Building2,
  CheckCircle2,
  CircleDashed,
  Code2,
  Eye,
  FlaskConical,
  Hammer,
  Hand,
  Hourglass,
  LifeBuoy,
  ListTree,
  Moon,
  Pause,
  Search,
  Users,
  XCircle,
  type LucideIcon,
} from "lucide-react";
import type { ReactNode } from "react";
import { Link } from "react-router";
import type { AgentStatus, EmploymentStatus, Priority, RiskLevel, RunSummary, TaskStatus } from "@/lib/api";
import { useCurrentCompany } from "@/lib/company";
import { formatRelative, formatTokens } from "@/lib/format";
import { modelName } from "@/lib/modelName";
import { useModels } from "@/lib/queries";
import { AGENT_STATUS, EMPLOYMENT, PRIORITY, RISK, TASK_STATUS } from "@/lib/work";
import { CompanyAvatar, EmployeeAvatar, UnknownAvatar } from "./avatar";
import { Badge, Button, EmptyState, ErrorState, Skeleton, Status, cx } from "./ui";
import { t } from "@/lib/i18n";
import { backendLine, backendText, runWaits, taskTitle } from "@/lib/backendText";

const AGENT_ICON: Record<string, LucideIcon> = {
  idle: Moon,
  available: CircleDashed,
  planning: ListTree,
  researching: Search,
  working: Hammer,
  coding: Code2,
  testing: FlaskConical,
  reviewing: Eye,
  waiting_agent: Users,
  waiting_resources: Hourglass,
  waiting_approval: Hand,
  paused: Pause,
  switching: ArrowLeftRight,
  recovering: LifeBuoy,
  blocked: Ban,
  completed: CheckCircle2,
  failed: XCircle,
};

/**
 * The picture beside a person's or company's written name: a bird, or with `square` a birdhouse.
 * Pass `id`: the same person then has the same picture on every screen, also after a rename. Without it the name decides.
 */
export function Avatar({ name, id, size = "md", square }: { name: string; id?: string; size?: "sm" | "md" | "lg"; square?: boolean }) {
  const seed = id ?? name.trim();
  // Screens pass "?" while a name is missing: that is nobody, so it gets no face.
  if (seed === "" || seed === "?") return <UnknownAvatar size={size} />;
  const Picture = square ? CompanyAvatar : EmployeeAvatar;
  return <Picture id={seed} name={name} size={size} decorative />;
}

/** One of the sixteen run statuses: its own icon and label, coloured by tone. */
export function AgentStatusMark({ status, title }: { status: AgentStatus; title?: string }) {
  const look = AGENT_STATUS[status];
  const Icon = AGENT_ICON[look.icon] ?? CircleDashed;
  return (
    <span className={cx("agent-status", `agent-status-${look.tone}`)} title={title ?? look.meaning}>
      <Icon size={13} aria-hidden />
      {look.label}
    </span>
  );
}

export function TaskStatusMark({ status }: { status: TaskStatus }) {
  const look = TASK_STATUS[status];
  return <Status tone={look.tone}>{look.label}</Status>;
}

export function EmploymentMark({ status }: { status: EmploymentStatus }) {
  const look = EMPLOYMENT[status];
  return <Status tone={look.tone}>{look.label}</Status>;
}

export function PriorityMark({ priority }: { priority: Priority }) {
  const look = PRIORITY[priority];
  return <Badge tone={look.tone}>{look.label}</Badge>;
}

export function RiskMark({ risk }: { risk: RiskLevel }) {
  const look = RISK[risk];
  return <Badge tone={look.tone}>{look.label}</Badge>;
}

/** The company the company-scoped screens are showing, with a way to change it. */
export function CompanyPicker() {
  const { list, company, select } = useCurrentCompany();
  if (list.length === 0 || !company) return null;
  return (
    <label className="company-picker">
      <Building2 size={14} aria-hidden />
      <span className="sr-only">{t("ui.company")}</span>
      <select className="select" value={company.id} onChange={(e) => select(e.target.value)}>
        {list.map((c) => (
          <option key={c.id} value={c.id}>
            {c.name}
          </option>
        ))}
      </select>
    </label>
  );
}

/**
 * Wraps a company-scoped screen: loading, failure and "no company yet" are
 * handled once, and the body only renders with a real company.
 */
export function CompanyGate({ children }: { children: (companyId: string, companyName: string) => ReactNode }) {
  const { companies, company } = useCurrentCompany();
  if (companies.isPending)
    return (
      <div className="panel">
        <Skeleton />
      </div>
    );
  if (companies.error) return <ErrorState error={companies.error} title={t("ui.companiesLoadFailed")} onRetry={() => void companies.refetch()} />;
  if (!company)
    return (
      <div className="panel">
        <EmptyState
          icon={Building2}
          title={t("ui.createCompanyFirst")}
          actions={
            <>
              <Link to="/companies?new=1" className="btn btn-primary">
                <span>{t("ui.createCompany")}</span>
              </Link>
              <Link to="/welcome" className="btn btn-secondary">
                <span>{t("ui.guidedSetup")}</span>
              </Link>
            </>
          }
        >
          <p>{t("ui.noCompanyBody")}</p>
        </EmptyState>
      </div>
    );
  return <>{children(company.id, company.name)}</>;
}

/** One run as a row: who, on what, in which state, with which model. */
export function RunRow({ run, onStop, stopping }: { run: RunSummary; onStop?: (run: RunSummary) => void; stopping?: boolean }) {
  const models = useModels();
  return (
    <li className="run-row">
      <Avatar id={run.employee_id} name={run.employee_name} />
      <div className="run-row-main">
        <div className="run-row-title">
          <Link to={`/employees/${run.employee_id}`} className="strong-link truncate">
            {run.employee_name}
          </Link>
          <span className="muted truncate">{run.employee_title}</span>
        </div>
        <div className="run-row-sub">
          {run.task_id ? (
            <Link to={`/tasks/${run.task_id}`} className="link-btn truncate">
              {taskTitle(run.task_title) ?? t("ui.task")}
            </Link>
          ) : (
            <span className="muted">{t("ui.noTask")}</span>
          )}
          {run.status_reason && <span className="muted truncate selectable" title={backendText(run.status_reason, runWaits(run.status)).detail ?? undefined}>· {backendLine(run.status_reason, runWaits(run.status))}</span>}
        </div>
      </div>
      <div className="run-row-facts">
        <AgentStatusMark status={run.status} />
        <span className="faint num">
          {run.current_model ? modelName(models.data, run.current_model.model_id, run.current_model.account_id) : t("ui.modelNotChosen")} · {t("ui.step", { n: run.steps })}
          {run.model_switches > 0 ? ` · ${t("ui.modelSwitches", { count: run.model_switches })}` : ""} · {t("ui.tokens", { n: formatTokens(run.input_tokens + run.output_tokens) })} ·{" "}
          {formatRelative(run.updated_at)}
        </span>
      </div>
      <div className="row-actions">
        <Link to={`/agents/${run.id}`} className="link-btn">
          {t("ui.details")}
        </Link>
        {onStop && run.executing && (
          <Button size="sm" variant="danger-quiet" onClick={() => onStop(run)} busy={stopping} disabled={run.stop_requested}>
            {run.stop_requested ? t("ui.stopping") : t("app.stop")}
          </Button>
        )}
      </div>
    </li>
  );
}
