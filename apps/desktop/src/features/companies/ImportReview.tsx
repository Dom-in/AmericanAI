/**
 * The review half of a setup import: what will be created, the backend's
 * warnings, looser permissions (never applied here) and every employee's
 * instructions as written in the file.
 *
 * Instruction text comes from the file and is untrusted. It is rendered only
 * as React text (escaped, whitespace kept), never as Markdown or HTML.
 */
import { AlertTriangle, FileWarning, ShieldCheck } from "lucide-react";
import { Badge, Button, Status } from "@/components/ui";
import type { BundlePlanItem, EmployeeInstructions, ImportPlan, PermissionChange, PlannedAction } from "@/lib/api-bundle";
import { t } from "@/lib/i18n";
import "./import.css";

export function actionText(action: PlannedAction): string {
  return action.action === "skip" ? t("bundleImport.action.skip", { reason: action.reason }) : t(`bundleImport.action.${action.action}`);
}

/** Only automations, MCP servers and documents can be left out (`ImportPlan::exclude`). */
export function canLeaveOut(item: BundlePlanItem): boolean {
  return (item.kind === "automation" || item.kind === "mcp_server" || item.kind === "document") && item.action.action !== "skip";
}

interface ReviewProps {
  plan: ImportPlan;
  /** Absent: items cannot be left out (e.g. while a change is saving). */
  onLeaveOut?: (key: string) => void;
  /** Absent: looser permissions cannot be accepted here. Each one is accepted on its own. */
  onAccept?: (change: PermissionChange) => void;
}

export function ImportReview({ plan, onLeaveOut, onAccept }: ReviewProps) {
  return (
    <div className="import-review">
      {plan.integrity_verified ? (
        <Status tone="ok">{t("bundleImport.integrityVerified")}</Status>
      ) : (
        <Status tone="warn">{t("bundleImport.integrityMissing")}</Status>
      )}

      {plan.warnings.length > 0 && (
        <section className="import-section import-warnings" aria-labelledby="import-warnings">
          <h3 id="import-warnings" className="import-heading">
            <AlertTriangle size={14} aria-hidden /> {t("bundleImport.warnings")}
          </h3>
          <ul>
            {plan.warnings.map((w, i) => (
              <li key={i} className="selectable">
                {w}
              </li>
            ))}
          </ul>
        </section>
      )}

      <section className="import-section" aria-labelledby="import-items">
        <h3 id="import-items" className="import-heading">
          {t("bundleImport.items")}
        </h3>
        <ul className="import-items">
          {plan.items.map((item) => (
            <li key={`${item.kind}:${item.key}`}>
              <Badge>{t(`bundleImport.kind.${item.kind}`)}</Badge>
              <span className="import-item-label truncate">{item.label}</span>
              <span className="faint">{actionText(item.action)}</span>
              {onLeaveOut && canLeaveOut(item) && (
                <Button size="sm" variant="ghost" aria-label={t("bundleImport.leaveOutName", { name: item.label })} onClick={() => onLeaveOut(item.key)}>
                  {t("bundleImport.leaveOut")}
                </Button>
              )}
            </li>
          ))}
        </ul>
      </section>

      {plan.permission_changes.length > 0 && (
        <section className="import-section" aria-labelledby="import-permissions">
          <h3 id="import-permissions" className="import-heading">
            <ShieldCheck size={14} aria-hidden /> {t("bundleImport.permissions")}
          </h3>
          <p className="muted">{t("bundleImport.permissionsBody")}</p>
          <p className="muted">{t("bundleImport.permissionsAcceptHint")}</p>
          <ul>
            {plan.permission_changes.map((c) => (
              <li key={c.id} className="import-permission">
                <span className="selectable">{t("bundleImport.permissionRow", { subject: c.subject_label, setting: c.setting, requested: c.requested, default: c.default })}</span>
                {c.accepted ? (
                  <Status tone="warn">{t("bundleImport.accepted")}</Status>
                ) : (
                  onAccept && (
                    <Button size="sm" variant="ghost" aria-label={t("bundleImport.acceptName", { subject: c.subject_label, setting: c.setting })} onClick={() => onAccept(c)}>
                      {t("bundleImport.accept")}
                    </Button>
                  )
                )}
              </li>
            ))}
          </ul>
        </section>
      )}

      {plan.employee_instructions.length > 0 && (
        <section className="import-section" aria-labelledby="import-instructions">
          <h3 id="import-instructions" className="import-heading">
            {t("bundleImport.instructions")}
          </h3>
          <p className="muted">{t("bundleImport.instructionsBody")}</p>
          {plan.employee_instructions.map((e) => (
            <InstructionsCard key={e.key} employee={e} />
          ))}
        </section>
      )}
    </div>
  );
}

function InstructionsCard({ employee: e }: { employee: EmployeeInstructions }) {
  return (
    <article className="import-employee" aria-label={`${e.name}, ${e.title}`}>
      <header className="import-employee-head">
        <strong className="selectable">{e.name}</strong>
        <span className="faint selectable">{e.title}</span>
        {e.origin === "bundle" && (
          <span className="import-origin">
            <FileWarning size={14} aria-hidden /> {t("bundleImport.fromFile")}
          </span>
        )}
      </header>
      <dl className="import-text">
        <dt>{t("bundleImport.description")}</dt>
        <dd className="selectable">{e.description || t("bundleImport.empty")}</dd>
        <dt>{t("bundleImport.responsibilities")}</dt>
        <dd>
          <TextList items={e.responsibilities} />
        </dd>
        <dt>{t("bundleImport.style")}</dt>
        <dd className="selectable">{e.communication_style || t("bundleImport.empty")}</dd>
        <dt>{t("bundleImport.traits")}</dt>
        <dd>
          <TextList items={e.traits} />
        </dd>
      </dl>
    </article>
  );
}

function TextList({ items }: { items: readonly string[] }) {
  if (items.length === 0) return <>{t("bundleImport.empty")}</>;
  return (
    <ul>
      {items.map((s, i) => (
        <li key={i} className="selectable">
          {s}
        </li>
      ))}
    </ul>
  );
}
