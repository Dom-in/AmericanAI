import { Activity, ChevronDown, ChevronRight, ListChecks, type LucideIcon } from "lucide-react";
import type { MouseEvent, ReactNode } from "react";
import { Link } from "react-router";
import { eventGroupOf, eventTone } from "@/components/domain";
import { IconButton, cx, type Tone } from "@/components/ui";
import { Avatar } from "@/components/work";
import { describeRefs, eventRefs, formatSpan, type ActivityNames, type FeedItem } from "@/lib/activity";
import type { AppEvent } from "@/lib/api";
import { formatClock, formatDateTime, humanize } from "@/lib/format";
import { t } from "@/lib/i18n";
import { eventText, taskTitle } from "@/lib/backendText";

/** What every row needs from the page: names, the filters in force and how to open a row or a task. */
export interface RowContext {
  names: ActivityNames;
  filters: { company: string | null; employee: string | null; task: string | null };
  expanded: ReadonlySet<string>;
  onToggle: (id: string) => void;
  onTask: (id: string) => void;
}

interface RowProps {
  leading: ReactNode;
  title: ReactNode;
  meta: ReactNode;
  at: string;
  open?: boolean;
  /** Absent when there is nothing to open. */
  onToggle?: () => void;
  openLabel: string;
  children?: ReactNode;
}

/** One line of the feed. The arrow button opens it; a click elsewhere on the row is a shortcut for it. */
function Row({ leading, title, meta, at, open, onToggle, openLabel, children }: RowProps) {
  const onRow = (e: MouseEvent<HTMLElement>) => {
    if (!onToggle || (e.target as HTMLElement).closest("a, button")) return;
    // Selecting text in the row must not fold it.
    if (window.getSelection()?.isCollapsed === false) return;
    onToggle();
  };
  return (
    <li>
      <div className={cx("rec-row", onToggle && "is-expandable")} onClick={onRow}>
        {leading}
        <div className="rec-text">
          <div className="rec-title">{title}</div>
          <div className="rec-meta">{meta}</div>
        </div>
        <time className="rec-time" dateTime={at} title={formatDateTime(at)}>
          {formatClock(at)}
        </time>
        {onToggle ? <IconButton icon={open ? ChevronDown : ChevronRight} label={openLabel} aria-expanded={open} onClick={onToggle} /> : <span />}
      </div>
      {open && children}
    </li>
  );
}

function Mark({ icon: Icon, tone }: { icon: LucideIcon; tone: Tone }) {
  return (
    <span className={cx("rec-mark", tone !== "neutral" && `tone-${tone}`)} aria-hidden>
      <Icon size={16} />
    </span>
  );
}

/** The run an event belongs to, when its payload names one. */
function runIdOf(event: AppEvent): string | null {
  const p = event.payload;
  if (!p || typeof p !== "object") return null;
  const id = (p as Record<string, unknown>).run_id;
  return typeof id === "string" && id !== "" ? id : null;
}

export function EventRow({ event, context, inGroup }: { event: AppEvent; context: RowContext; inGroup?: boolean }) {
  const { names, filters, expanded, onToggle, onTask } = context;
  const refs = eventRefs(event, names);
  const person = refs.employeeId ? names.employees[refs.employeeId]?.name : undefined;
  const tone = eventTone(event);
  const runId = runIdOf(event);
  const hasDetail = event.payload !== null && event.payload !== undefined;
  // Who and where, leaving out what the filters already say. A known person is a link instead.
  const others = describeRefs(refs, names, { company: !filters.company, employee: !filters.employee && !person, task: false });
  const showTask = !inGroup && !filters.task && refs.taskId !== null;
  return (
    <Row
      leading={person && !inGroup && tone === "neutral" ? <Avatar id={refs.employeeId ?? undefined} name={person} /> : <Mark icon={eventGroupOf(event.kind)?.icon ?? Activity} tone={tone} />}
      title={eventText(event)}
      at={event.at}
      open={expanded.has(event.id)}
      onToggle={hasDetail ? () => onToggle(event.id) : undefined}
      openLabel={t("records.details")}
      meta={
        <>
          {person && !filters.employee && <Link to={`/employees/${refs.employeeId}`}>{person}</Link>}
          {others.map((p) => (
            <span key={p}>{p}</span>
          ))}
          {showTask && (
            <button type="button" className="rec-link" title={t("activity.onlyThisTaskTitle")} onClick={() => onTask(refs.taskId!)}>
              {taskTitle(names.tasks[refs.taskId!]?.title) ?? t("activity.removedTask")}
            </button>
          )}
          {runId && <Link to={`/agents/${runId}`}>{t("activity.viewRun")}</Link>}
        </>
      }
    >
      <div className="rec-detail selectable">
        <div className="muted">
          {humanize(event.kind)} · {formatDateTime(event.at)} · <span className="mono">{event.id}</span>
        </div>
        <div className="selectable">{event.summary}</div>
        <pre className="mono">{JSON.stringify(event.payload, null, 2)}</pre>
      </div>
    </Row>
  );
}

export function TaskGroup({ item, context }: { item: Extract<FeedItem, { type: "task" }>; context: RowContext }) {
  const { names, filters, expanded, onToggle, onTask } = context;
  const key = `g-${item.key}`;
  const who = item.employeeIds.map((id) => names.employees[id]?.name ?? t("activity.removedEmployee"));
  const company = filters.company ? undefined : names.companies[names.tasks[item.taskId]?.company_id ?? ""];
  return (
    <Row
      leading={who.length === 1 && item.failed === 0 ? <Avatar id={item.employeeIds[0]} name={who[0]!} /> : <Mark icon={ListChecks} tone={item.failed > 0 ? "danger" : "neutral"} />}
      title={<strong>{taskTitle(names.tasks[item.taskId]?.title) ?? t("activity.removedTaskTitle")}</strong>}
      at={item.events[0]!.at}
      open={expanded.has(key)}
      onToggle={() => onToggle(key)}
      openLabel={t("records.showSteps")}
      meta={
        <>
          {who.length > 0 && <span>{who.join(", ")}</span>}
          {item.failed > 0 && <span className="tone-danger">{t("activity.failed", { count: item.failed })}</span>}
          <span>
            {t("activity.nEvents", { count: item.events.length })} {t("activity.over", { span: formatSpan(item.spanMs) })}
          </span>
          {company && <span>{company}</span>}
          <Link to={`/tasks/${item.taskId}`}>{t("activity.openTask")}</Link>
          <button type="button" className="rec-link" onClick={() => onTask(item.taskId)}>
            {t("activity.onlyThisTask")}
          </button>
        </>
      }
    >
      <ul className="rec-sub">
        {item.events.map((e) => (
          <EventRow key={e.id} event={e} context={context} inGroup />
        ))}
      </ul>
    </Row>
  );
}
