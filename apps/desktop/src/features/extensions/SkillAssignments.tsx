import { useMutation, useQueryClient } from "@tanstack/react-query";
import { X } from "lucide-react";
import { useState } from "react";
import { Button, IconButton } from "@/components/ui";
import { extensionsApi, type AssignScope, type SkillAssignment } from "@/lib/api-extensions";
import { queryKeys } from "@/lib/events";
import { scopeLabel } from "@/lib/extensions";
import { useCompanies, useOrgView } from "@/lib/queries";
import { toast } from "@/lib/toast";

type Kind = AssignScope["kind"];

/**
 * Where one skill is switched on or off. The most specific assignment wins
 * (employee, department, company, everyone); an employee still needs the
 * skill's grant from both the company and themselves.
 */
export function SkillAssignments({ packageId, name, assignments, names }: { packageId: string; name: string; assignments: SkillAssignment[]; names: ReadonlyMap<string, string> }) {
  const client = useQueryClient();
  const companies = useCompanies();
  const [kind, setKind] = useState<Kind>("global");
  const [companyId, setCompanyId] = useState("");
  const [targetId, setTargetId] = useState("");
  const [enabled, setEnabled] = useState(true);
  const org = useOrgView(kind === "department" || kind === "employee" ? companyId || null : null);
  const allNames = new Map(names);
  for (const d of org.data?.departments ?? []) allNames.set(d.id, d.name);
  for (const e of org.data?.employees ?? []) allNames.set(e.employee.id, e.employee.name);

  const changed = (message: string) => {
    void client.invalidateQueries({ queryKey: queryKeys.extensions });
    toast("success", message);
  };
  const assign = useMutation({
    mutationFn: (scope: AssignScope) => extensionsApi.skillAssign(packageId, name, scope, enabled),
    onSuccess: (_r, scope) => changed(`${name} ${enabled ? "switched on" : "switched off"} for ${scopeLabel(scope, allNames)}`),
    onError: (err) => toast("error", "The skill was not assigned", err.message),
  });
  const unassign = useMutation({
    mutationFn: (scope: AssignScope) => extensionsApi.skillUnassign(packageId, name, scope),
    onSuccess: (_r, scope) => changed(`Assignment for ${scopeLabel(scope, allNames)} removed`),
    onError: (err) => toast("error", "The assignment was not removed", err.message),
  });

  const scope: AssignScope | null = kind === "global" ? { kind } : kind === "company" ? (companyId ? { kind, id: companyId } : null) : targetId ? { kind, id: targetId } : null;
  const busy = assign.isPending || unassign.isPending;

  return (
    <div className="skill-assignments">
      {assignments.length === 0 ? (
        <span className="faint">Assigned to nobody: no employee gets it.</span>
      ) : (
        <ul className="plain-list">
          {assignments.map((a) => (
            <li key={`${a.scope.kind}:${"id" in a.scope ? a.scope.id : ""}`}>
              {scopeLabel(a.scope, allNames)}: {a.enabled ? "on" : <span className="tone-warn">off</span>}{" "}
              <IconButton icon={X} size={12} label={`Remove the assignment for ${scopeLabel(a.scope, allNames)}`} disabled={busy} onClick={() => unassign.mutate(a.scope as AssignScope)} />
            </li>
          ))}
        </ul>
      )}
      <div className="row-actions">
        <select className="select select-inline" aria-label="Assign to" value={kind} disabled={busy} onChange={(e) => { setKind(e.target.value as Kind); setTargetId(""); }}>
          <option value="global">Everyone</option>
          <option value="company">A company</option>
          <option value="department">A department</option>
          <option value="employee">An employee</option>
        </select>
        {kind !== "global" && (
          <select className="select select-inline" aria-label="Company" value={companyId} disabled={busy} onChange={(e) => { setCompanyId(e.target.value); setTargetId(""); }}>
            <option value="">Choose a company</option>
            {(companies.data ?? []).map((c) => (
              <option key={c.id} value={c.id}>
                {c.name}
              </option>
            ))}
          </select>
        )}
        {kind === "department" && companyId && (
          <select className="select select-inline" aria-label="Department" value={targetId} disabled={busy} onChange={(e) => setTargetId(e.target.value)}>
            <option value="">{org.data && org.data.departments.length === 0 ? "No departments" : "Choose a department"}</option>
            {(org.data?.departments ?? []).map((d) => (
              <option key={d.id} value={d.id}>
                {d.name}
              </option>
            ))}
          </select>
        )}
        {kind === "employee" && companyId && (
          <select className="select select-inline" aria-label="Employee" value={targetId} disabled={busy} onChange={(e) => setTargetId(e.target.value)}>
            <option value="">Choose an employee</option>
            {(org.data?.employees ?? []).map((r) => (
              <option key={r.employee.id} value={r.employee.id}>
                {r.employee.name}
              </option>
            ))}
          </select>
        )}
        <select className="select select-inline" aria-label="On or off" value={enabled ? "on" : "off"} disabled={busy} onChange={(e) => setEnabled(e.target.value === "on")}>
          <option value="on">On</option>
          <option value="off">Off</option>
        </select>
        <Button size="sm" busy={assign.isPending} disabled={!scope || busy} onClick={() => scope && assign.mutate(scope)}>
          Assign
        </Button>
      </div>
    </div>
  );
}
