import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ChevronLeft, ChevronRight } from "lucide-react";
import { useMemo, useState } from "react";
import { Button, cx, EmptyState, ErrorState, IconButton, Panel, Section, Segmented, Skeleton } from "@/components/ui";
import { automationsApi, type CalendarSchedule } from "@/lib/api-automations";
import { queryKeys } from "@/lib/events";
import { formatClock, formatUsd } from "@/lib/format";
import { formatDate, plural, t, useLocale } from "@/lib/i18n";
import { byDay, dayKey, estimateView, parseLimit, shiftAnchor, viewRange, type CalendarView, type Occurrence } from "@/lib/schedule-calendar";
import { toast } from "@/lib/toast";
import "../records/records.css";
import "./schedule-calendar.css";

/** Chips shown in one month cell before "+N more". */
const MONTH_CHIPS = 3;
const HUES = 6;

/**
 * Day, week and month views of every scheduled automation and wake timer. Fire times come
 * from the engine's schedule code through `schedule_calendar`; each schedule carries its
 * monthly cost range from recorded runs, or "No estimate yet".
 */
export function ScheduleCalendar() {
  useLocale();
  const [view, setView] = useState<CalendarView>("week");
  const [anchor, setAnchor] = useState(() => new Date());
  const range = useMemo(() => viewRange(view, anchor), [view, anchor]);
  const from = range.from.toISOString();
  const to = range.to.toISOString();
  const calendar = useQuery({ queryKey: queryKeys.scheduleCalendar(from, to), queryFn: () => automationsApi.calendar(from, to) });
  const schedules = calendar.data?.schedules ?? [];
  const days = useMemo(() => byDay(schedules), [schedules]);
  const today = dayKey(new Date());

  const title =
    view === "day"
      ? formatDate(range.from, { weekday: "long", month: "long", day: "numeric", year: "numeric" })
      : view === "week"
        ? t("scheduleCalendar.weekOf", { day: formatDate(range.from, { month: "long", day: "numeric", year: "numeric" }) })
        : formatDate(range.from, { month: "long", year: "numeric" });

  return (
    <>
      <Panel
        title={title}
        actions={
          <div className="cal-toolbar">
            <IconButton icon={ChevronLeft} label={t("scheduleCalendar.previous")} onClick={() => setAnchor(shiftAnchor(view, anchor, -1))} />
            <Button size="sm" onClick={() => setAnchor(new Date())}>
              {t("scheduleCalendar.today")}
            </Button>
            <IconButton icon={ChevronRight} label={t("scheduleCalendar.next")} onClick={() => setAnchor(shiftAnchor(view, anchor, 1))} />
            <Segmented
              label={t("scheduleCalendar.view")}
              value={view}
              onChange={setView}
              options={[
                { value: "day", label: t("scheduleCalendar.day") },
                { value: "week", label: t("scheduleCalendar.week") },
                { value: "month", label: t("scheduleCalendar.month") },
              ]}
            />
          </div>
        }
      >
        {calendar.error && <ErrorState compact error={calendar.error} title={t("scheduleCalendar.loadFailed")} onRetry={() => void calendar.refetch()} />}
        {calendar.isPending && <Skeleton lines={4} />}
        {calendar.data && (
          <>
            <p className="faint cal-note">{t("scheduleCalendar.futureOnly")}</p>
            {view === "month" ? (
              <MonthGrid days={range.days} byDay={days} schedules={schedules} today={today} />
            ) : (
              <AgendaColumns days={range.days} byDay={days} schedules={schedules} today={today} />
            )}
          </>
        )}
      </Panel>
      {calendar.data && <ScheduleList schedules={schedules} />}
    </>
  );
}

interface GridProps {
  days: Date[];
  byDay: Map<string, Occurrence[]>;
  schedules: CalendarSchedule[];
  today: string;
}

function Chip({ o, schedules }: { o: Occurrence; schedules: CalendarSchedule[] }) {
  const s = schedules[o.schedule];
  if (!s) return null;
  return (
    <li className={cx("cal-chip", `cal-hue-${o.schedule % HUES}`, s.source.kind === "wake_timer" && "cal-chip-wake")} title={`${s.name} · ${s.schedule}`}>
      <time dateTime={o.at.toISOString()}>{formatClock(o.at.toISOString())}</time> <span className="cal-chip-name">{s.name}</span>
    </li>
  );
}

function AgendaColumns({ days, byDay, schedules, today }: GridProps) {
  return (
    <div className={cx("cal-agenda", days.length === 1 && "cal-agenda-day")}>
      {days.map((d) => {
        const key = dayKey(d);
        const items = byDay.get(key) ?? [];
        return (
          <section key={key} className={cx("cal-col", key === today && "is-today", key < today && "is-past")} aria-current={key === today ? "date" : undefined} aria-label={formatDate(d, { weekday: "long", month: "long", day: "numeric" })}>
            <h3 className="cal-col-head">{formatDate(d, days.length === 1 ? { weekday: "long" } : { weekday: "short", day: "numeric" })}</h3>
            {items.length === 0 ? (
              <p className="faint cal-empty">{key < today ? t("scheduleCalendar.past") : t("scheduleCalendar.nothing")}</p>
            ) : (
              <ul className="cal-chips">
                {items.map((o) => (
                  <Chip key={`${o.schedule}-${o.at.getTime()}`} o={o} schedules={schedules} />
                ))}
              </ul>
            )}
          </section>
        );
      })}
    </div>
  );
}

/** Exported for its accessibility test. */
export function MonthGrid({ days, byDay, schedules, today }: GridProps) {
  const first = days[0];
  // Monday-first: blank cells before the 1st.
  const lead = first ? (first.getDay() + 6) % 7 : 0;
  const weekdays = Array.from({ length: 7 }, (_, i) => formatDate(new Date(2024, 0, 1 + i), { weekday: "short" }));
  return (
    // Not an ARIA grid: it has no rows and no arrow-key movement. Each day is a named group, so a
    // screen reader hears "Monday, 21 December" rather than a bare "21"; the weekday heads are visual.
    <div className="cal-month" role="group" aria-label={t("scheduleCalendar.month")}>
      {weekdays.map((w) => (
        <div key={w} className="cal-month-wd" aria-hidden="true">
          {w}
        </div>
      ))}
      {Array.from({ length: lead }, (_, i) => (
        <div key={`lead-${i}`} className="cal-cell cal-cell-blank" aria-hidden="true" />
      ))}
      {days.map((d) => {
        const key = dayKey(d);
        const items = byDay.get(key) ?? [];
        const more = items.length - MONTH_CHIPS;
        return (
          <div key={key} role="group" aria-label={formatDate(d, { weekday: "long", month: "long", day: "numeric" })} aria-current={key === today ? "date" : undefined} className={cx("cal-cell", key === today && "is-today", key < today && "is-past")}>
            <span className="cal-cell-day" aria-hidden="true">
              {d.getDate()}
            </span>
            <ul className="cal-chips">
              {items.slice(0, MONTH_CHIPS).map((o) => (
                <Chip key={`${o.schedule}-${o.at.getTime()}`} o={o} schedules={schedules} />
              ))}
            </ul>
            {more > 0 && <span className="faint cal-more">{plural("scheduleCalendar.more", more)}</span>}
          </div>
        );
      })}
    </div>
  );
}

function ScheduleList({ schedules }: { schedules: CalendarSchedule[] }) {
  return (
    <Section title={t("scheduleCalendar.schedules")}>
      {schedules.length === 0 ? (
        <EmptyState compact title={t("scheduleCalendar.none")}>
          <p>{t("scheduleCalendar.noneBody")}</p>
        </EmptyState>
      ) : (
        <ul className="rec-card">
          {schedules.map((s, i) => (
            <ScheduleRow key={s.source.kind === "automation" ? s.source.workflow_id : s.source.employee_id} schedule={s} hue={i % HUES} />
          ))}
        </ul>
      )}
    </Section>
  );
}

export function ScheduleRow({ schedule: s, hue }: { schedule: CalendarSchedule; hue: number }) {
  const e = estimateView(s);
  return (
    <li className="rec-row rec-row-plain cal-row">
      <div className="rec-text">
        <span className="rec-title">
          <span className={cx("cal-swatch", `cal-hue-${hue}`)} aria-hidden="true" />
          <strong>{s.name}</strong>
        </span>
        <span className="rec-meta">
          <span>{s.schedule}</span>
          <span>{s.company_name ?? t("automations.noCompany")}</span>
          {s.source.kind === "wake_timer" && <span>{t("scheduleCalendar.wakeTimer")}</span>}
          {s.truncated && <span>{t("scheduleCalendar.truncated", { count: s.occurrences.length })}</span>}
        </span>
        <span className="rec-meta">
          <span className={e.hasFigure ? "cal-cost" : undefined}>{e.text}</span>
          <span>{e.basis}</span>
          {s.source.kind === "wake_timer" && <span>{t("scheduleCalendar.wakeNote")}</span>}
        </span>
      </div>
      {s.source.kind === "automation" && <CostLimit workflowId={s.source.workflow_id} name={s.name} limit={s.cost_limit_usd} />}
    </li>
  );
}

function CostLimit({ workflowId, name, limit }: { workflowId: string; name: string; limit: number | null }) {
  const client = useQueryClient();
  const [open, setOpen] = useState(false);
  const [text, setText] = useState(limit == null ? "" : String(limit));
  const parsed = parseLimit(text);
  const save = useMutation({
    mutationFn: (value: number | null) => automationsApi.setCostLimit(workflowId, value),
    onSuccess: (saved) => {
      setOpen(false);
      void client.invalidateQueries({ queryKey: queryKeys.automations });
      toast("success", saved == null ? t("scheduleCalendar.limitRemoved", { name }) : t("scheduleCalendar.limitSaved", { name, amount: formatUsd(saved) }));
    },
    onError: (err) => toast("error", t("scheduleCalendar.limitNotSaved"), err.message),
  });
  const unchanged = parsed === limit;
  const inputId = `cost-limit-${workflowId}`;
  // The limit reads as one line; the field opens when the owner wants to change it.
  if (!open)
    return (
      <Button variant="ghost" aria-label={`${name}: ${limit == null ? t("records.auto.limit.none") : t("records.auto.limit.set", { amount: formatUsd(limit) })}`} onClick={() => setOpen(true)}>
        {limit == null ? t("records.auto.limit.none") : t("records.auto.limit.set", { amount: formatUsd(limit) })}
      </Button>
    );
  return (
    <span className="cal-limit">
      <label htmlFor={inputId} className="faint">
        {t("scheduleCalendar.askAbove")}
      </label>
      <span className="cal-limit-row">
        <input id={inputId} autoFocus onKeyDown={(ev) => ev.key === "Escape" && setOpen(false)} className="input cal-limit-input" inputMode="decimal" placeholder={t("scheduleCalendar.noLimit")} value={text} onChange={(ev) => setText(ev.target.value)} aria-invalid={parsed === "invalid"} />
        <Button size="sm" busy={save.isPending} disabled={parsed === "invalid" || unchanged} onClick={() => parsed !== "invalid" && save.mutate(parsed)}>
          {parsed === null && limit != null ? t("scheduleCalendar.removeLimit") : t("scheduleCalendar.saveLimit")}
        </Button>
      </span>
      {parsed === "invalid" ? <span className="tone-warn">{t("scheduleCalendar.limitInvalid")}</span> : <span className="faint">{t("scheduleCalendar.askHint")}</span>}
    </span>
  );
}
