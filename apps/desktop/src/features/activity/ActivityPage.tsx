import { Activity } from "lucide-react";
import { useMemo, useState } from "react";
import { Link, useSearchParams } from "react-router";
import { eventTone } from "@/components/domain";
import { Button, EmptyState, ErrorState, Page, Skeleton } from "@/components/ui";
import type { AppEvent, EventKind } from "@/lib/api";
import { TIME_RANGES, groupByTask, mergeNames, sinceFor, splitByDay, type FeedItem, type TimeRange } from "@/lib/activity";
import { t } from "@/lib/i18n";
import { useActivity } from "@/lib/queries";
import { ActivityFilters, FILTER_GROUPS } from "./ActivityFilters";
import { EventRow, TaskGroup, type RowContext } from "./ActivityRows";
import "../records/records.css";
import { taskTitle } from "@/lib/backendText";

const PAGE_SIZE = 50;

const isFailure = (e: AppEvent) => eventTone(e) === "danger";

/**
 * What the employees and the app did, newest first, one card per day. Filters live in the URL
 * (`?company=&employee=&task=&range=&kinds=`) so other screens can link to a filtered view.
 * The list is live: every backend event refreshes it.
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
  const clear = () => setParams({}, { replace: true });

  const kinds = useMemo<EventKind[]>(() => FILTER_GROUPS.filter((g) => groups.has(g.id)).flatMap((g) => g.kinds), [groups]);
  // The range bound is fixed when the range is chosen, so paging stays consistent.
  const since = useMemo(() => sinceFor(range), [range]);
  const activity = useActivity(kinds, PAGE_SIZE, { company, employee, task, since });
  const pages = activity.data?.pages;
  const events = useMemo(() => pages?.flatMap((p) => p.events) ?? [], [pages]);
  const names = useMemo(() => mergeNames(pages ?? []), [pages]);
  const days = useMemo(() => {
    const items: FeedItem[] = grouped && !task ? groupByTask(events, isFailure) : events.map((event) => ({ type: "event" as const, event }));
    return splitByDay(items);
  }, [events, grouped, task]);
  const filtered = company !== null || employee !== null || task !== null || groups.size > 0 || range !== "all";

  const context: RowContext = {
    names,
    filters: { company, employee, task },
    expanded,
    onToggle: (id) =>
      setExpanded((s) => {
        const next = new Set(s);
        if (!next.delete(id)) next.add(id);
        return next;
      }),
    onTask: (id) => setParam("task", id),
  };

  return (
    <Page title={t("activity.title")} description={t("records.activity.description")}>
      <ActivityFilters company={company} employee={employee} task={task} taskTitle={task ? (taskTitle(names.tasks[task]?.title) ?? undefined) : undefined} range={range} groups={groups} grouped={grouped} onGrouped={setGrouped} onParam={setParam} onClear={clear} />

      {activity.error && <ErrorState error={activity.error} title={t("activity.loadFailed")} onRetry={() => void activity.refetch()} />}

      {activity.isPending ? (
        <Skeleton lines={6} />
      ) : events.length > 0 ? (
        days.map((d) => (
          <section key={d.key} className="rec-day">
            <h2 className="rec-day-title">{d.day}</h2>
            <ul className="rec-card">
              {d.items.map((item) => (item.type === "event" ? <EventRow key={item.event.id} event={item.event} context={context} /> : <TaskGroup key={item.key} item={item} context={context} />))}
            </ul>
          </section>
        ))
      ) : activity.error ? null : (
        <div className="rec-empty">
          <EmptyState
            icon={Activity}
            title={filtered ? t("activity.noMatch") : t("activity.nothingYet")}
            actions={
              filtered ? (
                <Button onClick={clear}>{t("activity.clearFilters")}</Button>
              ) : (
                <Link to="/chat" className="btn btn-primary">
                  <span>{t("records.activity.startChat")}</span>
                </Link>
              )
            }
          >
            <p>{filtered ? t("activity.widen") : t("records.activity.emptyBody")}</p>
          </EmptyState>
        </div>
      )}

      {events.length > 0 && (
        <div className="rec-foot">
          <span>{t("activity.eventsShown", { count: events.length })}</span>
          {activity.hasNextPage ? (
            <Button onClick={() => void activity.fetchNextPage()} busy={activity.isFetchingNextPage}>
              {t("activity.loadOlder")}
            </Button>
          ) : (
            <span>{filtered ? t("activity.noOlder") : t("activity.beginning")}</span>
          )}
        </div>
      )}
    </Page>
  );
}
