import { ListChecks, SlidersHorizontal, X } from "lucide-react";
import { useState } from "react";
import { EVENT_GROUPS, eventGroupOf } from "@/components/domain";
import { Button, Field, Segmented, Switch } from "@/components/ui";
import { TIME_RANGES, type TimeRange } from "@/lib/activity";
import { EVENT_KINDS } from "@/lib/api";
import { useCompanies, useOrgView } from "@/lib/queries";
import { t } from "@/lib/i18n";

/** Groups offered as filters: only those with at least one kind this build knows. */
export const FILTER_GROUPS = EVENT_GROUPS.map((g) => ({ ...g, kinds: EVENT_KINDS.filter((k) => eventGroupOf(k)?.id === g.id) })).filter((g) => g.kinds.length > 0);

interface Props {
  company: string | null;
  employee: string | null;
  task: string | null;
  /** Title of the task shown alone, when its name is known. */
  taskTitle: string | undefined;
  range: TimeRange;
  groups: ReadonlySet<string>;
  grouped: boolean;
  onGrouped: (on: boolean) => void;
  onParam: (key: string, value: string | null) => void;
  onClear: () => void;
}

/** The time range is always in view; company, employee, kind and grouping open on request. */
export function ActivityFilters({ company, employee, task, taskTitle, range, groups, grouped, onGrouped, onParam, onClear }: Props) {
  const hidden = (company ? 1 : 0) + (employee ? 1 : 0) + groups.size;
  // A link that arrives with filters shows them, so nothing is narrowed without saying so.
  const [open, setOpen] = useState(hidden > 0);
  const companies = useCompanies();
  const org = useOrgView(company);
  const filtered = hidden > 0 || task !== null || range !== "all";
  const toggleGroup = (id: string) => {
    const next = new Set(groups);
    if (!next.delete(id)) next.add(id);
    onParam("kinds", [...next].join(","));
  };

  return (
    <div className="rec-filters">
      <div className="toolbar">
        <Segmented label={t("activity.time")} value={range} options={TIME_RANGES} onChange={(v) => onParam("range", v === "all" ? null : v)} />
        {task && (
          <span className="chip" aria-pressed="true">
            <ListChecks size={12} aria-hidden />
            {t("activity.taskChip", { title: taskTitle ?? t("activity.thisTask") })}
            <button type="button" className="rec-chip-clear" aria-label={t("activity.showEveryTask")} onClick={() => onParam("task", null)}>
              <X size={12} aria-hidden />
            </button>
          </span>
        )}
        <span className="toolbar-spacer" />
        {filtered && (
          <Button variant="ghost" onClick={onClear}>
            {t("activity.clearFilters")}
          </Button>
        )}
        <Button icon={SlidersHorizontal} aria-expanded={open} onClick={() => setOpen((o) => !o)}>
          {t("records.filters")}
          {hidden > 0 && <span className="rec-filter-count"> {hidden}</span>}
        </Button>
      </div>
      {open && (
        <div className="rec-filter-panel" role="group" aria-label={t("activity.filters")}>
          <div className="rec-filter-fields">
            <Field label={t("activity.company")}>
              {(p) => (
                <select className="select" value={company ?? ""} onChange={(e) => onParam("company", e.target.value)} {...p}>
                  <option value="">{t("activity.allCompanies")}</option>
                  {(companies.data ?? []).map((c) => (
                    <option key={c.id} value={c.id}>
                      {c.name}
                    </option>
                  ))}
                </select>
              )}
            </Field>
            <Field label={t("activity.employee")} hint={company ? undefined : t("activity.chooseCompanyFirst")}>
              {(p) => (
                <select className="select" value={employee ?? ""} onChange={(e) => onParam("employee", e.target.value)} disabled={!company} {...p}>
                  <option value="">{t("activity.allEmployees")}</option>
                  {(org.data?.employees ?? []).map((r) => (
                    <option key={r.employee.id} value={r.employee.id}>
                      {r.employee.name}, {r.employee.title}
                    </option>
                  ))}
                </select>
              )}
            </Field>
          </div>
          <div className="toolbar" role="group" aria-label={t("activity.filterKind")}>
            <button type="button" className="chip" aria-pressed={groups.size === 0} onClick={() => onParam("kinds", null)}>
              {t("activity.allKinds")}
            </button>
            {FILTER_GROUPS.map((g) => (
              <button key={g.id} type="button" className="chip" aria-pressed={groups.has(g.id)} onClick={() => toggleGroup(g.id)}>
                <g.icon size={12} aria-hidden />
                {g.label}
              </button>
            ))}
          </div>
          <Switch label={t("activity.groupByTask")} checked={grouped && !task} disabled={!!task} onChange={onGrouped} />
        </div>
      )}
    </div>
  );
}
