/** Pause controls on an employee's page: the "Paused" badge and Pause / Resume. */
import type { Employee } from "@/lib/api";
import { activePauseFor, employeePause, heldBecause, type ScopeNames } from "@/lib/pauses";
import { PauseButton, PausedBadge } from "./PauseControls";
import { useActivePauses, usePausedEmployees } from "./usePauses";
import "./pauses.css";

/** Shown while any pause holds the employee: their own, their department's or the company's. */
export function EmployeePausedMark({ employee, names }: { employee: Employee; names: ScopeNames }) {
  const paused = usePausedEmployees(employee.company_id);
  const hold = employeePause(paused.data, employee.id);
  return hold ? <PausedBadge why={heldBecause(hold, { kind: "employee", id: employee.id }, names)} /> : null;
}

/** Pauses or resumes the employee's own pause; a department or company pause is resumed from the company page. */
export function EmployeePauseButton({ employee, disabled }: { employee: Employee; disabled?: boolean }) {
  const active = useActivePauses(employee.company_id);
  const scope = { kind: "employee", id: employee.id } as const;
  return <PauseButton scope={scope} name={employee.name} active={activePauseFor(active.data, scope)} disabled={disabled || !active.data} />;
}
