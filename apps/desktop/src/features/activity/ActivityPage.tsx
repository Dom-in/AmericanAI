import { Activity, ChevronDown, ChevronRight } from "lucide-react";
import { useMemo, useState } from "react";
import { EVENT_GROUPS, eventGroupOf, eventTone } from "@/components/domain";
import { Button, EmptyState, ErrorState, Page, Skeleton, cx } from "@/components/ui";
import { EVENT_KINDS, type AppEvent, type EventKind } from "@/lib/api";
import { formatDateTime, formatRelative, humanize, plural } from "@/lib/format";
import { useActivity } from "@/lib/queries";

const PAGE_SIZE = 50;

/** Groups offered as filters: only those with at least one kind this build knows. */
const FILTER_GROUPS = EVENT_GROUPS.map((g) => ({ ...g, kinds: EVENT_KINDS.filter((k) => eventGroupOf(k)?.id === g.id) })).filter((g) => g.kinds.length > 0);

export function ActivityPage() {
  const [groups, setGroups] = useState<ReadonlySet<string>>(new Set());
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(new Set());
  const kinds = useMemo<EventKind[]>(() => FILTER_GROUPS.filter((g) => groups.has(g.id)).flatMap((g) => g.kinds), [groups]);
  const activity = useActivity(kinds, PAGE_SIZE);
  const events = activity.data?.pages.flatMap((p) => p.events) ?? [];

  const toggle = (set: ReadonlySet<string>, id: string) => {
    const next = new Set(set);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    return next;
  };

  return (
    <Page title="Activity" description="The durable event log. Every connection, model request, health change and setting change is recorded here as it happens, and the list updates live.">
      <div className="toolbar" role="group" aria-label="Filter by kind">
        <button type="button" className="chip" aria-pressed={groups.size === 0} onClick={() => setGroups(new Set())}>
          All
        </button>
        {FILTER_GROUPS.map((g) => (
          <button key={g.id} type="button" className="chip" aria-pressed={groups.has(g.id)} onClick={() => setGroups((s) => toggle(s, g.id))}>
            <g.icon size={12} aria-hidden />
            {g.label}
          </button>
        ))}
      </div>

      {activity.error && <ErrorState error={activity.error} title="The event log could not be loaded" onRetry={() => void activity.refetch()} />}

      <section className="panel">
        {activity.isPending ? (
          <Skeleton lines={6} />
        ) : events.length === 0 ? (
          <EmptyState icon={Activity} title={groups.size > 0 ? "No events of these kinds" : "Nothing has been recorded yet"}>
            <p>{groups.size > 0 ? "Clear the filter to see the whole log." : "Events appear the moment something happens: connect an account or send a message to see the first ones."}</p>
          </EmptyState>
        ) : (
          <ul className="event-log">
            {events.map((e) => (
              <EventRow key={e.id} event={e} open={expanded.has(e.id)} onToggle={() => setExpanded((s) => toggle(s, e.id))} />
            ))}
          </ul>
        )}
      </section>

      {events.length > 0 && (
        <div className="event-log-foot">
          <span className="faint">{plural(events.length, "event")} shown</span>
          {activity.hasNextPage ? (
            <Button onClick={() => void activity.fetchNextPage()} busy={activity.isFetchingNextPage}>
              Load older events
            </Button>
          ) : (
            <span className="faint">This is the beginning of the log.</span>
          )}
        </div>
      )}
    </Page>
  );
}

function EventRow({ event, open, onToggle }: { event: AppEvent; open: boolean; onToggle: () => void }) {
  const group = eventGroupOf(event.kind);
  const Icon = group?.icon ?? Activity;
  const tone = eventTone(event);
  const hasPayload = event.payload !== null && event.payload !== undefined;
  return (
    <li className="event-row">
      <button type="button" className="event-main" onClick={onToggle} aria-expanded={open} disabled={!hasPayload}>
        {hasPayload ? open ? <ChevronDown size={13} aria-hidden /> : <ChevronRight size={13} aria-hidden /> : <span className="event-nochevron" />}
        <Icon size={14} aria-hidden className={cx(tone !== "neutral" && `tone-${tone}`)} />
        <span className="event-kind">{humanize(event.kind)}</span>
        <span className="event-summary truncate">{event.summary}</span>
        <time className="faint num" dateTime={event.at} title={formatDateTime(event.at)}>
          {formatRelative(event.at)}
        </time>
      </button>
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
