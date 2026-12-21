import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useId, useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field, Skeleton } from "@/components/ui";
import { toolLabel } from "@/features/hire-from-profile/logic";
import type { Employee, OrgView } from "@/lib/api";
import { comebackApi, type ComebackObstacle, type EmployeeComeback } from "@/lib/api-comeback";
import { queryKeys } from "@/lib/events";
import { plural, t } from "@/lib/i18n";
import { toast } from "@/lib/toast";

/** Whether there is anything to give back, and so a question to answer. */
export const asksAboutRights = (c: EmployeeComeback) => c.tools.length > 0 || c.extra_authority;

function obstacleText(o: ComebackObstacle): string {
  return o.kind === "company_full" ? t("comeback.full", { max: o.max }) : t("comeback.hasCeo", { name: o.name });
}

/** Brings a retired employee back: where they go, what they may use, and what to expect. */
export function ComebackDialog({ employee, org, onClose }: { employee: Employee; org: OrgView | undefined; onClose: () => void }) {
  // Asked again each time: tasks, limits and managers may have changed meanwhile.
  const found = useQuery({ queryKey: [...queryKeys.employeeProfile(employee.id), "comeback"], queryFn: () => comebackApi.preview(employee.id), staleTime: 0, gcTime: 0 });
  if (found.data) return <ComebackForm employee={employee} org={org} found={found.data} onClose={onClose} />;
  return (
    <Dialog open onClose={onClose} title={t("comeback.title", { name: employee.name })} footer={<Button onClick={onClose}>{t("common.cancel")}</Button>}>
      {found.error ? (
        <ErrorState compact error={found.error} title={t("comeback.checkFailed")} onRetry={() => void found.refetch()} />
      ) : (
        <div role="status" aria-label={t("comeback.checking")}>
          <Skeleton lines={4} />
        </div>
      )}
    </Dialog>
  );
}

export function ComebackForm({ employee, org, found, onClose }: { employee: Employee; org: OrgView | undefined; found: EmployeeComeback; onClose: () => void }) {
  const client = useQueryClient();
  const id = useId();
  const [manager, setManager] = useState(found.manager_id ?? "");
  const [department, setDepartment] = useState(found.department_id ?? "");
  // No default: giving tools back, or taking them away, is the owner's own choice.
  const [rights, setRights] = useState<boolean | null>(null);
  const asks = asksAboutRights(found);
  const managers = (org?.employees ?? []).map((r) => r.employee).filter((e) => e.role_kind !== "specialist" && e.status !== "retired" && e.id !== employee.id);

  const bringBack = useMutation({
    mutationFn: () => comebackApi.bringBack(employee.id, { manager_id: manager || null, department_id: department || null, restore_rights: asks ? rights : null, pause_reason: t("comeback.pauseReason") }),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: queryKeys.org });
      void client.invalidateQueries({ queryKey: queryKeys.companies });
      toast("success", t("comeback.done", { name: employee.name }), t("comeback.doneNext"));
      onClose();
    },
  });

  if (found.obstacle) {
    return (
      <Dialog open onClose={onClose} title={t("comeback.title", { name: employee.name })} size="sm" footer={<Button onClick={onClose}>{t("common.close")}</Button>}>
        <p>{obstacleText(found.obstacle)}</p>
      </Dialog>
    );
  }

  return (
    <Dialog
      open
      onClose={onClose}
      title={t("comeback.title", { name: employee.name })}
      description={t("comeback.lede")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form={id} busy={bringBack.isPending} disabled={asks && rights === null}>
            {t("comeback.confirm")}
          </Button>
        </>
      }
    >
      <form
        id={id}
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          bringBack.mutate();
        }}
      >
        {asks && (
          <fieldset className="comeback-rights">
            <legend>{t("comeback.rights")}</legend>
            <label className="check-row">
              <input type="radio" name={`${id}-rights`} checked={rights === true} onChange={() => setRights(true)} data-autofocus />
              <span>
                {t("comeback.rightsBack")}
                <small className="muted">{[...found.tools.map(toolLabel), ...(found.extra_authority ? [t("comeback.authority")] : [])].join(" · ")}</small>
              </span>
            </label>
            <label className="check-row">
              <input type="radio" name={`${id}-rights`} checked={rights === false} onChange={() => setRights(false)} />
              <span>
                {t("comeback.rightsNone")}
                <small className="muted">{t("comeback.rightsNoneHint")}</small>
              </span>
            </label>
          </fieldset>
        )}
        <Field label={t("comeback.department")} hint={found.department_full ? t("comeback.departmentFull", { name: found.department_full }) : undefined}>
          {(p) => (
            <select className="select" value={department} onChange={(e) => setDepartment(e.target.value)} {...p}>
              <option value="">{t("comeback.noDepartment")}</option>
              {(org?.departments ?? []).map((d) => (
                <option key={d.id} value={d.id}>
                  {d.name}
                </option>
              ))}
            </select>
          )}
        </Field>
        {employee.role_kind !== "ceo" && (
          <Field label={t("comeback.reportsTo")} hint={found.manager_gone ? t("comeback.managerGone") : undefined}>
            {(p) => (
              <select className="select" value={manager} onChange={(e) => setManager(e.target.value)} {...p}>
                <option value="">{t("comeback.nobody")}</option>
                {managers.map((m) => (
                  <option key={m.id} value={m.id}>
                    {m.name} ({m.title})
                  </option>
                ))}
              </select>
            )}
          </Field>
        )}
        <section aria-labelledby={`${id}-expect`}>
          <h3 className="field-label" id={`${id}-expect`}>
            {t("comeback.expect")}
          </h3>
          <ul className="comeback-expect">
            <li>{t("comeback.paused")}</li>
            {found.open_tasks > 0 && <li>{plural("comeback.tasks", found.open_tasks)}</li>}
            {found.automations.length > 0 && <li>{t("comeback.automations", { names: found.automations.join(", ") })}</li>}
            {found.timer_on && <li>{t("comeback.timer")}</li>}
            {found.standing_approvals > 0 && <li>{plural("comeback.approvals", found.standing_approvals)}</li>}
            {employee.role_kind !== "specialist" && <li>{t("comeback.reports")}</li>}
          </ul>
        </section>
        {bringBack.error && <ErrorState compact error={bringBack.error} title={t("comeback.refused", { name: employee.name })} />}
      </form>
    </Dialog>
  );
}
