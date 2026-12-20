import { Activity, ChevronDown, ChevronRight, ListChecks, X } from "lucide-react";
import { Fragment, useMemo, useState } from "react";
import { Link, useSearchParams } from "react-router";
import { EVENT_GROUPS, eventGroupOf, eventTone } from "@/components/domain";
import { Button, EmptyState, ErrorState, Page, Segmented, Skeleton, cx } from "@/components/ui";
import { EVENT_KINDS, type AppEvent, type EventKind } from "@/lib/api";
import { TIME_RANGES, dayLabel, describeRefs, eventRefs, formatSpan, groupByTask, mergeNames, sinceFor, type ActivityNames, type FeedItem, type TimeRange } from "@/lib/activity";
import { formatDateTime, formatRelative, humanize } from "@/lib/format";
import { useActivity, useCompanies, useOrgView } from "@/lib/queries";
import { Avatar } from "@/components/work";
import "@/styles/activity.css";
import { t } from "@/lib/i18n";

const PAGE_SIZE = 50;

/** Groups offered as filters: only those with at least one kind this build knows. */
const FILTER_GROUPS = EVENT_GROUPS.map((g) => ({ ...g, kinds: EVENT_KINDS.filter((k) => eventGroupOf(k)?.id === g.id) })).filter((g) => g.kinds.length > 0);

const isFailure = (e: AppEvent) => eventTone(e) === "danger";

/**
 * The workforce activity tab. Filters live in the URL (`?company=&employee=&task=&range=&kinds=`)
 * so other screens can link to a filtered view. The list is live: every backend event refreshes it.
 */
export function ActivityPage() {
  const [params, setParams] = useSearchParams();
  const company = params.get("company");
  const employee = params.get("employee");
  const task = params.get("task");
  const range = (TIME_RANGES.find((r) => r.value === params.get("range"))?.value ?? "all") as TimeRange;
  const groups = useMemo<ReadonlySet<string>>(() => new Set((params.get("kinds") ?? "").split(",").filter(Boolean)), [params]);
  const [grouped, setGrouped] = useState(true);
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(new Set());

  const setParam = (key: string, value: string | null) =>
    setParams(
      (p) => {
        const next = new URLSearchParams(p);
        if (value === null || value === "") next.delete(key);
        else next.set(key, value);
        // An employee or task belongs to one company: clear them when the company changes.
        if (key === "company") {
          next.delete("employee");
          next.delete("task");
        }
        return next;
      },
      { replace: true },
    );

  const kinds = useMemo<EventKind[]>(() => FILTER_GROUPS.filter((g) => groups.has(g.id)).flatMap((g) => g.kinds), [groups]);
  // The range bound is fixed when the range is chosen, so paging stays consistent.
  const since = useMemo(() => sinceFor(range), [range]);
  const activity = useActivity(kinds, PAGE_SIZE, { company, employee, task, since });
  const pages = activity.data?.pages;
  const events = useMemo(() => pages?.flatMap((p) => p.events) ?? [], [pages]);
  const names = useMemo(() => mergeNames(pages ?? []), [pages]);
  const items = useMemo<FeedItem[]>(() => (grouped && !task ? groupByTask(events, isFailure) : events.map((event) => ({ type: "event" as const, event }))), [events, grouped, task]);

  const companies = useCompanies();
  const org = useOrgView(company);
  const filtered = company !== null || employee !== null || task !== null || groups.size > 0 || range !== "all";

  const toggle = (set: ReadonlySet<string>, id: string) => {
    const next = new Set(set);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    return next;
  };

  return (
    <Page title={t("activity.title")} description={t("activity.description")}>
      <div className="activity-filters">
        <div className="toolbar" role="group" aria-label={t("activity.filters")}>
          <select className="select" aria-label={t("activity.company")} value={company ?? ""} onChange={(e) => setParam("company", e.target.value)}>
            <option value="">{t("activity.allCompanies")}</option>
            {(companies.data ?? []).map((c) => (
              <option key={c.id} value={c.id}>
                {c.name}
              </option>
            ))}
          </select>
          <select className="select" aria-label={t("activity.employee")} value={employee ?? ""} onChange={(e) => setParam("employee", e.target.value)} disabled={!company} title={company ? undefined : t("activity.chooseCompanyFirst")}>
            <option value="">{company ? t("activity.allEmployees") : t("activity.allEmployeesPick")}</option>
            {(org.data?.employees ?? []).map((r) => (
              <option key={r.employee.id} value={r.employee.id}>
                {r.employee.name}, {r.employee.title}
              </option>
            ))}
          </select>
          {task && (
            <span className="chip" aria-pressed="true">
              <ListChecks size={12} aria-hidden />
              {t("activity.taskChip", { title: names.tasks[task]?.title ?? t("activity.thisTask") })}
              <button type="button" className="chip-clear" aria-label={t("activity.showEveryTask")} onClick={() => setParam("task", null)}>
                <X size={12} aria-hidden />
              </button>
            </span>
          )}
          <span className="toolbar-spacer" />
          <Segmented label={t("activity.time")} value={range} options={TIME_RANGES} onChange={(v) => setParam("range", v === "all" ? null : v)} />
        </div>
        <div className="toolbar" role="group" aria-label={t("activity.filterKind")}>
          <button type="button" className="chip" aria-pressed={groups.size === 0} onClick={() => setParam("kinds", null)}>
            {t("activity.allKinds")}
          </button>
          {FILTER_GROUPS.map((g) => (
            <button key={g.id} type="button" className="chip" aria-pressed={groups.has(g.id)} onClick={() => setParam("kinds", [...toggle(groups, g.id)].join(","))}>
              <g.icon size={12} aria-hidden />
              {g.label}
            </button>
          ))}
          <span className="toolbar-spacer" />
          <button type="button" className="chip" aria-pressed={grouped && !task} disabled={!!task} onClick={() => setGrouped((g) => !g)} title={t("activity.groupTitle")}>
            {t("activity.groupByTask")}
          </button>
          {filtered && (
            <Button size="sm" variant="ghost" onClick={() => setParams({}, { replace: true })}>
              {t("activity.clearFilters")}
            </Button>
          )}
        </div>
      </div>

      {activity.error && <ErrorState error={activity.error} title={t("activity.loadFailed")} onRetry={() => void activity.refetch()} />}

      <section className="panel">
        {activity.isPending ? (
          <Skeleton lines={6} />
        ) : events.length === 0 ? (
          <EmptyState icon={Activity} title={filtered ? t("activity.noMatch") : t("activity.nothingYet")}>
            <p>{filtered ? t("activity.widen") : t("activity.emptyBody")}</p>
          </EmptyState>
        ) : (
          <ul className="event-log">
            {items.map((item, i) => {
              const at = item.type === "event" ? item.event.at : item.events[0]!.at;
              const prev = i > 0 ? items[i - 1]! : null;
              const prevAt = prev ? (prev.type === "event" ? prev.event.at : prev.events[prev.events.length - 1]!.at) : null;
              const day = dayLabel(at);
              const showDay = prevAt === null || dayLabel(prevAt) !== day;
              const key = item.type === "event" ? item.event.id : `g-${item.key}`;
              return (
                <Fragment key={key}>
                  {showDay && (
                    <li className="event-day">
                      {day}
                    </li>
                  )}
                  {item.type === "event" ? (
                    <EventRow event={item.event} names={names} filters={{ company, employee, task }} open={expanded.has(key)} onToggle={() => setExpanded((s) => toggle(s, key))} onTask={(id) => setParam("task", id)} />
                  ) : (
                    <TaskGroup item={item} names={names} filters={{ company, employee, task }} open={expanded.has(key)} onToggle={() => setExpanded((s) => toggle(s, key))} onTask={(id) => setParam("task", id)} expanded={expanded} setExpanded={setExpanded} />
                  )}
                </Fragment>
              );
            })}
          </ul>
        )}
      </section>

      {events.length > 0 && (
        <div className="event-log-foot">
          <span className="faint">{t("activity.eventsShown", { count: events.length })}</span>
          {activity.hasNextPage ? (
            <Button onClick={() => void activity.fetchNextPage()} busy={activity.isFetchingNextPage}>
              {t("activity.loadOlder")}
            </Button>
          ) : (
            <span className="faint">{filtered ? t("activity.noOlder") : t("activity.beginning")}</span>
          )}
        </div>
      )}
    </Page>
  );
}

interface Filters {
  company: string | null;
  employee: string | null;
  task: string | null;
}

/** Names of who and what the event is about, leaving out what the filters already say. */
function RefLine({ event, names, filters, onTask, hideTask }: { event: AppEvent; names: ActivityNames; filters: Filters; onTask: (id: string) => void; hideTask?: boolean }) {
  const refs = eventRefs(event, names);
  const people = describeRefs(refs, names, { company: !filters.company, employee: !filters.employee, task: false });
  const showTask = !hideTask && !filters.task && refs.taskId !== null;
  if (people.length === 0 && !showTask) return null;
  return (
    <>
      {refs.employeeId && !filters.employee && names.employees[refs.employeeId] ? (
        <Link to={`/employees/${refs.employeeId}`} onClick={(e) => e.stopPropagation()}>
          {names.employees[refs.employeeId]!.name}
        </Link>
      ) : null}
      {people
        .filter((p) => !(refs.employeeId && names.employees[refs.employeeId]?.name === p))
        .map((p) => (
          <span key={p}>{p}</span>
        ))}
      {showTask && (
        <button
          type="button"
          className="event-task"
          title={t("activity.onlyThisTaskTitle")}
          onClick={(e) => {
            e.stopPropagation();
            onTask(refs.taskId!);
          }}
        >
          {names.tasks[refs.taskId!]?.title ?? t("activity.removedTask")}
        </button>
      )}
    </>
  );
}

/** The run an event belongs to, when its payload names one. */
function runIdOf(event: AppEvent): string | null {
  const p = event.payload;
  if (!p || typeof p !== "object") return null;
  const id = (p as Record<string, unknown>).run_id;
  return typeof id === "string" && id !== "" ? id : null;
}

function EventRow({ event, names, filters, open, onToggle, onTask, hideTask }: { event: AppEvent; names: ActivityNames; filters: Filters; open: boolean; onToggle: () => void; onTask: (id: string) => void; hideTask?: boolean }) {
  const group = eventGroupOf(event.kind);
  const Icon = group?.icon ?? Activity;
  const tone = eventTone(event);
  const hasPayload = event.payload !== null && event.payload !== undefined;
  const actorId = hideTask ? null : eventRefs(event, names).employeeId;
  const actor = actorId ? names.employees[actorId]?.name : undefined;
  const runId = runIdOf(event);
  return (
    <li className="event-row">
      <div className="event-main" role="button" tabIndex={hasPayload ? 0 : -1} aria-expanded={hasPayload ? open : undefined} onClick={hasPayload ? onToggle : undefined} onKeyDown={(e) => hasPayload && (e.key === "Enter" || e.key === " ") && (e.preventDefault(), onToggle())}>
        {hasPayload ? open ? <ChevronDown size={13} aria-hidden /> : <ChevronRight size={13} aria-hidden /> : <span className="event-nochevron" />}
        <Icon size={14} aria-hidden className={cx(tone !== "neutral" && `tone-${tone}`)} />
        <span className="event-kind">{humanize(event.kind)}</span>
        <span className="event-text">
          <span className="event-summary">
            {actor && <Avatar name={actor} size="sm" />}
            <span className="truncate">{event.summary}</span>
          </span>
          <span className="event-refs">
            <RefLine event={event} names={names} filters={filters} onTask={onTask} hideTask={hideTask} />
            {runId && (
              <Link to={`/agents/${runId}`} onClick={(e) => e.stopPropagation()}>
                {t("activity.viewRun")}
              </Link>
            )}
          </span>
        </span>
        <time className="faint num" dateTime={event.at} title={formatDateTime(event.at)}>
          {formatRelative(event.at)}
        </time>
      </div>
      {open && hasPayload && (
        <div className="event-detail selectable">
          <div className="faint">
            {formatDateTime(event.at)} · <span className="mono">{event.id}</span>
          </div>
          <pre className="mono">{JSON.stringify(event.payload, null, 2)}</pre>
        </div>
      )}
    </li>
  );
}

function TaskGroup({
  item,
  names,
  filters,
  open,
  onToggle,
  onTask,
  expanded,
  setExpanded,
}: {
  item: Extract<FeedItem, { type: "task" }>;
  names: ActivityNames;
  filters: Filters;
  open: boolean;
  onToggle: () => void;
  onTask: (id: string) => void;
  expanded: ReadonlySet<string>;
  setExpanded: (f: (s: ReadonlySet<string>) => ReadonlySet<string>) => void;
}) {
  const title = names.tasks[item.taskId]?.title ?? t("activity.removedTaskTitle");
  const who = item.employeeIds.map((id) => names.employees[id]?.name ?? t("activity.removedEmployee"));
  const company = !filters.company ? names.companies[names.tasks[item.taskId]?.company_id ?? ""] : undefined;
  return (
    <li className="event-row event-group">
      <div className="event-main" role="button" tabIndex={0} aria-expanded={open} onClick={onToggle} onKeyDown={(e) => (e.key === "Enter" || e.key === " ") && (e.preventDefault(), onToggle())}>
        {open ? <ChevronDown size={13} aria-hidden /> : <ChevronRight size={13} aria-hidden />}
        <ListChecks size={14} aria-hidden className={cx(item.failed > 0 && "tone-danger")} />
        <span className="event-kind">{t("activity.nEvents", { count: item.events.length })}</span>
        <span className="event-text">
          <span className="event-summary truncate">
            <strong>{title}</strong>
            {who.length > 0 && <span className="muted"> · {who.join(", ")}</span>}
            <span className="muted"> · {t("activity.over", { span: formatSpan(item.spanMs) })}</span>
            {item.failed > 0 && <span className="tone-danger"> · {t("activity.failed", { count: item.failed })}</span>}
          </span>
          <span className="event-refs">
            {company && <span>{company}</span>}
            <button
              type="button"
              className="event-task"
              onClick={(e) => {
                e.stopPropagation();
                onTask(item.taskId);
              }}
            >
              {t("activity.onlyThisTask")}
            </button>
            <Link to={`/tasks/${item.taskId}`} onClick={(e) => e.stopPropagation()}>
              {t("activity.openTask")}
            </Link>
          </span>
        </span>
        <time className="faint num" dateTime={item.events[0]!.at} title={formatDateTime(item.events[0]!.at)}>
          {formatRelative(item.events[0]!.at)}
        </time>
      </div>
      {open && (
        <ul className="event-group-list">
          {item.events.map((e) => (
            <EventRow
              key={e.id}
              event={e}
              names={names}
              filters={filters}
              hideTask
              open={expanded.has(e.id)}
              onToggle={() =>
                setExpanded((s) => {
                  const next = new Set(s);
                  if (next.has(e.id)) next.delete(e.id);
                  else next.add(e.id);
                  return next;
                })
              }
              onTask={onTask}
            />
          ))}
        </ul>
      )}
    </li>
  );
}
