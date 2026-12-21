import { cx } from "@/components/ui";
import type { CompanyTemplate, DepartmentTemplate, RoleTemplate } from "@/lib/api";
import { ROLE_LABEL } from "@/lib/work";
import { t as tt } from "@/lib/i18n";
import { templateText } from "@/lib/templateText";

function RoleLine({ role, lead }: { role: RoleTemplate; lead?: boolean }) {
  return (
    <li className="roster-role">
      <span className={cx(lead && "roster-lead")}>{role.title}</span>
      <span className="faint">
        {ROLE_LABEL[role.role_kind]}
        {role.skills.length > 0 ? ` · ${role.skills.slice(0, 3).map((s) => s.name).join(", ")}` : ""}
      </span>
    </li>
  );
}

function RosterDepartment({ department }: { department: DepartmentTemplate }) {
  return (
    <li>
      <div className="roster-dept">{templateText(department.name)}</div>
      <ul className="roster-roles">
        <RoleLine role={department.head} lead />
        {department.members.map((m, i) => (
          <RoleLine key={`${m.title}-${i}`} role={m} />
        ))}
      </ul>
      {(department.sub_departments ?? []).length > 0 && (
        <ul className="roster-sub">
          {(department.sub_departments ?? []).map((d) => (
            <RosterDepartment key={d.name} department={d} />
          ))}
        </ul>
      )}
    </li>
  );
}

/** The template's real roster: exactly the roles that will be hired. */
export function TemplateRoster({ template }: { template: CompanyTemplate }) {
  return (
    <>
      <p className="muted selectable">{templateText(template.mission)}</p>
      <ul className="roster">
        <li>
          <div className="roster-dept">{tt("companies.leadership")}</div>
          <ul className="roster-roles">
            <RoleLine role={template.ceo} lead />
          </ul>
        </li>
        {template.departments.map((d) => (
          <RosterDepartment key={d.name} department={d} />
        ))}
      </ul>
      {(template.starter_tasks ?? []).length > 0 && (
        <div className="roster-starters">
          <div className="roster-dept">{tt("companies.firstTasks")}</div>
          <ul>
            {(template.starter_tasks ?? []).map((task) => (
              <li key={task}>{templateText(task)}</li>
            ))}
          </ul>
        </div>
      )}
    </>
  );
}
