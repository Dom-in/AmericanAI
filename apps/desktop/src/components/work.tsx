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
import { AGENT_STATUS, EMPLOYMENT, PRIORITY, RISK, TASK_STATUS, hueSlot, initials } from "@/lib/work";
import { Badge, Button, EmptyState, ErrorState, Skeleton, Status, cx } from "./ui";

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

/** Monogram tile for a person or company. The colour slot is derived from the name, so it is stable. */
export function Avatar({ name, size = "md", square }: { name: string; size?: "sm" | "md" | "lg"; square?: boolean }) {
  return (
    <span className={cx("avatar", `avatar-${size}`, `avatar-hue-${hueSlot(name)}`, square && "avatar-square")} aria-hidden>
      {initials(name)}
    </span>
  );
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
      <span className="sr-only">Company</span>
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
  if (companies.error) return <ErrorState error={companies.error} title="Companies could not be loaded" onRetry={() => void companies.refetch()} />;
  if (!company)
    return (
      <div className="panel">
        <EmptyState
          icon={Building2}
          title="Create a company first"
          actions={
            <Link to="/companies?new=1" className="btn btn-primary">
              <span>Create a company</span>
            </Link>
          }
        >
          <p>Employees and tasks belong to a company. There is none yet, so there is nothing to show here.</p>
        </EmptyState>
      </div>
    );
  return <>{children(company.id, company.name)}</>;
}

/** One run as a row: who, on what, in which state, with which model. */
export function RunRow({ run, onStop, stopping }: { run: RunSummary; onStop?: (run: RunSummary) => void; stopping?: boolean }) {
  return (
    <li className="run-row">
      <Avatar name={run.employee_name} />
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
              {run.task_title ?? "Task"}
            </Link>
          ) : (
            <span className="muted">No task</span>
          )}
          {run.status_reason && <span className="muted truncate selectable">· {run.status_reason}</span>}
        </div>
      </div>
      <div className="run-row-facts">
        <AgentStatusMark status={run.status} />
        <span className="faint num">
          {run.current_model ? <span className="mono">{run.current_model.model_id}</span> : "model not chosen yet"} · step {run.steps}
          {run.model_switches > 0 ? ` · ${run.model_switches} model switch${run.model_switches === 1 ? "" : "es"}` : ""} · {formatTokens(run.input_tokens + run.output_tokens)} tokens ·{" "}
          {formatRelative(run.updated_at)}
        </span>
      </div>
      <div className="row-actions">
        <Link to={`/agents/${run.id}`} className="link-btn">
          Details
        </Link>
        {onStop && run.executing && (
          <Button size="sm" variant="danger-quiet" onClick={() => onStop(run)} busy={stopping} disabled={run.stop_requested}>
            {run.stop_requested ? "Stopping" : "Stop"}
          </Button>
        )}
      </div>
    </li>
  );
}
