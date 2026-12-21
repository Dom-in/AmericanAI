import { ChevronDown, ListFilter, Search } from "lucide-react";
import { useId, useMemo, useState } from "react";
import { List, ListRow } from "@/components/ListRow";
import { AgentStatusMark, Avatar, EmploymentMark } from "@/components/work";
import { Button, EmptyState, Switch } from "@/components/ui";
import { EmployeePausedMark } from "@/features/pauses/EmployeePause";
import { EMPLOYMENT_STATUSES, type EmployeeRow, type EmploymentStatus, type OrgView } from "@/lib/api";
import { t } from "@/lib/i18n";
import { EMPLOYMENT, ROLE_LABEL } from "@/lib/work";
import { NO_FILTER, activeFilters, filterPeople, groupPeople, type PeopleFilter, type PeopleGroup } from "./people";
import "./people.css";
import { taskTitle } from "@/lib/backendText";
import { templateText } from "@/lib/templateText";

/** Everyone in the company as a contact list: one card per department, one row per person. */
export function PeopleList({ org, includeRetired, onIncludeRetired }: { org: OrgView; includeRetired: boolean; onIncludeRetired: (v: boolean) => void }) {
  const [filter, setFilter] = useState<PeopleFilter>(NO_FILTER);
  const [showFilters, setShowFilters] = useState(false);
  const filtersId = useId();
  const change = (part: Partial<PeopleFilter>) => setFilter((f) => ({ ...f, ...part }));
  const shown = useMemo(() => filterPeople(org.employees, filter), [org.employees, filter]);
  const groups = useMemo(() => groupPeople(shown, org.departments), [shown, org.departments]);
  const on = activeFilters(filter, includeRetired);
  const narrowed = on > 0 || filter.text.trim() !== "";

  return (
    <div className="team">
      <div className="team-tools">
        <label className="search team-search">
          <Search size={14} aria-hidden />
          <span className="sr-only">{t("org.searchEmployees")}</span>
          <input className="input" placeholder={t("org.searchPlaceholder")} value={filter.text} onChange={(e) => change({ text: e.target.value })} />
        </label>
        <Button icon={ListFilter} variant={on > 0 ? "secondary" : "ghost"} aria-expanded={showFilters} aria-controls={filtersId} onClick={() => setShowFilters((s) => !s)}>
          {on > 0 ? t("companyScreens.filtersOn", { count: on }) : t("companyScreens.filters")}
        </Button>
        {narrowed && (
          <span className="muted num" role="status">
            {t("org.shownOf", { shown: shown.length, count: org.employees.length })}
          </span>
        )}
      </div>
      <div className="team-filters" id={filtersId} hidden={!showFilters}>
        <select className="select" aria-label={t("org.department")} value={filter.department} onChange={(e) => change({ department: e.target.value })}>
          <option value="">{t("org.allDepartments")}</option>
          {org.departments.map((d) => (
            <option key={d.id} value={d.id}>
              {templateText(d.name)}
            </option>
          ))}
          <option value="none">{t("org.noDepartment")}</option>
        </select>
        <select className="select" aria-label={t("org.employmentStatus")} value={filter.status} onChange={(e) => change({ status: e.target.value as EmploymentStatus | "" })}>
          <option value="">{t("org.anyStatus")}</option>
          {EMPLOYMENT_STATUSES.map((s) => (
            <option key={s} value={s}>
              {EMPLOYMENT[s].label}
            </option>
          ))}
        </select>
        <select className="select" aria-label={t("org.activity")} value={filter.activity} onChange={(e) => change({ activity: e.target.value as PeopleFilter["activity"] })}>
          <option value="">{t("org.anyActivity")}</option>
          <option value="working">{t("org.hasRun")}</option>
          <option value="idle">{t("org.noRun")}</option>
        </select>
        <Switch checked={includeRetired} onChange={onIncludeRetired} label={t("org.showRetired")} />
      </div>

      {shown.length === 0 ? (
        <div className="panel">
          <EmptyState
            compact
            title={t("org.noMatch")}
            actions={
              <Button
                size="sm"
                onClick={() => {
                  setFilter(NO_FILTER);
                  onIncludeRetired(false);
                }}
              >
                {t("companyScreens.clearFilters")}
              </Button>
            }
          />
        </div>
      ) : (
        groups.map((g) => <Group key={g.department?.id ?? "none"} group={g} onlyOne={org.departments.length === 0} company={org.chart.company_name} />)
      )}
    </div>
  );
}

function Group({ group, onlyOne, company }: { group: PeopleGroup; onlyOne: boolean; company: string }) {
  const [open, setOpen] = useState(true);
  const id = useId();
  const name = (group.department && templateText(group.department.name)) ?? (onlyOne ? company : t("companyScreens.wholeCompany"));
  return (
    <section className="team-group">
      <h2 className="team-group-head">
        <button type="button" className="team-group-toggle" aria-expanded={open} aria-controls={id} onClick={() => setOpen((o) => !o)}>
          <span className="truncate">{name}</span>
          <span className="faint num">{group.people.length}</span>
          <ChevronDown size={16} aria-hidden className="team-group-mark" />
        </button>
      </h2>
      <div id={id} hidden={!open}>
        <List label={name} divided={false}>
          {group.people.map((r) => (
            <Person key={r.employee.id} row={r} />
          ))}
        </List>
      </div>
    </section>
  );
}

function Person({ row }: { row: EmployeeRow }) {
  const e = row.employee;
  return (
    <ListRow
      className="team-person"
      to={`/employees/${e.id}`}
      dim={e.status === "retired"}
      leading={<Avatar id={e.id} name={e.name} size="lg" />}
      title={
        <span className="team-person-name">
          <strong className="truncate">{e.name}</strong>
          <span className="team-person-job truncate">{e.title}</span>
        </span>
      }
      meta={taskTitle(row.run?.task_title) ?? (row.manager_name ? t("companyScreens.reportsTo", { name: row.manager_name }) : ROLE_LABEL[e.role_kind])}
      trailing={
        <>
          {row.open_tasks > 0 && <span>{t("org.nOpenTasks", { count: row.open_tasks })}</span>}
          <EmployeePausedMark employee={e} names={{ departments: row.department_name && e.department_id ? new Map([[e.department_id, templateText(row.department_name)]]) : undefined }} />
          {row.run ? <AgentStatusMark status={row.run.status} /> : <EmploymentMark status={e.status} />}
        </>
      }
    />
  );
}
