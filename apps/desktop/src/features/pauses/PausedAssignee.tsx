/** On a task: its employee is held by a pause, why, and the button that lifts that very pause. */
import { Pause } from "lucide-react";
import type { PauseReason, PauseRecord } from "@/lib/api-pauses";
import { activePauseFor, heldBecause, type ScopeNames } from "@/lib/pauses";
import { useT } from "@/lib/i18n";
import { PauseButton } from "./PauseControls";
import { useActivePauses } from "./usePauses";
import "./pauses.css";

interface PausedAssigneeProps {
  companyId: string;
  employee: { id: string; name: string };
  hold: PauseReason;
  names: ScopeNames;
}

export function PausedAssignee({ companyId, employee, hold, names }: PausedAssigneeProps) {
  const active = useActivePauses(companyId);
  return <PausedAssigneeNote employee={employee} hold={hold} names={names} active={activePauseFor(active.data, hold.scope)} />;
}

export function PausedAssigneeNote({ employee, hold, names, active }: Omit<PausedAssigneeProps, "companyId"> & { active: PauseRecord | null }) {
  const t = useT();
  const { scope } = hold;
  const name = (scope.kind === "employee" ? employee.name : scope.kind === "department" ? names.departments?.get(scope.id) : names.company) ?? t(`pauses.scope.${scope.kind}`);
  return (
    <div className="paused-assignee" role="status">
      <Pause size={16} aria-hidden />
      <div>
        <strong>{t("pauses.paused", { name: employee.name })}</strong>
        <p className="muted">{scope.kind === "employee" ? t("pauses.pausedBecause", { reason: hold.reason }) : heldBecause(hold, { kind: "employee", id: employee.id }, names)}</p>
        {active && <PauseButton scope={scope} name={name} active={active} size="md" />}
      </div>
    </div>
  );
}
