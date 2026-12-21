import { useMutation, useQueryClient } from "@tanstack/react-query";
import { X } from "lucide-react";
import { useState } from "react";
import { Button, IconButton } from "@/components/ui";
import { extensionsApi, type AssignScope, type SkillAssignment } from "@/lib/api-extensions";
import { queryKeys } from "@/lib/events";
import { scopeLabel } from "@/lib/extensions";
import { useCompanies, useOrgView } from "@/lib/queries";
import { MoreOptions } from "@/features/tasks/MoreOptions";
import { toast } from "@/lib/toast";
import { useT } from "@/lib/i18n";
import { templateText } from "@/lib/templateText";

type Kind = AssignScope["kind"];

/**
 * Where one skill is switched on or off. The most specific assignment wins
 * (employee, department, company, everyone); an employee still needs the
 * skill's grant from both the company and themselves.
 */
export function SkillAssignments({ packageId, name, assignments, names }: { packageId: string; name: string; assignments: SkillAssignment[]; names: ReadonlyMap<string, string> }) {
  const t = useT();
  const client = useQueryClient();
  const companies = useCompanies();
  const [kind, setKind] = useState<Kind>("global");
  const [companyId, setCompanyId] = useState("");
  const [targetId, setTargetId] = useState("");
  const [enabled, setEnabled] = useState(true);
  const org = useOrgView(kind === "department" || kind === "employee" ? companyId || null : null);
  const allNames = new Map(names);
  for (const d of org.data?.departments ?? []) allNames.set(d.id, templateText(d.name));
  for (const e of org.data?.employees ?? []) allNames.set(e.employee.id, e.employee.name);

  const changed = (message: string) => {
    void client.invalidateQueries({ queryKey: queryKeys.extensions });
    toast("success", message);
  };
  const assign = useMutation({
    mutationFn: (scope: AssignScope) => extensionsApi.skillAssign(packageId, name, scope, enabled),
    onSuccess: (_r, scope) => changed(t(enabled ? "extensions.assignedOn" : "extensions.assignedOff", { skill: name, scope: scopeLabel(scope, allNames) })),
    onError: (err) => toast("error", t("extensions.assignFailed"), err.message),
  });
  const unassign = useMutation({
    mutationFn: (scope: AssignScope) => extensionsApi.skillUnassign(packageId, name, scope),
    onSuccess: (_r, scope) => changed(t("extensions.assignmentRemoved", { scope: scopeLabel(scope, allNames) })),
    onError: (err) => toast("error", t("extensions.unassignFailed"), err.message),
  });

  const scope: AssignScope | null = kind === "global" ? { kind } : kind === "company" ? (companyId ? { kind, id: companyId } : null) : targetId ? { kind, id: targetId } : null;
  const busy = assign.isPending || unassign.isPending;

  return (
    <div className="skill-assignments">
      {assignments.length === 0 ? (
        <span className="faint">{t("extensions.assignedToNobody")}</span>
      ) : (
        <ul className="plain-list">
          {assignments.map((a) => (
            <li key={`${a.scope.kind}:${"id" in a.scope ? a.scope.id : ""}`}>
              {scopeLabel(a.scope, allNames)}: {a.enabled ? t("extensions.stateOn") : <span className="tone-warn">{t("extensions.stateOff")}</span>}{" "}
              <IconButton icon={X} size={12} label={t("extensions.removeAssignment", { scope: scopeLabel(a.scope, allNames) })} disabled={busy} onClick={() => unassign.mutate(a.scope as AssignScope)} />
            </li>
          ))}
        </ul>
      )}
      <MoreOptions label={t("extensions.changeWho")}>
        <div className="row-actions">
          <select className="select select-inline" aria-label={t("extensions.assignTo")} value={kind} disabled={busy} onChange={(e) => { setKind(e.target.value as Kind); setTargetId(""); }}>
            <option value="global">{t("extensions.everyone")}</option>
            <option value="company">{t("extensions.aCompany")}</option>
            <option value="department">{t("extensions.aDepartment")}</option>
            <option value="employee">{t("extensions.anEmployee")}</option>
          </select>
          {kind !== "global" && (
            <select className="select select-inline" aria-label={t("extensions.company")} value={companyId} disabled={busy} onChange={(e) => { setCompanyId(e.target.value); setTargetId(""); }}>
              <option value="">{t("extensions.chooseCompany")}</option>
              {(companies.data ?? []).map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
            </select>
          )}
          {kind === "department" && companyId && (
            <select className="select select-inline" aria-label={t("extensions.department")} value={targetId} disabled={busy} onChange={(e) => setTargetId(e.target.value)}>
              <option value="">{org.data && org.data.departments.length === 0 ? t("extensions.noDepartments") : t("extensions.chooseDepartment")}</option>
              {(org.data?.departments ?? []).map((d) => (
                <option key={d.id} value={d.id}>
                  {templateText(d.name)}
                </option>
              ))}
            </select>
          )}
          {kind === "employee" && companyId && (
            <select className="select select-inline" aria-label={t("extensions.employee")} value={targetId} disabled={busy} onChange={(e) => setTargetId(e.target.value)}>
              <option value="">{t("extensions.chooseEmployee")}</option>
              {(org.data?.employees ?? []).map((r) => (
                <option key={r.employee.id} value={r.employee.id}>
                  {r.employee.name}
                </option>
              ))}
            </select>
          )}
          <select className="select select-inline" aria-label={t("extensions.onOrOff")} value={enabled ? "on" : "off"} disabled={busy} onChange={(e) => setEnabled(e.target.value === "on")}>
            <option value="on">{t("extensions.optOn")}</option>
            <option value="off">{t("extensions.optOff")}</option>
          </select>
          <Button size="sm" busy={assign.isPending} why={!scope && t("whyOff.choose")} disabled={busy} onClick={() => scope && assign.mutate(scope)}>
            {t("extensions.assign")}
          </Button>
        </div>
      </MoreOptions>
    </div>
  );
}
