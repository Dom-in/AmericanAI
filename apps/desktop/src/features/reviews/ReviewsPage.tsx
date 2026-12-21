import { ClipboardCheck, Inbox, ShieldQuestion } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { Link } from "react-router";
import { Badge, EmptyState, ErrorState, Kbd, Page, Panel, Segmented, Skeleton } from "@/components/ui";
import { RiskMark } from "@/components/work";
import { List, ListRow } from "@/components/ListRow";
import { SplitView } from "@/components/SplitView";
import { EditedText } from "@/features/draft-cards/DraftText";
import { useDraftEdits } from "@/features/draft-cards/useDraftCard";
import { MergeWaitList } from "@/features/merged-done/MergedDone";
import { WaitingSince } from "@/features/stale-approvals/WaitingSince";
import type { InboxItem } from "@/lib/api-review-inbox";
import { formatRelative, humanize } from "@/lib/format";
import { useApprovalsDecided, useReviewInbox } from "@/lib/queries";
import { formatNumber, t as tt, tr } from "@/lib/i18n";
import { MoreOptions } from "@/features/tasks/MoreOptions";
import { LaunchQuestions } from "@/features/external-agents/LaunchQuestions";
import { useLaunchQuestions } from "@/features/external-agents/waitingLaunches";
import { UnclearJobRules } from "@/features/organisation/AskRule";
import { InboxEntry } from "./InboxEntry";
import { filterInbox, keepSelection, type InboxTab } from "./inbox-logic";

export function ReviewsPage() {
  const inbox = useReviewInbox();
  const decided = useApprovalsDecided();
  const launches = useLaunchQuestions().data ?? [];
  const items = useMemo(() => inbox.data?.items ?? [], [inbox.data]);
  const [tab, setTab] = useState<InboxTab>("all");
  const shown = useMemo(() => (tab === "decided" ? [] : filterInbox(items, tab)), [items, tab]);
  const [selected, setSelected] = useState<string | null>(null);
  const lastIndex = useRef(0);
  const list = useRef<HTMLDivElement>(null);
  const detail = useRef<HTMLDivElement>(null);

  // A decision removes the item: keep the same position, so the next one is selected.
  const current = keepSelection(shown, selected, lastIndex.current);
  const currentIndex = current ? shown.indexOf(current) : -1;
  useEffect(() => {
    if (currentIndex >= 0) lastIndex.current = currentIndex;
  }, [currentIndex]);

  const select = (index: number, focus: "row" | "detail") => {
    const item = shown[Math.max(0, Math.min(shown.length - 1, index))];
    if (!item) return;
    setSelected(item.key);
    requestAnimationFrame(() => {
      if (focus === "row") list.current?.querySelectorAll<HTMLElement>(".list-row-main")[shown.indexOf(item)]?.focus();
      else detail.current?.querySelector<HTMLElement>("[data-approval]")?.focus();
    });
  };

  // J/K (and the arrow keys) step through the list; Enter moves into the selected item.
  const onListKey = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    const key = e.key.toLowerCase();
    if (key === "j" || key === "arrowdown") select(currentIndex + 1, "row");
    else if (key === "k" || key === "arrowup") select(currentIndex - 1, "row");
    else if (key === "home") select(0, "row");
    else if (key === "end") select(shown.length - 1, "row");
    else if (key === "enter") detail.current?.querySelector<HTMLElement>("[data-approval], a, button")?.focus();
    else return;
    e.preventDefault();
  };
  // J/K on an approval card move to the next item and keep focus on its card.
  const step = (_from: HTMLElement, delta: number) => select(currentIndex + delta, "detail");

  const approvals = items.filter((i) => i.kind === "tool_approval").length;
  const tabs: { value: InboxTab; label: string }[] = [
    { value: "all", label: tt("reviewInbox.tab.all", { count: formatNumber(items.length + launches.length) }) },
    { value: "approvals", label: tt("reviewInbox.tab.approvals", { count: formatNumber(approvals + launches.length) }) },
    { value: "work", label: tt("reviewInbox.tab.work", { count: formatNumber(items.length - approvals) }) },
    { value: "decided", label: tt("reviewInbox.tab.decided") },
  ];

  return (
    <Page wide title={tt("reviews.title")} description={tt("reviews.description")}>
      <section aria-labelledby="approvals-heading" className="stack">
        <header className="section-head inbox-head">
          <h2 id="approvals-heading">{tt("reviewInbox.heading")}</h2>
          <Segmented label={tt("reviewInbox.tabsLabel")} value={tab} options={tabs} onChange={setTab} />
        </header>
        {inbox.data && inbox.data.changed_since_seen > 0 && tab !== "decided" && (
          <p className="tone-warn">{tt("reviewInbox.changedCount", { count: inbox.data.changed_since_seen })}</p>
        )}
        {inbox.error && <ErrorState error={inbox.error} title={tt("reviewInbox.loadFailed")} onRetry={() => void inbox.refetch()} />}
        {inbox.isPending && tab !== "decided" && (
          <div className="panel">
            <Skeleton />
          </div>
        )}
        {(tab === "all" || tab === "approvals") && <LaunchQuestions questions={launches} />}
        {tab !== "decided" && <UnclearJobRules />}
        {tab !== "decided" && tab !== "approvals" && <MergeWaitList />}
        {tab === "decided" ? (
          <Decided decided={decided} />
        ) : launches.length > 0 && tab !== "work" && shown.length === 0 ? null : inbox.data && items.length === 0 ? (
          <div className="panel">
            <EmptyState
              icon={Inbox}
              title={tt("reviewInbox.empty")}
              actions={
                <Link to="/tasks" className="btn btn-primary">
                  <span>{tt("reviewInbox.seeTasks")}</span>
                </Link>
              }
            >
              <p>{tt("reviewInbox.emptyBody")}</p>
            </EmptyState>
          </div>
        ) : inbox.data && shown.length === 0 ? (
          <div className="panel">
            <EmptyState compact title={tab === "approvals" ? tt("reviewInbox.noApprovals") : tt("reviewInbox.noWork")} />
          </div>
        ) : (
          shown.length > 0 && (
            <SplitView
              className="inbox-split"
              storageKey="reviews"
              defaultWidth={340}
              minWidth={260}
              maxWidth={520}
              listLabel={tt("reviewInbox.listLabel")}
              detailLabel={tt("reviewInbox.detailLabel")}
              list={
                <div ref={list} className="inbox-list-pane" onKeyDown={onListKey} aria-keyshortcuts="J K ArrowDown ArrowUp Enter">
                  <List label={tt("reviewInbox.listLabel")}>
                    {shown.map((item, i) => (
                      <InboxRow key={item.key} item={item} selected={item === current} onSelect={() => select(i, "row")} />
                    ))}
                  </List>
                  <MoreOptions label={tt("reviewInbox.shortcuts")}>
                    <p className="faint key-legend">
                      <Kbd>J</Kbd>
                      <Kbd>K</Kbd> {tt("reviews.keyMove")} · <Kbd>Enter</Kbd> {tt("reviewInbox.keyOpen")}
                      {approvals > 0 && (
                        <>
                          {" "}
                          · <Kbd>Alt+A</Kbd> {tt("reviews.keyAllow")} · <Kbd>D</Kbd> {tt("reviews.keyDeny")}
                        </>
                      )}
                    </p>
                    {approvals > 0 && <p className="faint">{tt("reviewInbox.allowKeyWhy")}</p>}
                  </MoreOptions>
                </div>
              }
              detail={
                <div ref={detail} className="inbox-detail">
                  {current && <InboxEntry key={current.key} item={current} onStep={step} />}
                </div>
              }
            />
          )
        )}
      </section>
    </Page>
  );
}

/** One row of the list: what kind of item, its title, its risk and how long it has waited. */
function InboxRow({ item, selected, onSelect }: { item: InboxItem; selected: boolean; onSelect: () => void }) {
  const Icon = item.kind === "tool_approval" ? ShieldQuestion : ClipboardCheck;
  return (
    <ListRow
      leading={<Icon size={15} aria-hidden className="inbox-row-icon" />}
      title={item.title}
      meta={
        item.kind === "tool_approval" ? (
          <>
            <span className="sr-only">{tt(`reviewInbox.kind.${item.kind}`)} · </span>
            <WaitingSince since={item.since} short />
          </>
        ) : (
          `${tt(`reviewInbox.kind.${item.kind}`)} · ${formatRelative(item.since)}`
        )
      }
      trailing={
        <span className="inbox-row-end">
          <RiskMark risk={item.risk.level} />
          {item.seen === "unseen" && <Badge tone="accent">{tt("reviewInbox.seen.unseen")}</Badge>}
          {item.seen === "changed_since_seen" && <Badge tone="warn">{tt("reviewInbox.changedShort")}</Badge>}
        </span>
      }
      selected={selected}
      onSelect={onSelect}
    />
  );
}

function Decided({ decided }: { decided: ReturnType<typeof useApprovalsDecided> }) {
  const edits = useDraftEdits((decided.data ?? []).map((a) => a.request.id));
  if (decided.error) return <ErrorState error={decided.error} title={tt("reviewInbox.decidedFailed")} onRetry={() => void decided.refetch()} />;
  if (decided.isPending)
    return (
      <div className="panel">
        <Skeleton />
      </div>
    );
  const list = decided.data ?? [];
  if (list.length === 0)
    return (
      <div className="panel">
        <EmptyState compact title={tt("reviewInbox.noDecided")} />
      </div>
    );
  return (
    <Panel title={tt("reviews.recentlyDecided")} flush>
      {edits.error && <ErrorState compact error={edits.error} title={tt("draftCards.editsFailed")} />}
      <ul className="fact-list">
        {list.map((a) => (
          <li key={a.request.id}>
            <span className="truncate">
              <span className="selectable" title={a.request.tool}>{a.request.summary}</span>
            </span>
            <span className="row-actions">
              <span className="faint">
                {a.employee_name ?? tt("reviews.unknownEmployee")} · {a.request.decided_at ? formatRelative(a.request.decided_at) : ""}
              </span>
              <Badge tone={a.request.status === "rejected" ? "danger" : "ok"}>{a.request.status === "executed" ? tt("reviews.allowedAndRun") : tr(`reviews.reqStatus.${a.request.status}`, humanize(a.request.status))}</Badge>
            </span>
            {edits.byId.has(a.request.id) && <EditedText edit={edits.byId.get(a.request.id)!} />}
          </li>
        ))}
      </ul>
    </Panel>
  );
}
